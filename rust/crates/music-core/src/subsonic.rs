use std::sync::Arc;

use md5::Md5;
use md5::digest::Digest;
use url::Url;

use crate::models::test_copy;
use crate::models::{PayloadKeyed, decode_payload};
use crate::server_route::ServerRoute;

pub struct SubsonicAuth;

pub const CLIENT_NAME: &str = "Music";
pub const API_VERSION: &str = "1.16.1";

impl SubsonicAuth {
    pub fn make_salt() -> String {
        let uuid = uuid_v4();
        uuid.chars().filter(|c| *c != '-').take(12).collect()
    }

    /// Subsonic mandates a salted MD5. MD5 is not a choice we are making here.
    pub fn token(password: &str, salt: &str) -> String {
        let mut hasher = Md5::new();
        hasher.update(password.as_bytes());
        hasher.update(salt.as_bytes());
        hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn query_items(
        username: &str,
        token: &str,
        salt: &str,
        query: &[(String, Option<String>)],
        repeated: &[(String, String)],
        client: &str,
    ) -> String {
        let mut items = vec![
            ("u".into(), Some(username.to_string())),
            ("t".into(), Some(token.to_string())),
            ("s".into(), Some(salt.to_string())),
            ("v".into(), Some(API_VERSION.to_string())),
            ("c".into(), Some(client.to_string())),
            ("f".into(), Some("json".to_string())),
        ];
        for (key, value) in query {
            if let Some(value) = value {
                items.push((key.clone(), Some(value.clone())));
            }
        }
        for (key, value) in repeated {
            items.push((key.clone(), Some(value.clone())));
        }
        items
            .into_iter()
            .map(|(key, value)| {
                format!(
                    "{}={}",
                    percent_encode(&key),
                    percent_encode(&value.unwrap_or_default())
                )
            })
            .collect::<Vec<_>>()
            .join("&")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_url(
        base_url: &Url,
        endpoint: &str,
        username: &str,
        token: &str,
        salt: &str,
        query: &[(String, Option<String>)],
        repeated: &[(String, String)],
        route: Option<&ServerRoute>,
        routed: bool,
        client: &str,
    ) -> Option<Url> {
        // Routed through the machine's in-use address when one is known; the address
        // set up otherwise (Swift: ServerRoute.shared always exists, here the client
        // may run without one).
        let base = match (routed, route) {
            (true, Some(route)) => route.resolve(base_url),
            _ => base_url.clone(),
        };
        let mut url = base.join(&format!("rest/{endpoint}")).ok()?;
        let query_string = Self::query_items(username, token, salt, query, repeated, client);
        url.set_query(Some(&query_string));
        Some(url)
    }
}

/// Percent-encode for a query component: everything but the unreserved set. A "+" left
/// bare reads as a space to the server, so it goes as %2B (Swift's `encodingPlus`).
fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn uuid_v4() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    // Not cryptographic randomness for keys -- a salt only -- but mix the clock and an
    // address so consecutive salts differ.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seed = nanos ^ (std::process::id() as u128) << 64;
    let mut state = seed as u64 | 1;
    let mut out = String::new();
    for _ in 0..4 {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let word = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
        out.push_str(&format!("{word:016x}"));
    }
    out
}

/// Builds authenticated URLs for endpoints that return *media* rather than JSON.
///
/// Media URLs are handed to the player and to the artwork cache, both of which key on
/// the URL. The salt is therefore fixed for the life of the session: a fresh salt per
/// call would produce a different URL for the same image on every access, so nothing
/// would ever cache-hit and the player would re-authenticate on every seek.
pub struct SubsonicSigner {
    pub base_url: Url,
    pub username: String,
    salt: String,
    token: String,
}

impl SubsonicSigner {
    pub fn new(credentials: &Credentials) -> Self {
        let salt = SubsonicAuth::make_salt();
        let token = SubsonicAuth::token(&credentials.password, &salt);
        Self {
            base_url: credentials.base_url.clone(),
            username: credentials.username.clone(),
            salt,
            token,
        }
    }

    pub fn url(&self, endpoint: &str, query: &[(String, Option<String>)]) -> Option<Url> {
        SubsonicAuth::build_url(
            &self.base_url,
            endpoint,
            &self.username,
            &self.token,
            &self.salt,
            query,
            &[],
            None,
            true,
            CLIENT_NAME,
        )
    }
}

#[derive(Clone)]
pub struct Credentials {
    pub base_url: Url,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    NotConfigured,
    Server(String),
    /// The server answered, with a Subsonic error: this request was refused -- an id it
    /// no longer has, say -- not the network or the server being down. Kept apart from
    /// `Server`, which also covers a reply that is not the server's at all (a captive
    /// portal's page), so the outbox can tell one bad item from no server.
    Rejected(String),
    Transport(String),
    /// Sent, but no answer came back: a timeout, or the connection dropped. Unlike
    /// `Transport`, the server may have acted on it, so a play sent again could count
    /// twice.
    Unanswered(String),
}

impl ClientError {
    pub fn message(&self) -> String {
        match self {
            ClientError::NotConfigured => "No server configured.".into(),
            ClientError::Server(m)
            | ClientError::Rejected(m)
            | ClientError::Transport(m)
            | ClientError::Unanswered(m) => m.clone(),
        }
    }

    /// Transport failures mean "the server was unreachable", which is what offline
    /// detection keys on. A server *error* means we reached it fine.
    pub fn is_transport(&self) -> bool {
        matches!(self, ClientError::Transport(_) | ClientError::Unanswered(_))
    }

    pub fn is_unanswered(&self) -> bool {
        matches!(self, ClientError::Unanswered(_))
    }

    /// A reqwest failure, classified the way Swift classed URLError codes: a timeout or
    /// a dropped connection is `Unanswered` (the server may have acted), anything else
    /// unreachable is `Transport`.
    pub fn from_request_error(error: &reqwest::Error) -> ClientError {
        let text = error.to_string();
        if error.is_timeout() {
            ClientError::Unanswered(text)
        } else {
            ClientError::Transport(text)
        }
    }

    /// A dropped or timed-out connection, or no route to the server: worth another try.
    /// A refusal is not.
    pub fn is_transient(&self) -> bool {
        self.is_transport()
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message())
    }
}

impl std::error::Error for ClientError {}

/// Endpoints whose whole point is changing the server. `MUSIC_TEST_COPY=1` blocks every
/// one of them (AGENTS.md: a test copy never writes): a copy run to check it keeps its hands off what the
/// real devices share.
const WRITE_ENDPOINTS: &[&str] = &[
    "star.view",
    "unstar.view",
    "setRating.view",
    "scrobble.view",
    "createPlaylist.view",
    "updatePlaylist.view",
    "deletePlaylist.view",
    "savePlayQueue.view",
    "createBookmark.view",
    "deleteBookmark.view",
    "startScan.view",
];

fn write_blocked(endpoint: &str) -> bool {
    test_copy::is_on() && WRITE_ENDPOINTS.contains(&endpoint)
}

#[derive(Clone)]
pub struct SubsonicClient {
    http: reqwest::Client,
    credentials: Option<Credentials>,
    route: Option<Arc<ServerRoute>>,
    hooks: Arc<Hooks>,
}

type AnswerHook = Arc<dyn Fn(std::time::Instant) + Send + Sync>;
type SilenceHook = Arc<dyn Fn(bool) + Send + Sync>;

#[derive(Default)]
struct Hooks {
    /// Told of every answer, with when its request was sent: the app's "showing saved
    /// copies" ends once a request sent after it began is answered.
    on_answer: std::sync::RwLock<Option<AnswerHook>>,
    /// Told of every request that got no answer at all -- refused, timed out, no route.
    /// `confirmed`: the quick question itself went unanswered. Any other request can go
    /// unanswered on its own -- one song whose file the server hangs reading -- while the
    /// server answers everything else, so that is only a reason to ask the quick question.
    on_silence: std::sync::RwLock<Option<SilenceHook>>,
}

pub const SLOW_REQUEST: f64 = 3.0;

pub fn record_if_slow(endpoint: &str, bytes: usize, started: std::time::Instant) {
    let elapsed = started.elapsed().as_secs_f64();
    if elapsed <= SLOW_REQUEST {
        return;
    }
    let size = if bytes >= 1_000_000 {
        format!("{} MB", bytes / 1_000_000)
    } else {
        format!("{} KB", (bytes / 1000).max(1))
    };
    crate::diagnostics::record_shared(
        endpoint,
        &format!("slow: answered after {}, {size}", crate::diagnostics::duration(elapsed)),
    );
}

fn record_failure(endpoint: &str, error: &ClientError, started: std::time::Instant) {
    crate::diagnostics::record_shared(
        endpoint,
        &format!(
            "{} after {}",
            error.message(),
            crate::diagnostics::duration(started.elapsed().as_secs_f64())
        ),
    );
}

impl SubsonicClient {
    pub fn clone_for_tasks(&self) -> Self {
        self.clone()
    }

    pub fn new() -> Self {
        Self::with_route(None)
    }

    pub fn with_route(route: Option<Arc<ServerRoute>>) -> Self {
        // The default 60s timeout is why offline apps feel broken: every tap hangs for a
        // minute before falling back. Offline detection is only as fast as the failure,
        // and this server is on the LAN.
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .expect("reqwest client");
        Self {
            http,
            credentials: None,
            route,
            hooks: Arc::new(Hooks::default()),
        }
    }

    pub fn set_on_answer(&self, hook: impl Fn(std::time::Instant) + Send + Sync + 'static) {
        *self.hooks.on_answer.write().unwrap() = Some(Arc::new(hook));
    }

    pub fn set_on_silence(&self, hook: impl Fn(bool) + Send + Sync + 'static) {
        *self.hooks.on_silence.write().unwrap() = Some(Arc::new(hook));
    }

    fn answered(&self, started: std::time::Instant) {
        let hook = self.hooks.on_answer.read().unwrap().clone();
        if let Some(hook) = hook {
            hook(started);
        }
    }

    fn unanswered(&self, confirmed: bool) {
        let hook = self.hooks.on_silence.read().unwrap().clone();
        if let Some(hook) = hook {
            hook(confirmed);
        }
    }

    async fn send(&self, endpoint: &str, request: reqwest::RequestBuilder) -> Result<serde_json::Value, ClientError> {
        let started = std::time::Instant::now();
        let answer = match request.send().await {
            Ok(a) => a,
            Err(e) => {
                let error = ClientError::from_request_error(&e);
                record_failure(endpoint, &error, started);
                self.unanswered(false);
                return Err(error);
            }
        };
        let bytes = match answer.bytes().await {
            Ok(b) => b,
            Err(e) => {
                let error = ClientError::from_request_error(&e);
                record_failure(endpoint, &error, started);
                self.unanswered(false);
                return Err(error);
            }
        };
        record_if_slow(endpoint, bytes.len(), started);
        self.answered(started);
        serde_json::from_slice(&bytes).map_err(|e| ClientError::Server(format!("unreadable answer: {e}")))
    }

    pub fn configure(&mut self, credentials: Option<Credentials>) {
        self.credentials = credentials;
    }

    pub fn make_signer(&self) -> Option<SubsonicSigner> {
        self.credentials.as_ref().map(SubsonicSigner::new)
    }

    fn data_url(
        &self,
        endpoint: &str,
        query: &[(String, Option<String>)],
        repeated: &[(String, String)],
    ) -> Result<Url, ClientError> {
        let credentials = self.credentials.as_ref().ok_or(ClientError::NotConfigured)?;
        let salt = SubsonicAuth::make_salt();
        let token = SubsonicAuth::token(&credentials.password, &salt);
        SubsonicAuth::build_url(
            &credentials.base_url,
            endpoint,
            &credentials.username,
            &token,
            &salt,
            query,
            repeated,
            self.route.as_deref(),
            true,
            CLIENT_NAME,
        )
        .ok_or(ClientError::NotConfigured)
    }

    /// Same parameters, moved into a form body: a 292-track playlist's save is ~7 KB of
    /// repeated `id=` parameters, and a URL that long is not something to rely on.
    async fn post(
        &self,
        endpoint: &str,
        query: &[(String, Option<String>)],
        repeated: &[(String, String)],
        client: &str,
    ) -> Result<serde_json::Value, ClientError> {
        let credentials = self.credentials.as_ref().ok_or(ClientError::NotConfigured)?;
        if write_blocked(endpoint) {
            return Ok(serde_json::json!({"subsonic-response": {"status": "ok"}}));
        }
        let salt = SubsonicAuth::make_salt();
        let token = SubsonicAuth::token(&credentials.password, &salt);
        let body = SubsonicAuth::query_items(&credentials.username, &token, &salt, query, repeated, client);
        let base = match self.route.as_deref() {
            Some(route) => route.resolve(&credentials.base_url),
            None => credentials.base_url.clone(),
        };
        let url = base
            .join(&format!("rest/{endpoint}"))
            .map_err(|_| ClientError::NotConfigured)?;
        self.send(
            endpoint,
            self.http
                .post(url)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body),
        )
        .await
    }

    async fn fetch(
        &self,
        endpoint: &str,
        query: &[(String, Option<String>)],
        repeated: &[(String, String)],
    ) -> Result<serde_json::Value, ClientError> {
        // The one road to the server for data: a test copy never writes, whoever asks.
        if write_blocked(endpoint) {
            return Err(ClientError::Server("A test copy does not write to the server.".into()));
        }
        let url = self.data_url(endpoint, query, repeated)?;
        self.send(endpoint, self.http.get(url)).await
    }

    async fn get<T: PayloadKeyed>(
        &self,
        endpoint: &str,
        query: &[(String, Option<String>)],
        repeated: &[(String, String)],
    ) -> Result<T, ClientError> {
        if write_blocked(endpoint) {
            // A test copy: the write is skipped, and the caller sees an empty answer
            // rather than a refusal. The payload key stands in as "nothing".
            return Err(ClientError::Server("Server returned no data.".into()));
        }
        let envelope = self.fetch(endpoint, query, repeated).await?;
        self.envelope::<T>(&envelope, endpoint)
    }

    fn envelope<T: PayloadKeyed>(&self, envelope: &serde_json::Value, _endpoint: &str) -> Result<T, ClientError> {
        let response = envelope
            .get("subsonic-response")
            .ok_or_else(|| ClientError::Server("Unexpected response from server.".into()))?;
        if let Some(error) = response.get("error") {
            let message = error
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("refused")
                .to_string();
            return Err(ClientError::Rejected(message));
        }
        decode_payload::<T>(response).map_err(|e| {
            // Thrown and, behind a `try?`, gone: so said here.
            ClientError::Server(format!("unreadable answer: {e}"))
        })
    }

    async fn status(&self, data: &serde_json::Value, _endpoint: &str) -> Result<Option<String>, ClientError> {
        let response = data
            .get("subsonic-response")
            .ok_or_else(|| ClientError::Server("Unexpected response from server.".into()))?;
        if let Some(error) = response.get("error") {
            let message = error
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("refused")
                .to_string();
            return Err(ClientError::Rejected(message));
        }
        Ok(response.get("status").and_then(|s| s.as_str()).map(String::from))
    }

    async fn perform(
        &self,
        endpoint: &str,
        query: &[(String, Option<String>)],
        repeated: &[(String, String)],
    ) -> Result<(), ClientError> {
        if write_blocked(endpoint) {
            return Ok(());
        }
        let data = self.fetch(endpoint, query, repeated).await?;
        let status = self.status(&data, endpoint).await?;
        if status.as_deref() != Some("ok") {
            return Err(ClientError::Server("Server rejected the request.".into()));
        }
        Ok(())
    }

    pub async fn ping(&self) -> Result<(), ClientError> {
        self.perform("ping.view", &[], &[]).await
    }

    pub async fn ping_with_timeout(&self, timeout: std::time::Duration) -> Result<(), ClientError> {
        let url = self.data_url("ping.view", &[], &[])?;
        let started = std::time::Instant::now();
        match self.http.get(url).timeout(timeout).send().await {
            Ok(_) => {
                self.answered(started);
                Ok(())
            }
            Err(e) => {
                let error = ClientError::from_request_error(&e);
                record_failure("ping.view", &error, started);
                self.unanswered(true);
                Err(error)
            }
        }
    }

    /// Whether the server answers at `host`, one of its machine's addresses, whichever
    /// is in use: a Subsonic answer, not just any, since on a stranger's network the
    /// address set up can belong to something else.
    pub async fn answers_at(&self, host: &str, timeout: std::time::Duration) -> bool {
        let Some(credentials) = &self.credentials else {
            return false;
        };
        let salt = SubsonicAuth::make_salt();
        let token = SubsonicAuth::token(&credentials.password, &salt);
        let base = ServerRoute::swap_host(&credentials.base_url, host);
        let Some(url) = SubsonicAuth::build_url(
            &base,
            "ping.view",
            &credentials.username,
            &token,
            &salt,
            &[],
            &[],
            None,
            false,
            CLIENT_NAME,
        ) else {
            return false;
        };
        let client = reqwest::Client::builder().timeout(timeout).build().ok();
        let Some(client) = client else { return false };
        let Ok(answer) = client.get(url).send().await else {
            return false;
        };
        let Ok(text) = answer.text().await else {
            return false;
        };
        text.chars().take(200).collect::<String>().contains("subsonic-response")
    }
}

impl Default for SubsonicClient {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(serde::Deserialize)]
pub struct FetchedSong {
    #[serde(flatten)]
    pub song: crate::models::Song,
}

impl PayloadKeyed for FetchedSong {
    const PAYLOAD_KEY: &'static str = "song";
}

mod reads;
mod writes;

pub use writes::{CreatedPlaylist, StarKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plus_in_a_query_stays_a_plus() {
        // A bare "+" in a query is a space to the service.
        let items = SubsonicAuth::query_items(
            "u",
            "t",
            "s",
            &[
                ("q".into(), Some("salt + cedar".into())),
                ("limit".into(), Some("5".into())),
            ],
            &[],
            CLIENT_NAME,
        );
        assert!(items.contains("q=salt%20%2B%20cedar"), "{items}");
    }

    #[test]
    fn the_token_is_md5_of_password_and_salt() {
        // Verified against Python's hashlib and Swift's CryptoKit.
        assert_eq!(SubsonicAuth::token("abc", "xyz"), "70fb874a43097a25234382390c0baeb3");
    }

    #[test]
    fn salts_look_like_uuids_without_dashes() {
        let salt = SubsonicAuth::make_salt();
        assert_eq!(salt.len(), 12);
        assert!(salt.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[tokio::test]
    async fn another_address_is_asked_on_the_port_set_up() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 4096];
                    let _ = socket.read(&mut buf).await;
                    let body = r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        let mut client = SubsonicClient::new();
        client.configure(Some(Credentials {
            base_url: Url::parse(&format!("http://192.0.2.1:{port}")).unwrap(),
            username: "tester".into(),
            password: "secret".into(),
        }));
        assert!(client.answers_at("127.0.0.1", std::time::Duration::from_secs(2)).await);
    }
}
