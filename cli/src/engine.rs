//! The desktop app's engine, as this computer's terminal reaches it: `engine.json` says
//! where it listens and the token a local client presents; with none running, `music
//! --headless` is started and waited for. Everything is plain HTTP/1.1 over loopback.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Engine {
    pub port: u16,
    pub token: String,
    pub pid: i32,
    pub headless: bool,
}

#[derive(Debug)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type Result<T> = std::result::Result<T, Failure>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Failure(message.into()))
}

/// `$MUSIC_APP_ENGINE`, else `$XDG_RUNTIME_DIR/com.milescoviello.Music/engine.json`.
pub fn engine_file() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("MUSIC_APP_ENGINE") {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok().filter(|v| !v.is_empty())?;
    Some(PathBuf::from(runtime).join("com.milescoviello.Music/engine.json"))
}

fn alive(pid: i32) -> bool {
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

impl Engine {
    /// The engine running now, if `engine.json` names a live one.
    pub fn running() -> Option<Engine> {
        let text = std::fs::read_to_string(engine_file()?).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        let engine = Engine {
            port: value["port"].as_u64()? as u16,
            token: value["token"].as_str()?.to_string(),
            pid: value["pid"].as_i64().unwrap_or(0) as i32,
            headless: value["headless"].as_bool().unwrap_or(false),
        };
        alive(engine.pid).then_some(engine)
    }

    /// The running engine, or a headless one started now (`sonic --headless`, or
    /// `$MUSIC_APP_BIN`), waited for up to twenty seconds.
    pub fn find_or_start() -> Result<Engine> {
        if let Some(engine) = Engine::running() {
            return Ok(engine);
        }
        let Some(file) = engine_file() else {
            return fail("no XDG_RUNTIME_DIR: can't tell where the engine would be");
        };
        let binary = std::env::var("MUSIC_APP_BIN").unwrap_or_else(|_| "sonic".to_string());
        let mut child = Command::new(&binary)
            .arg("--headless")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                Failure(format!(
                    "couldn't start {binary} --headless: {e}. Open the desktop app, or install it."
                ))
            })?;
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(20) {
            if let Some(engine) = Engine::running() {
                return Ok(engine);
            }
            if let Ok(Some(status)) = child.try_wait() {
                return fail(format!("{binary} exited ({status}) before writing {}", file.display()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        fail(format!("{binary} --headless didn't start within 20 seconds"))
    }

    fn connect(&self, timeout: Duration) -> Result<TcpStream> {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .map_err(|e| Failure(format!("can't reach the engine on port {}: {e}", self.port)))?;
        stream.set_read_timeout(Some(timeout)).ok();
        stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
        stream.set_nodelay(true).ok();
        Ok(stream)
    }

    /// One request, its status and body.
    pub fn request(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<(u16, Vec<u8>)> {
        let mut stream = self.connect(timeout)?;
        let payload = body
            .map(|b| serde_json::to_vec(b).unwrap_or_default())
            .unwrap_or_default();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            self.token,
            payload.len()
        );
        stream
            .write_all(head.as_bytes())
            .and_then(|_| stream.write_all(&payload))
            .map_err(|e| Failure(format!("engine: {e}")))?;
        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .map_err(|e| Failure(format!("engine didn't answer: {e}")))?;
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| Failure("engine: a broken answer".into()))?;
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        Ok((status, raw[split + 4..].to_vec()))
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let (status, bytes) = self.request("POST", path, Some(body), Duration::from_secs(120))?;
        match status {
            200..=299 => Ok(serde_json::from_slice(&bytes).unwrap_or(Value::Null)),
            401 => fail("the engine refused this client's token (is engine.json stale?)"),
            404 => fail(format!("this engine has no {path}: update the desktop app")),
            409 => Ok(serde_json::from_slice(&bytes).unwrap_or(json!({"ok": false, "message": "refused"}))),
            _ => fail(format!("engine: HTTP {status} for {path}")),
        }
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        let (status, bytes) = self.request("GET", path, None, Duration::from_secs(30))?;
        if !(200..=299).contains(&status) {
            return fail(format!("engine: HTTP {status} for {path}"));
        }
        Ok(serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    pub fn page(&self, route: &str) -> Result<Value> {
        self.post("/v1/local/page", &json!({ "route": route }))
    }

    pub fn act(&self, action: &Value) -> Result<Value> {
        self.post("/v1/local/do", action)
    }

    pub fn menu(&self, ask: &Value) -> Result<Value> {
        self.post("/v1/local/menu", ask)
    }

    /// A transport press, as the phone sends one (`RemoteCommand`).
    pub fn command(&self, action: Value) -> Result<()> {
        let (status, _) = self.request("POST", "/v1/command", Some(&action), Duration::from_secs(20))?;
        match status {
            200..=299 => Ok(()),
            409 => fail("the engine couldn't do that now"),
            _ => fail(format!("engine: HTTP {status}")),
        }
    }

    /// A cover's pixels, RGB, `size` square.
    pub fn art(&self, cover: &str, size: u32) -> Option<Vec<u8>> {
        let path = format!("/v1/local/art/{}/{size}", percent(cover));
        let (status, bytes) = self.request("GET", &path, None, Duration::from_secs(20)).ok()?;
        (status == 200 && bytes.len() == (size * size * 3) as usize).then_some(bytes)
    }

    /// An event stream (`/v1/events`, `/v1/local/spectrum`), read on this thread until it
    /// ends or `each` says stop.
    pub fn follow(&self, path: &str, mut each: impl FnMut(&str, Value) -> bool) -> Result<()> {
        let mut stream = self.connect(Duration::from_secs(60 * 60))?;
        let head = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nAccept: text/event-stream\r\n\r\n",
            self.token
        );
        stream
            .write_all(head.as_bytes())
            .map_err(|e| Failure(format!("engine: {e}")))?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let mut status_seen = false;
        let mut name = String::new();
        let mut data = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(e) => return fail(format!("events: {e}")),
            }
            let text = line.trim_end_matches(['\r', '\n']);
            if !status_seen {
                status_seen = true;
                if !text.contains(" 200") {
                    return fail(format!("events: {text}"));
                }
                // Then the headers, to the empty line.
                loop {
                    line.clear();
                    if reader.read_line(&mut line).map_err(|e| Failure(e.to_string()))? == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                continue;
            }
            if text.is_empty() {
                if !name.is_empty() || !data.is_empty() {
                    let value = serde_json::from_str(&data).unwrap_or(Value::Null);
                    if !each(if name.is_empty() { "message" } else { &name }, value) {
                        return Ok(());
                    }
                }
                name.clear();
                data.clear();
            } else if let Some(rest) = text.strip_prefix("event:") {
                name = rest.trim().to_string();
            } else if let Some(rest) = text.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(rest.trim_start());
            }
        }
    }
}

pub fn percent(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A route with a query: `route("search", &[("q", "words")])`.
pub fn route(path: &str, query: &[(&str, &str)]) -> String {
    if query.is_empty() {
        return path.to_string();
    }
    let pairs: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", percent(v))).collect();
    format!("{path}?{}", pairs.join("&"))
}
