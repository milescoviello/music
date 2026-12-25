use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Condvar, Mutex};
use std::time::SystemTime;

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

const DETAIL_VERSION: u32 = 2;
const KEEP_BYTES: u64 = 3 << 30;
const MAKING_AT_ONCE: usize = 2;
const SUFFIX: &str = ".json.z";

pub struct Spectrograms {
    folder: PathBuf,
    analyser: PathBuf,
    keep_bytes: u64,
    making: Mutex<usize>,
    made: Condvar,
}

pub fn unpacked(packed: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut plain = Vec::new();
    ZlibDecoder::new(packed).read_to_end(&mut plain)?;
    Ok(plain)
}

pub fn packed(plain: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(plain)?;
    encoder.finish()
}

struct Turn<'a>(&'a Spectrograms);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.making.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        self.0.made.notify_one();
    }
}

impl Spectrograms {
    pub fn new(folder: PathBuf, analyser: PathBuf) -> Spectrograms {
        Spectrograms {
            folder,
            analyser,
            keep_bytes: KEEP_BYTES,
            making: Mutex::new(0),
            made: Condvar::new(),
        }
    }

    fn file(&self, id: &str) -> PathBuf {
        let digest: String = Sha256::digest(id.as_bytes())
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect();
        self.folder.join(format!("{digest}-v{DETAIL_VERSION}{SUFFIX}"))
    }

    fn turn(&self) -> Turn<'_> {
        let making = self.making.lock().unwrap_or_else(|p| p.into_inner());
        let mut making = self
            .made
            .wait_while(making, |making| *making >= MAKING_AT_ONCE)
            .unwrap_or_else(|p| p.into_inner());
        *making += 1;
        Turn(self)
    }

    pub fn detail(&self, id: &str, path: &str) -> Option<Box<RawValue>> {
        let file = self.file(id);
        if let Some(kept) = kept(&file, id) {
            return Some(kept);
        }
        let done = {
            let _turn = self.turn();
            Command::new(&self.analyser).arg("detail").arg(path).output()
        };
        let picture = done
            .map_err(|e| e.to_string())
            .and_then(|done| {
                if done.status.success() {
                    Ok(done.stdout)
                } else {
                    Err(String::from_utf8_lossy(&done.stderr).trim().to_string())
                }
            })
            .and_then(|made| {
                let read: Box<RawValue> = serde_json::from_slice(&made).map_err(|e| e.to_string())?;
                Ok((made, read))
            });
        match picture {
            Ok((made, picture)) => {
                if let Err(error) = self.keep(&file, &made) {
                    eprintln!("music-server: could not keep the spectrogram of {id}: {error}");
                }
                Some(picture)
            }
            Err(why) => {
                eprintln!("music-server: no detailed spectrogram for {id}: {why}");
                None
            }
        }
    }

    fn keep(&self, file: &Path, made: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let partial = PathBuf::from(format!("{}.part", file.display()));
        std::fs::write(&partial, packed(made)?)?;
        std::fs::rename(&partial, file)?;
        self.trim()
    }

    fn trim(&self) -> std::io::Result<()> {
        let mut kept: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(&self.folder)?
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(SUFFIX))
            .filter_map(|entry| {
                let about = entry.metadata().ok()?;
                Some((about.modified().ok()?, about.len(), entry.path()))
            })
            .collect();
        kept.sort();
        let mut total: u64 = kept.iter().map(|(_, size, _)| size).sum();
        for (_, size, file) in kept {
            if total <= self.keep_bytes {
                break;
            }
            let _ = std::fs::remove_file(file);
            total -= size;
        }
        Ok(())
    }
}

fn kept(file: &Path, id: &str) -> Option<Box<RawValue>> {
    let packed = std::fs::read(file).ok()?;
    let picture = unpacked(&packed)
        .map_err(|e| e.to_string())
        .and_then(|plain| serde_json::from_slice(&plain).map_err(|e| e.to_string()));
    match picture {
        Ok(picture) => {
            if let Ok(open) = std::fs::File::options().append(true).open(file) {
                let _ = open.set_modified(SystemTime::now());
            }
            Some(picture)
        }
        Err(why) => {
            eprintln!("music-server: the kept spectrogram of {id} would not read ({why}): making it again");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_picture_is_made_once_kept_and_the_oldest_goes_first() {
        let folder = tempfile::tempdir().unwrap();
        let worker = folder.path().join("worker");
        std::fs::write(
            &worker,
            "#!/bin/sh\necho made >> \"$0.log\"\n[ \"$2\" = bad ] && { echo no >&2; exit 1; }\necho \"{\\\"of\\\":\\\"$2\\\"}\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut pictures = Spectrograms::new(folder.path().join("kept"), worker.clone());
        let made = || {
            std::fs::read_to_string(folder.path().join("worker.log"))
                .unwrap()
                .lines()
                .count()
        };

        assert_eq!(pictures.detail("a", "one").unwrap().get(), r#"{"of":"one"}"#);
        assert_eq!(pictures.detail("a", "one").unwrap().get(), r#"{"of":"one"}"#);
        assert_eq!(made(), 1);
        assert!(pictures.detail("b", "bad").is_none());

        std::fs::write(pictures.file("a"), b"not zlib").unwrap();
        assert!(pictures.detail("a", "one").is_some());
        assert_eq!(made(), 3);

        pictures.keep_bytes = std::fs::metadata(pictures.file("a")).unwrap().len();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(pictures.detail("c", "two").is_some());
        assert!(!pictures.file("a").exists() && pictures.file("c").exists());
    }
}
