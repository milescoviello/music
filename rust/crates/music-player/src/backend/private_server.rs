use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct PrivateServer {
    child: Child,
    dir: PathBuf,
}

impl PrivateServer {
    pub fn is_installed() -> bool {
        let found = Command::new("pulseaudio")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok();
        let required = std::env::var_os("CI").is_some() || std::env::var_os("CCHECK_IMAGE").is_some();
        assert!(found || !required, "the check needs pulseaudio installed");
        if !found {
            eprintln!("pulseaudio is not installed: not tested against a real server");
        }
        found
    }

    pub fn start(dir: &Path, rate: usize) -> PrivateServer {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let settings = format!("default-sample-rate = {rate}\n");
        std::fs::write(dir.join("daemon.conf"), settings).unwrap();
        let socket = dir.join("native");
        let said = dir.join("said");
        let child = Command::new("pulseaudio")
            .args([
                "-n",
                "--daemonize=no",
                "--use-pid-file=no",
                "--exit-idle-time=-1",
                "--realtime=no",
                "--high-priority=no",
            ])
            .arg("-L")
            .arg(format!("module-null-sink rate={rate}"))
            .arg("-L")
            .arg(format!(
                "module-native-protocol-unix auth-anonymous=1 socket={}",
                socket.display()
            ))
            .env("PULSE_CONFIG", dir.join("daemon.conf"))
            .env("HOME", dir)
            .env("XDG_CONFIG_HOME", dir)
            .env("XDG_RUNTIME_DIR", dir)
            // On a shared bus only one server gets its name, and the others quit.
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", dir.join("no-bus").display()),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(&said).unwrap())
            .spawn()
            .unwrap();
        let server = PrivateServer {
            child,
            dir: dir.to_path_buf(),
        };
        assert!(
            within(Duration::from_secs(10), || socket.exists()),
            "the private server never opened its socket: {}",
            std::fs::read_to_string(&said).unwrap_or_default()
        );
        server
    }

    pub fn address(&self) -> String {
        format!("unix:{}", self.dir.join("native").display())
    }
}

impl Drop for PrivateServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn within(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    while began.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}
