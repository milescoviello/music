//! The protocol: docs/CONNECT.md.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::app::App;
use crate::remote::SharedSession;
use crate::remote::events;
use crate::remote::http::ControlServer;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Off,
    Linking,
    Linked,
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkDevice {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub addresses: Option<Vec<String>>,
    #[serde(default)]
    pub port: Option<i64>,
    pub online: bool,
    #[serde(default)]
    pub playing: Option<bool>,
    #[serde(default)]
    pub last_seen: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKey {
    pub id: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub created: f64,
    #[serde(default)]
    pub last_used: Option<f64>,
    pub kind: String,
    #[serde(default)]
    pub device: Option<String>,
}

pub const SCOPES: [&str; 5] = ["read", "play", "library", "get", "admin"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Stored {
    key: String,
    scopes: Vec<String>,
    user: String,
    device: String,
}

const KEYCHAIN_ACCOUNT: &str = "server-link";
/// Pings come every 15 s.
const SILENCE: Duration = Duration::from_secs(40);

#[derive(Default)]
struct Inner {
    status: Option<Status>,
    devices: Vec<LinkDevice>,
    key_scopes: Vec<String>,
    session: Option<SharedSession>,
    stored: Option<Stored>,
    last_base: Option<Url>,
    outbox: Vec<(String, String)>,
    flushing: bool,
}

pub struct ServerLink {
    app: Arc<App>,
    server: Arc<ControlServer>,
    inner: Mutex<Inner>,
    pub version: String,
    port: Mutex<Option<u16>>,
    on_change: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    requests: reqwest::Client,
}

pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

enum SignIn {
    Linked,
    NoApi,
    Failed(String),
}

enum Opened {
    Refused,
    Lasted,
    Failed(String),
}

impl ServerLink {
    pub fn new(app: Arc<App>, server: Arc<ControlServer>, version: String) -> Arc<Self> {
        let stored: Option<Stored> = app
            .keychain
            .read(KEYCHAIN_ACCOUNT)
            .and_then(|data| serde_json::from_slice(&data).ok());
        let requests = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let key_scopes = stored.as_ref().map(|s| s.scopes.clone()).unwrap_or_default();
        Arc::new(Self {
            app,
            server,
            inner: Mutex::new(Inner {
                stored,
                key_scopes,
                ..Inner::default()
            }),
            version,
            port: Mutex::new(None),
            on_change: Mutex::new(None),
            task: Mutex::new(None),
            requests,
        })
    }

    pub fn kind() -> &'static str {
        if cfg!(target_os = "ios") { "ios" } else { "linux" }
    }

    /// A test copy links only when told to (`MUSIC_LINK=1`), so it never shows up among the real devices.
    pub fn start(self: &Arc<Self>) {
        if self.app.is_test_copy() && std::env::var("MUSIC_LINK").ok().as_deref() != Some("1") {
            return;
        }
        let mut task = self.task.lock().unwrap();
        if task.is_some() {
            return;
        }
        let link = self.clone();
        *task = Some(self.app.runtime.spawn(async move { link.run().await }));
    }

    pub fn stop(&self) {
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            task.abort();
        }
        self.server.set_uplink(None);
        self.set_status(Status::Off);
    }

    pub fn set_on_change(&self, callback: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.on_change.lock().unwrap() = callback;
    }

    pub fn set_port(&self, port: Option<u16>) {
        *self.port.lock().unwrap() = port;
    }

    pub fn status(&self) -> Status {
        self.inner.lock().unwrap().status.clone().unwrap_or(Status::Off)
    }

    pub fn devices(&self) -> Vec<LinkDevice> {
        self.inner.lock().unwrap().devices.clone()
    }

    pub fn is_admin(&self) -> bool {
        self.inner.lock().unwrap().key_scopes.iter().any(|s| s == "admin")
    }

    pub fn session(&self) -> Option<SharedSession> {
        self.inner.lock().unwrap().session.clone()
    }

    pub fn key(&self) -> Option<String> {
        self.inner.lock().unwrap().stored.as_ref().map(|s| s.key.clone())
    }

    pub fn base(&self) -> Option<Url> {
        let configured = self.app.sonic.configuration().base_url;
        Some(self.app.route.resolve(&configured))
    }

    pub fn relay(&self, device_id: &str) -> Option<(Url, String)> {
        let inner = self.inner.lock().unwrap();
        if inner.status != Some(Status::Linked) || !inner.devices.iter().any(|d| d.id == device_id && d.online) {
            return None;
        }
        let key = inner.stored.as_ref()?.key.clone();
        drop(inner);
        let url = join(&self.base()?, &format!("v2/devices/{device_id}/"))?;
        Some((url, key))
    }

    fn changed(&self) {
        let callback = self.on_change.lock().unwrap().clone();
        if let Some(callback) = callback {
            callback();
        }
    }

    fn set_status(&self, status: Status) {
        let moved = {
            let mut inner = self.inner.lock().unwrap();
            let moved = inner.status.as_ref() != Some(&status);
            inner.status = Some(status);
            moved
        };
        if moved {
            self.changed();
        }
    }

    fn device_id(&self) -> String {
        self.server.id.clone()
    }

    async fn run(self: Arc<Self>) {
        let mut failures: u32 = 0;
        loop {
            let Some((username, password)) = self.app.sign_in_secret() else {
                self.set_status(Status::Off);
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let device = self.device_id();
            let current = self.inner.lock().unwrap().stored.clone();
            if current
                .as_ref()
                .is_none_or(|s| s.user != username || s.device != device)
            {
                self.set_status(Status::Linking);
                match self.sign_in(&username, &password, &device).await {
                    SignIn::Linked => {}
                    SignIn::NoApi => {
                        self.set_status(Status::Unavailable("The server has no music API yet".into()));
                        tokio::time::sleep(Duration::from_secs(600)).await;
                        continue;
                    }
                    SignIn::Failed(why) => {
                        self.set_status(Status::Unavailable(why));
                        failures += 1;
                        tokio::time::sleep(Duration::from_secs_f64((failures as f64 * 5.0).min(120.0))).await;
                        continue;
                    }
                }
            }
            let (Some(key), Some(base)) = (self.key(), self.base()) else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            self.set_status(Status::Linking);
            let opened = self.follow(&base, &key, &device).await;
            self.server.set_uplink(None);
            match opened {
                Opened::Refused => {
                    {
                        let mut inner = self.inner.lock().unwrap();
                        inner.stored = None;
                    }
                    self.app.keychain.write(KEYCHAIN_ACCOUNT, None);
                    failures = 0;
                }
                Opened::Lasted => {
                    failures = 0;
                    self.set_status(Status::Linking);
                    self.app.log("link", "the link ended: linking again");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Opened::Failed(why) => {
                    failures += 1;
                    self.set_status(Status::Unavailable(why.clone()));
                    let wait = (failures as f64 * 3.0).min(60.0);
                    if failures == 1 || failures.is_multiple_of(10) {
                        self.app.log(
                            "link",
                            &format!("couldn't link ({why}), {failures} in a row: again in {} s", wait as i64),
                        );
                    }
                    tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                }
            }
        }
    }

    async fn sign_in(&self, username: &str, password: &str, device: &str) -> SignIn {
        let Some(url) = self.base().and_then(|base| join(&base, "v2/auth/app")) else {
            return SignIn::Failed("No server address".into());
        };
        let body = serde_json::json!({
            "device": device, "name": self.server.name(), "kind": Self::kind(), "version": self.version,
            "u": username, "p": password,
        });
        let Ok(response) = self.requests.post(url).json(&body).send().await else {
            return SignIn::Failed("The server isn't answering".into());
        };
        let code = response.status().as_u16();
        if code == 404 || code == 405 {
            return SignIn::NoApi;
        }
        let data = response.bytes().await.unwrap_or_default();
        let answer: Option<serde_json::Value> = serde_json::from_slice(&data).ok();
        let key = answer
            .as_ref()
            .and_then(|a| a.get("key"))
            .and_then(|k| k.as_str())
            .map(str::to_string);
        let (200, Some(key)) = (code, key) else {
            return SignIn::Failed(error_of(&data).unwrap_or_else(|| format!("The server said {code}")));
        };
        let scopes: Vec<String> = answer
            .as_ref()
            .and_then(|a| a.get("scopes"))
            .and_then(|s| serde_json::from_value(s.clone()).ok())
            .unwrap_or_default();
        let stored = Stored {
            key,
            scopes: scopes.clone(),
            user: username.to_string(),
            device: device.to_string(),
        };
        self.app
            .keychain
            .write(KEYCHAIN_ACCOUNT, serde_json::to_vec(&stored).ok().as_deref());
        {
            let mut inner = self.inner.lock().unwrap();
            inner.stored = Some(stored);
            inner.key_scopes = scopes.clone();
        }
        self.changed();
        self.app
            .log("link", &format!("signed in to the server: {}", scopes.join(", ")));
        SignIn::Linked
    }

    async fn follow(self: &Arc<Self>, base: &Url, key: &str, device: &str) -> Opened {
        let Some(mut url) = join(base, "v2/link") else {
            return Opened::Failed("Bad server address".into());
        };
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("device", device);
            query.append_pair("name", &self.server.name());
            query.append_pair("kind", Self::kind());
            query.append_pair("version", &self.version);
            query.append_pair("addresses", &self.server.addresses.join(","));
            let port = *self.port.lock().unwrap();
            if let Some(port) = port {
                query.append_pair("port", &port.to_string());
            }
        }
        let started = Instant::now();
        // No timeout for the whole request, as the stream stays open.
        let streaming = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(12))
            .build();
        let Ok(streaming) = streaming else {
            return Opened::Failed("The link dropped".into());
        };
        let request = streaming.get(url).bearer_auth(key).send();
        let mut response = match tokio::time::timeout(SILENCE, request).await {
            Ok(Ok(response)) => response,
            _ => return Opened::Failed("The server isn't answering".into()),
        };
        let code = response.status().as_u16();
        if code == 401 || code == 403 {
            return Opened::Refused;
        }
        if code != 200 {
            return Opened::Failed(format!("The server said {code}"));
        }
        self.inner.lock().unwrap().last_base = Some(base.clone());
        self.set_status(Status::Linked);
        self.app.log("link", "linked to the server");
        self.app.server_may_be_back();
        let link = Arc::downgrade(self);
        self.server.set_uplink(Some(Arc::new(move |name: &str, data: &str| {
            if let Some(link) = link.upgrade() {
                link.enqueue(name, data);
            }
        })));
        let mut parser = events::Parser::new();
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match tokio::time::timeout(SILENCE, response.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    pending.extend_from_slice(&chunk);
                    while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=end).collect();
                        let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                        if let Some(event) = parser.feed(&line) {
                            self.receive(&event, base, key).await;
                        }
                    }
                }
                Ok(Ok(None)) => return Opened::Lasted,
                _ => {
                    return if started.elapsed() > Duration::from_secs(30) {
                        Opened::Lasted
                    } else {
                        Opened::Failed("The link dropped".into())
                    };
                }
            }
        }
    }

    async fn receive(&self, event: &events::Event, base: &Url, key: &str) {
        match event.name.as_str() {
            "session" => {
                if let Ok(session) = serde_json::from_str::<SharedSession>(&event.data) {
                    self.take(session);
                }
            }
            "linked" | "devices" => {
                let Ok(object) = serde_json::from_str::<serde_json::Value>(&event.data) else {
                    return;
                };
                if let Some(raw) = object.get("session").filter(|v| !v.is_null())
                    && let Ok(session) = serde_json::from_value::<SharedSession>(raw.clone())
                {
                    self.take(session);
                }
                let Some(list) = object.get("devices") else {
                    return;
                };
                let Ok(decoded) = serde_json::from_value::<Vec<LinkDevice>>(list.clone()) else {
                    return;
                };
                let me = self.device_id();
                self.server.state.lock().unwrap().players.server_listed(&decoded, &me);
                let devices: Vec<LinkDevice> = decoded.into_iter().filter(|d| d.id != me).collect();
                let changed = {
                    let mut inner = self.inner.lock().unwrap();
                    let changed = inner.devices != devices;
                    inner.devices = devices;
                    changed
                };
                if changed {
                    self.changed();
                }
            }
            "rpc" => {
                let Ok(rpc) = serde_json::from_str::<serde_json::Value>(&event.data) else {
                    return;
                };
                let Some(rid) = rpc.get("rid").and_then(|r| r.as_str()).map(str::to_string) else {
                    return;
                };
                let answer = match rpc.get("op").and_then(|o| o.as_str()) {
                    Some("command") => {
                        let command = rpc.get("command").and_then(|c| serde_json::to_vec(c).ok());
                        let server = self.server.clone();
                        tokio::task::spawn_blocking(move || server.relayed("POST", "/v1/command", command.as_deref()))
                            .await
                            .unwrap_or((500, None))
                    }
                    Some("http") => {
                        let body = rpc
                            .get("body")
                            .filter(|b| !b.is_null())
                            .and_then(|b| serde_json::to_vec(b).ok());
                        let method = rpc.get("method").and_then(|m| m.as_str()).unwrap_or("GET").to_string();
                        let path = rpc.get("path").and_then(|p| p.as_str()).unwrap_or("").to_string();
                        let server = self.server.clone();
                        tokio::task::spawn_blocking(move || server.relayed(&method, &path, body.as_deref()))
                            .await
                            .unwrap_or((500, None))
                    }
                    _ => (404, None),
                };
                self.reply(&rid, answer, base, key);
            }
            _ => {}
        }
    }

    fn take(&self, session: SharedSession) {
        if session.device == self.device_id() {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        if let Some(current) = &inner.session
            && (current.version.counter, &current.version.device) >= (session.version.counter, &session.version.device)
        {
            return;
        }
        inner.session = Some(session);
    }

    fn reply(&self, rid: &str, answer: (u16, Option<Vec<u8>>), base: &Url, key: &str) {
        let mut text = format!(
            "{{\"rid\":{},\"status\":{}",
            serde_json::to_string(rid).unwrap_or_default(),
            answer.0
        );
        if let Some(body) = answer.1.filter(|b| !b.is_empty()) {
            text.push_str(",\"body\":");
            text.push_str(&String::from_utf8_lossy(&body));
        }
        text.push('}');
        let Some(url) = join(base, "v2/link/reply") else {
            return;
        };
        let request = self
            .requests
            .post(url)
            .bearer_auth(key)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(text);
        self.app.runtime.spawn(async move {
            let _ = request.send().await;
        });
    }

    /// A newer state replaces one not yet sent: only the latest is news.
    fn enqueue(self: &Arc<Self>, name: &str, data: &str) {
        let start = {
            let mut inner = self.inner.lock().unwrap();
            let replaceable = matches!(name, "state" | "now" | "session");
            match inner.outbox.iter().rposition(|(kept, _)| kept == name) {
                Some(index) if replaceable => inner.outbox[index] = (name.to_string(), data.to_string()),
                _ => inner.outbox.push((name.to_string(), data.to_string())),
            }
            let start = !inner.flushing;
            inner.flushing = true;
            start
        };
        if start {
            let link = self.clone();
            self.app.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_millis(60)).await;
                link.flush().await;
            });
        }
    }

    async fn flush(&self) {
        let (frames, base, key) = {
            let mut inner = self.inner.lock().unwrap();
            inner.flushing = false;
            let frames = std::mem::take(&mut inner.outbox);
            (
                frames,
                inner.last_base.clone(),
                inner.stored.as_ref().map(|s| s.key.clone()),
            )
        };
        let (false, Some(base), Some(key)) = (frames.is_empty(), base, key) else {
            return;
        };
        let body: Vec<serde_json::Value> = frames
            .iter()
            .map(|(name, data)| serde_json::json!({ "name": name, "data": data }))
            .collect();
        let Some(mut url) = join(&base, "v2/link/frames") else {
            return;
        };
        url.query_pairs_mut().append_pair("device", &self.device_id());
        let _ = self.requests.post(url).bearer_auth(key).json(&body).send().await;
    }

    pub async fn keys(&self) -> Result<Vec<ApiKey>, Failure> {
        let data = self.call(reqwest::Method::GET, "v2/keys", None).await?;
        let object: serde_json::Value =
            serde_json::from_slice(&data).map_err(|_| Failure("The server's answer made no sense".into()))?;
        let items = object
            .get("items")
            .ok_or_else(|| Failure("The server's answer made no sense".into()))?;
        serde_json::from_value(items.clone()).map_err(|_| Failure("The server's answer made no sense".into()))
    }

    pub async fn make_key(&self, name: &str, scopes: &[String]) -> Result<(ApiKey, String), Failure> {
        let body = serde_json::json!({ "name": name, "scopes": scopes });
        let data = self.call(reqwest::Method::POST, "v2/keys", Some(body)).await?;
        let key: ApiKey =
            serde_json::from_slice(&data).map_err(|_| Failure("The server's answer made no sense".into()))?;
        let token = serde_json::from_slice::<serde_json::Value>(&data)
            .ok()
            .and_then(|o| o.get("key").and_then(|k| k.as_str()).map(str::to_string))
            .ok_or_else(|| Failure("The server made the key but didn't send it".into()))?;
        Ok((key, token))
    }

    pub async fn revoke_key(&self, id: &str) -> Result<(), Failure> {
        self.call(reqwest::Method::DELETE, &format!("v2/keys/{id}"), None)
            .await
            .map(|_| ())
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<Vec<u8>, Failure> {
        let (Some(base), Some(key)) = (self.base(), self.key()) else {
            return Err(Failure("Not linked to the server yet".into()));
        };
        let url = join(&base, path).ok_or_else(|| Failure("Bad server address".into()))?;
        let mut request = self.requests.request(method, url).bearer_auth(key);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|_| Failure("The server isn't answering".into()))?;
        let code = response.status().as_u16();
        let data = response.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
        if !(200..300).contains(&code) {
            return Err(Failure(
                error_of(&data).unwrap_or_else(|| format!("The server said {code}")),
            ));
        }
        Ok(data)
    }
}

fn join(base: &Url, path: &str) -> Option<Url> {
    let mut text = base.as_str().trim_end_matches('/').to_string();
    text.push('/');
    text.push_str(path.trim_start_matches('/'));
    Url::parse(&text).ok()
}

fn error_of(data: &[u8]) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(data)
        .ok()?
        .get("error")?
        .as_str()
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_join_under_the_base_whatever_it_ends_with() {
        let plain = Url::parse("http://192.0.2.5:8650").unwrap();
        let slashed = Url::parse("http://192.0.2.5:8650/sonic/").unwrap();
        assert_eq!(
            join(&plain, "v2/link").unwrap().as_str(),
            "http://192.0.2.5:8650/v2/link"
        );
        assert_eq!(
            join(&slashed, "v2/keys/abc").unwrap().as_str(),
            "http://192.0.2.5:8650/sonic/v2/keys/abc"
        );
    }

    async fn answer_pings_and_hold_links_open(listener: tokio::net::TcpListener) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut asked = [0u8; 4096];
                let read = socket.read(&mut asked).await.unwrap_or(0);
                if String::from_utf8_lossy(&asked[..read]).starts_with("GET /v2/link") {
                    let opened = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                    let _ = socket.write_all(opened.as_bytes()).await;
                    return std::future::pending().await;
                }
                let body = r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#;
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    }

    #[test]
    fn a_silent_server_is_asked_at_once_when_the_link_is_back() {
        let dir = std::env::temp_dir().join(format!("link-back-{}", uuid::Uuid::new_v4()));
        let paths = music_core::paths::Paths::new(Some(dir.clone()), Some(dir.clone()));
        let app = App::with(paths, music_core::settings::Settings::memory());
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let base = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        app.use_credentials(Some(music_core::keychain::StoredCredentials {
            base_url: base.to_string(),
            username: "tester".into(),
            password: "secret".into(),
        }));
        // Keeps the timer that asks a silent server again from starting.
        app.probing.store(true, std::sync::atomic::Ordering::SeqCst);
        app.server_went_silent();
        let server = Arc::new(crate::remote::http::tests::server(&dir, None));
        let link = ServerLink::new(app.clone(), server, "test".into());
        let found = app.runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(app.is_server_silent(), "nothing answers yet");
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
            tokio::spawn(answer_pings_and_hold_links_open(listener));
            tokio::spawn(async move { link.follow(&base, "key", "device").await });
            let started = Instant::now();
            while app.is_server_silent() && started.elapsed() < Duration::from_secs(5) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            !app.is_server_silent()
        });
        assert!(found, "still thought silent with the link open");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_stored_key_reads_as_swift_wrote_it() {
        let text = r#"{"key":"k-1","scopes":["read","admin"],"user":"someone","device":"dev-1"}"#;
        let stored: Stored = serde_json::from_str(text).unwrap();
        assert_eq!(stored.scopes, vec!["read", "admin"]);
        let back = serde_json::to_value(&stored).unwrap();
        assert_eq!(back["device"], "dev-1");
    }

    #[test]
    fn devices_and_keys_decode_with_their_optional_parts() {
        let devices: Vec<LinkDevice> = serde_json::from_str(
            r#"[{"id":"a","name":"Phone A","kind":"ios","online":true,"playing":true,"lastSeen":12.5},
                {"id":"b","name":"Desk B","online":false}]"#,
        )
        .unwrap();
        assert_eq!(devices[0].last_seen, Some(12.5));
        assert_eq!(devices[1].kind, None);
        let key: ApiKey = serde_json::from_str(
            r#"{"id":"1","name":"Home","scopes":["read","play"],"created":1.0,"lastUsed":null,"kind":"user"}"#,
        )
        .unwrap();
        assert_eq!(key.last_used, None);
        assert_eq!(error_of(br#"{"error":"Nope"}"#).as_deref(), Some("Nope"));
    }
}
