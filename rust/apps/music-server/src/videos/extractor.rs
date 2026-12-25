use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use chrono::{Timelike, Utc};
use chrono_tz::America::Los_Angeles;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::fetch::{self, Bytes};

const RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const ARCHIVE: &str = "yt-dlp_linux.zip";
const PROGRAM: &str = "yt-dlp_linux";
const AT_ONCE: usize = 3;
const PATIENCE: Duration = Duration::from_secs(90);
const BETWEEN_TRIES: Duration = Duration::from_secs(6 * 3600);
const WEEKLY: Duration = Duration::from_secs(13 * 86_400 / 2);
const NIGHT: std::ops::Range<u32> = 2..5;

#[derive(Default)]
struct Places {
    taken: Mutex<usize>,
    left: Condvar,
}

struct Place<'a>(&'a Places);

impl Places {
    fn take(&self) -> Place<'_> {
        let taken = self.taken.lock().unwrap_or_else(|p| p.into_inner());
        let is_full = |taken: &mut usize| *taken >= AT_ONCE;
        let mut taken = self.left.wait_while(taken, is_full).unwrap_or_else(|p| p.into_inner());
        *taken += 1;
        Place(self)
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        *self.0.taken.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        self.0.left.notify_one();
    }
}

/// yt-dlp, started for each question. It stops working within weeks of YouTube changing something, so
/// the one that comes with the server is only the floor: a newer one is fetched into the data folder
/// when it fails, and weekly at night.
pub struct Extractor {
    folder: PathBuf,
    installed: PathBuf,
    places: Places,
    download: Bytes,
    tried: Mutex<Option<Instant>>,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Killed when it takes too long, as a request is waiting for it.
fn output(mut child: Child) -> Result<Vec<u8>, String> {
    let mut stdout = child.stdout.take().ok_or("no output")?;
    let mut stderr = child.stderr.take().ok_or("no output")?;
    let errors = std::thread::spawn(move || {
        let mut said = String::new();
        _ = stderr.read_to_string(&mut said);
        said
    });
    let child = Arc::new(Mutex::new(child));
    let (watched, (done, is_done)) = (child.clone(), std::sync::mpsc::channel::<()>());
    let watch = std::thread::spawn(move || {
        if is_done.recv_timeout(PATIENCE) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            _ = watched.lock().unwrap_or_else(|p| p.into_inner()).kill();
        }
    });
    let mut answer = Vec::new();
    let read = stdout.read_to_end(&mut answer);
    drop(done);
    _ = watch.join();
    let status = child.lock().unwrap_or_else(|p| p.into_inner()).wait().map_err(text)?;
    read.map_err(text)?;
    let said = errors.join().unwrap_or_default();
    if status.success() {
        return Ok(answer);
    }
    let why = said
        .lines()
        .find(|line| line.starts_with("ERROR"))
        .unwrap_or(said.trim());
    Err(if why.is_empty() {
        status.to_string()
    } else {
        why.to_string()
    })
}

impl Extractor {
    pub fn new(folder: PathBuf, installed: PathBuf) -> Extractor {
        Extractor {
            folder,
            installed,
            places: Places::default(),
            download: fetch::large(fetch::PROJECT, Duration::from_secs(600)),
            tried: Mutex::default(),
        }
    }

    fn program(&self) -> PathBuf {
        let fetched = self.folder.join("current").join(PROGRAM);
        if fetched.exists() {
            fetched
        } else {
            self.installed.clone()
        }
    }

    pub fn ask(self: &Arc<Extractor>, options: &[&str]) -> Result<Value, String> {
        let _place = self.places.take();
        let child = Command::new(self.program())
            .args([
                "--dump-single-json",
                "--no-warnings",
                "--no-progress",
                "--socket-timeout",
                "15",
                "--cache-dir",
            ])
            .arg(self.folder.join("cache"))
            .args(options)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.program().display()))?;
        let answer = output(child).and_then(|answer| serde_json::from_slice(&answer).map_err(text));
        if answer.is_err() {
            self.update_if_due();
        }
        answer
    }

    fn update_if_due(self: &Arc<Extractor>) {
        let mut tried = self.tried.lock().unwrap_or_else(|p| p.into_inner());
        if tried.is_none_or(|tried| tried.elapsed() > BETWEEN_TRIES) {
            *tried = Some(Instant::now());
            let extractor = self.clone();
            std::thread::spawn(move || extractor.update());
        }
    }

    pub fn update_weekly(self: &Arc<Extractor>) -> ! {
        loop {
            std::thread::sleep(Duration::from_secs(1800));
            let is_night = NIGHT.contains(&Utc::now().with_timezone(&Los_Angeles).hour());
            let checked = self
                .folder
                .join(".checked")
                .metadata()
                .and_then(|file| file.modified())
                .ok();
            let is_due = checked.is_none_or(|checked| checked.elapsed().is_ok_and(|since| since > WEEKLY));
            if is_night && is_due {
                self.update();
            }
        }
    }

    fn update(&self) {
        match self.fetch_newest() {
            Ok(Some(version)) => eprintln!("music-server: yt-dlp {version} installed"),
            Ok(None) => {}
            Err(why) => eprintln!("music-server: could not update yt-dlp: {why}"),
        }
    }

    fn version_of(program: &Path) -> Result<String, String> {
        let said = Command::new(program).arg("--version").output().map_err(text)?;
        Ok(String::from_utf8_lossy(&said.stdout).trim().to_string())
    }

    fn fetch_newest(&self) -> Result<Option<String>, String> {
        std::fs::create_dir_all(&self.folder).map_err(text)?;
        let get = |name: &str| (self.download)(&format!("{RELEASE}/{name}")).map_err(|failed| failed.message);
        let (_, sums) = get("SHA2-256SUMS")?;
        let (_, archive) = get(ARCHIVE)?;
        let sum = format!("{:x}", Sha256::digest(&archive));
        let sums = String::from_utf8_lossy(&sums).into_owned();
        let is_whole = sums
            .lines()
            .any(|line| line.split_whitespace().eq([sum.as_str(), ARCHIVE]));
        if !is_whole {
            return Err("the download does not match its checksum".into());
        }
        let staged = tempfile::tempdir_in(&self.folder).map_err(text)?;
        zip::ZipArchive::new(Cursor::new(archive))
            .and_then(|mut archive| archive.extract(staged.path()))
            .map_err(text)?;
        let program = staged.path().join(PROGRAM);
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(text)?;
        let version = Extractor::version_of(&program)?;
        let is_new = !version.is_empty() && Extractor::version_of(&self.program()).ok().as_ref() != Some(&version);
        if is_new {
            let current = self.folder.join("current");
            if current.exists() {
                std::fs::remove_dir_all(&current).map_err(text)?;
            }
            std::fs::rename(staged.keep(), current).map_err(text)?;
        }
        std::fs::write(self.folder.join(".checked"), "").map_err(text)?;
        Ok(is_new.then_some(version))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::testing;

    fn released(version: &str) -> Vec<u8> {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        archive.start_file(PROGRAM, SimpleFileOptions::default()).unwrap();
        write!(
            archive,
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo {version}; else echo '{{\"from\": \"new\"}}'; fi\n"
        )
        .unwrap();
        archive.finish().unwrap().into_inner()
    }

    fn extractor(folder: &Path, archive: Vec<u8>, sum: Option<&str>) -> Arc<Extractor> {
        let installed = folder.join("installed");
        testing::script(
            &installed,
            "#!/bin/sh\ncase \"$1 $*\" in --version*) echo 1;; *broken*) echo 'ERROR: gone' >&2; exit 1;; \
             *) echo '{\"from\": \"installed\"}';; esac\n",
        );
        let sum = sum.map_or_else(|| format!("{:x}", Sha256::digest(&archive)), String::from);
        let download: Bytes = Arc::new(move |address| {
            let is_sums = address.ends_with("SUMS");
            let sums = format!("0  other\n{sum}  {ARCHIVE}\n").into_bytes();
            Ok((String::new(), if is_sums { sums } else { archive.clone() }))
        });
        Arc::new(Extractor {
            download,
            ..Extractor::new(folder.join("yt-dlp"), installed)
        })
    }

    #[test]
    fn a_newer_one_is_fetched_when_it_is_whole_and_used_from_then_on() {
        let folder = tempfile::tempdir().unwrap();
        let extractor = extractor(folder.path(), released("2"), None);
        assert_eq!(extractor.ask(&["x"]).unwrap()["from"], "installed");
        assert_eq!(extractor.fetch_newest().unwrap().as_deref(), Some("2"));
        assert_eq!(extractor.ask(&["x"]).unwrap()["from"], "new");
        assert_eq!(extractor.fetch_newest(), Ok(None));
        assert_eq!(std::fs::read_dir(folder.path().join("yt-dlp")).unwrap().count(), 2);
    }

    #[test]
    fn a_download_that_is_not_whole_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let extractor = extractor(folder.path(), released("2"), Some("0"));
        assert!(extractor.fetch_newest().unwrap_err().contains("checksum"));
        assert_eq!(extractor.ask(&["x"]).unwrap()["from"], "installed");
        assert_eq!(extractor.ask(&["broken"]).unwrap_err(), "ERROR: gone");
    }
}
