//! Settings > Updates: the desktop app from its newest ready-made build (the
//! `linux-latest` release, which `Linux/get.sh` installs from), with no Swift, no
//! building and nothing to type. The build here is said by the `BUILD` file the
//! installer writes beside the data; the newest by the release's notes, which carry
//! its commit. (Swift: `Updater` in MusicLogic/Platform.)

use std::path::Path;
use std::sync::Mutex;

use regex::Regex;

/// What the Updates panel says at this moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available,
    Updating,
    /// Installed; this window still runs the old one until it is reopened.
    Updated,
    Failed(String),
}

/// This build's commit and when it was made, if the installer said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub commit: String,
    pub built: String,
}

/// The release's notes, where the newest build's commit is said.
pub const RELEASE: &str = "https://api.github.com/repos/milescoviello/music/releases/tags/linux-latest";
/// The build the release carries.
pub const ASSET: &str =
    "https://github.com/milescoviello/music/releases/download/linux-latest/Music-linux-x86_64.tar.gz";

/// `Linux/get.sh`'s steps, from the release's URL (`$1`): the build downloaded and its
/// checksum compared, its libraries checked, then its own installer run.
pub const SCRIPT: &str = r#"set -eu
url=$1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM
curl -fsSL "$url" -o "$work/music.tar.gz"
curl -fsSL "$url.sha256" -o "$work/music.sha256"
[ "$(cut -d' ' -f1 "$work/music.sha256")" = "$(sha256sum "$work/music.tar.gz" | cut -d' ' -f1)" ] \
    || { echo "The download is damaged; nothing was installed."; exit 1; }
tar -xzf "$work/music.tar.gz" -C "$work"
missing=$(ldd "$work/Music/music" 2>/dev/null | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p' | tr '\n' ' ')
[ -z "$missing" ] || { echo "Missing libraries: $missing"; exit 1; }
sh "$work/Music/Linux/install.sh" --prebuilt
"#;

pub struct Updater {
    state: Mutex<State>,
    installed: Mutex<Option<Installed>>,
    newest: Mutex<Option<String>>,
}

impl Updater {
    /// The build this one is, from the `BUILD` file the installer writes beside the data.
    pub fn new(root: &Path) -> Self {
        let installed = std::fs::read_to_string(root.join("BUILD")).ok().and_then(|text| {
            let parts: Vec<&str> = text.split(' ').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
            if parts.len() >= 2 {
                Some(Installed {
                    commit: parts[0].to_string(),
                    built: parts[1].to_string(),
                })
            } else {
                None
            }
        });
        Self {
            state: Mutex::new(State::Idle),
            installed: Mutex::new(installed),
            newest: Mutex::new(None),
        }
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    pub fn installed(&self) -> Option<Installed> {
        self.installed.lock().unwrap().clone()
    }

    pub fn newest(&self) -> Option<String> {
        self.newest.lock().unwrap().clone()
    }

    /// One small request to GitHub: the newest build's commit, read from the release's
    /// notes, and whether this one is it.
    pub async fn check(&self) {
        if *self.state.lock().unwrap() == State::Updating {
            return;
        }
        *self.state.lock().unwrap() = State::Checking;
        let client = reqwest::Client::builder()
            .user_agent("Music")
            .timeout(std::time::Duration::from_secs(15))
            .build();
        let Ok(client) = client else {
            *self.state.lock().unwrap() = State::Failed("Couldn't reach GitHub to check.".into());
            return;
        };
        let response = client
            .get(RELEASE)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await;
        let Ok(response) = response else {
            *self.state.lock().unwrap() = State::Failed("Couldn't reach GitHub to check.".into());
            return;
        };
        let Ok(body) = response.text().await else {
            *self.state.lock().unwrap() = State::Failed("Couldn't read the newest build.".into());
            return;
        };
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
        let notes = parsed.get("body").and_then(|b| b.as_str()).unwrap_or("");
        let found = Regex::new("[0-9a-f]{40}").unwrap().find(notes);
        let Some(found) = found else {
            *self.state.lock().unwrap() = State::Failed("Couldn't read the newest build.".into());
            return;
        };
        let newest = found.as_str().to_string();
        let up_to_date = self
            .installed
            .lock()
            .unwrap()
            .as_ref()
            .map(|i| i.commit == newest)
            .unwrap_or(false);
        *self.newest.lock().unwrap() = Some(newest.clone());
        *self.state.lock().unwrap() = if up_to_date { State::UpToDate } else { State::Available };
    }

    /// Downloads, checks and installs the newest build, as `Linux/get.sh` does. Off the
    /// main thread: it is a download and a shell.
    pub async fn update(&self, diagnostics: &music_core::diagnostics::Diagnostics) {
        if *self.state.lock().unwrap() == State::Updating {
            return;
        }
        *self.state.lock().unwrap() = State::Updating;
        let (code, output) = tokio::task::spawn_blocking(|| {
            let run = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(SCRIPT)
                .arg("update")
                .arg(ASSET)
                .output();
            match run {
                Ok(out) => {
                    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
                    text.push_str(&String::from_utf8_lossy(&out.stderr));
                    (out.status.code().unwrap_or(-1), text)
                }
                Err(error) => (-1, error.to_string()),
            }
        })
        .await
        .unwrap_or((-1, "The update didn't run.".into()));
        let last_line = output.lines().last().unwrap_or("").to_string();
        let newest = self.newest.lock().unwrap().clone();
        if code == 0 {
            let built = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
            let short = newest
                .as_deref()
                .map(|c| c.chars().take(7).collect::<String>())
                .unwrap_or_else(|| "?".to_string());
            if let Some(commit) = newest {
                *self.installed.lock().unwrap() = Some(Installed { commit, built });
            }
            diagnostics.record("app", &format!("update: installed {short}"));
            *self.state.lock().unwrap() = State::Updated;
        } else {
            diagnostics.record("app", &format!("update: failed: {last_line}"));
            *self.state.lock().unwrap() = State::Failed(if last_line.is_empty() {
                "The update didn't install.".into()
            } else {
                last_line
            });
        }
    }

    /// The new build, in place of this one: started in a session of its own once this
    /// process has gone, as a copy started while this one is still quitting hands itself
    /// to it as a second window, and then both are gone (tried: a fixed 1.5 s wait was
    /// too short). The caller quits this one. Where the installer put it: `$HOME`, as it
    /// uses, not the account's home directory, which differs when HOME is set to
    /// something else.
    pub fn reopen(&self) -> Result<(), String> {
        let home = std::env::var("HOME").unwrap_or_else(|_| {
            std::env::var("USER")
                .map(|u| format!("/home/{u}"))
                .unwrap_or_else(|_| "/root".into())
        });
        let binary = format!("{home}/.local/bin/music");
        let pid = std::process::id().to_string();
        let status = std::process::Command::new("/usr/bin/setsid")
            .arg("-f")
            .arg("/bin/sh")
            .arg("-c")
            .arg(
                "for i in $(seq 1 300); do kill -0 \"$0\" 2>/dev/null || break; sleep 0.1; done\n\
                 exec \"$1\" >/dev/null 2>&1 < /dev/null",
            )
            .arg(pid)
            .arg(binary)
            .status();
        match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("The new build didn't start ({}).", status.code().unwrap_or(-1))),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_build_file() {
        let dir = std::env::temp_dir().join(format!("updater-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("BUILD"),
            "0123456789abcdef0123456789abcdef01234567 2026-12-01T10:00:00Z\n",
        )
        .unwrap();
        let updater = Updater::new(&dir);
        let installed = updater.installed().unwrap();
        assert_eq!(installed.commit, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(installed.built, "2026-12-01T10:00:00Z");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_build_file_is_no_installation() {
        let dir = std::env::temp_dir().join(format!("updater-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let updater = Updater::new(&dir);
        assert!(updater.installed().is_none());
        assert_eq!(updater.state(), State::Idle);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_script_takes_the_url_as_its_first_argument() {
        assert!(SCRIPT.starts_with("set -eu\nurl=$1\n"));
        assert!(SCRIPT.contains("install.sh"));
        assert!(SCRIPT.contains("--prebuilt"));
    }
}
