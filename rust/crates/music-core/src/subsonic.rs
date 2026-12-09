//! Talks to Navidrome over the Subsonic/OpenSubsonic API.
//!
//! Everything the app knows about the library comes through here. Play counts, ratings
//! and playlists deliberately live on the server rather than in the app, so the desktop
//! client and this one stay in sync without either owning state.

use std::sync::Arc;

use md5::Md5;
use md5::digest::Digest;
use url::Url;

use crate::models::test_copy;
use crate::models::{PayloadKeyed, decode_payload};
use crate::server_route::ServerRoute;

/// Auth parameters and URL building. Port of `SubsonicAuth`.
pub struct SubsonicAuth;

pub const CLIENT_NAME: &str = "Music";
pub const API_VERSION: &str = "1.16.1";

impl SubsonicAuth {
    /// A fresh 12-hex-character salt (UUID without dashes, first 12 characters).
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

    /// The query for an authenticated request: the fixed parameters plus the caller's,
    /// with the repeated ones after them.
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

    /// Builds the full request URL. `routed: false` for a URL that names its host on
    /// purpose (`answers_at`).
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

/// A random 128-bit value, hex, as dashes-removed UUID.
fn uuid_v4() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    // Not cryptographic randomness for keys -- a salt only -- but mix the clock and an
    // address so consecutive salts differ.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seed = nanos ^ (std::process::id() as u128) << 64;
    // xorshift64* a few times to fill 128 bits.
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

/// What a failed request is reported as.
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

/// The client. One per configured server; the UIs hold it behind an `Arc`. Cloning is cheap
/// (the connection pool is shared), so a background task takes its own.
#[derive(Clone)]
pub struct SubsonicClient {
    http: reqwest::Client,
    credentials: Option<Credentials>,
    route: Option<Arc<ServerRoute>>,
    hooks: Arc<Hooks>,
}

type AnswerHook = Arc<dyn Fn(std::time::Instant) + Send + Sync>;
type SilenceHook = Arc<dyn Fn(bool) + Send + Sync>;

/// Shared by every copy of a client (`clone_for_tasks`).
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

/// Slower than this and an answer that worked goes in the log anyway.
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
    /// A copy for a background task, sharing the connection pool.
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

    /// Sends a request, telling the hooks and the log how it went.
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

    /// A synchronous snapshot for building media URLs off the client.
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

    /// A decoded payload: the envelope's error kept apart, the payload reached through
    /// its key.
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

    /// An answer that is only a status, read, and recorded when it is a refusal.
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

    /// For endpoints whose only meaningful answer is success or failure.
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

    // MARK: - Session

    pub async fn ping(&self) -> Result<(), ClientError> {
        self.perform("ping.view", &[], &[]).await
    }

    /// The smallest question, with a short wait: whether the server answers at all.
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
        // A URL that names its host on purpose: unrouted.
        let base = Url::parse(&format!("http://{host}")).ok();
        let Some(base) = base else { return false };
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

    // MARK: - Reads (the app's calls, in Swift's order)

    pub async fn albums(
        &self,
        sort: &str,
        size: i64,
        offset: i64,
        genre: Option<&str>,
    ) -> Result<Vec<crate::models::Album>, ClientError> {
        let type_ = if genre.is_some() { "byGenre" } else { sort };
        let result = self
            .get::<crate::models::AlbumList2>(
                "getAlbumList2.view",
                &[
                    ("genre".into(), genre.map(String::from)),
                    ("offset".into(), Some(offset.to_string())),
                    ("size".into(), Some(size.to_string())),
                    ("type".into(), Some(type_.to_string())),
                ],
                &[],
            )
            .await?;
        Ok(result.album.unwrap_or_default())
    }

    pub async fn album_detail(&self, id: &str) -> Result<crate::models::AlbumDetail, ClientError> {
        self.get("getAlbum.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    fn scoped(query: &mut Vec<(String, Option<String>)>, scope: &crate::cache::LibraryScope) {
        query.push(("musicFolderId".into(), scope.query_value()));
    }

    pub async fn music_folders(&self) -> Result<Vec<crate::models::MusicFolder>, ClientError> {
        Ok(self
            .get::<crate::models::MusicFolders>("getMusicFolders.view", &[], &[])
            .await?
            .music_folder
            .unwrap_or_default())
    }

    /// `getAlbumList2` with the music folder in view.
    pub async fn albums_in(
        &self,
        sort: &str,
        size: i64,
        offset: i64,
        scope: &crate::cache::LibraryScope,
        genre: Option<&str>,
    ) -> Result<Vec<crate::models::Album>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("genre".into(), genre.map(String::from)),
            ("offset".into(), Some(offset.to_string())),
            ("size".into(), Some(size.to_string())),
            (
                "type".into(),
                Some(if genre.is_some() {
                    "byGenre".into()
                } else {
                    sort.to_string()
                }),
            ),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::AlbumList2>("getAlbumList2.view", &query, &[])
            .await?
            .album
            .unwrap_or_default())
    }

    pub async fn albums_by_year(
        &self,
        from: i64,
        to: i64,
        size: i64,
        offset: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::Album>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("fromYear".into(), Some(from.to_string())),
            ("offset".into(), Some(offset.to_string())),
            ("size".into(), Some(size.to_string())),
            ("toYear".into(), Some(to.to_string())),
            ("type".into(), Some("byYear".into())),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::AlbumList2>("getAlbumList2.view", &query, &[])
            .await?
            .album
            .unwrap_or_default())
    }

    pub async fn artists(
        &self,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::ArtistIndex>, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::ArtistsRoot>("getArtists.view", &query, &[])
            .await?
            .index
            .unwrap_or_default())
    }

    pub async fn folder_indexes(
        &self,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::ArtistIndex>, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::FolderIndexes>("getIndexes.view", &query, &[])
            .await?
            .index
            .unwrap_or_default())
    }

    pub async fn music_directory(&self, id: &str) -> Result<crate::models::MusicDirectory, ClientError> {
        self.get("getMusicDirectory.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn artist_detail(&self, id: &str) -> Result<crate::models::ArtistDetail, ClientError> {
        self.get("getArtist.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    /// Every song of an artist, album by album in release order (albums fetched together).
    pub async fn artist_songs(&self, id: &str) -> Result<Vec<crate::models::Song>, ClientError> {
        let detail = self.artist_detail(id).await?;
        let mut albums = detail.albums().to_vec();
        albums.sort_by_key(|a| a.year.unwrap_or(0));
        let details = futures_util::future::join_all(albums.iter().map(|a| self.album_detail(&a.id))).await;
        Ok(details
            .into_iter()
            .flat_map(|d| d.map(|d| d.songs().to_vec()).unwrap_or_default())
            .collect())
    }

    pub async fn top_songs(&self, artist: &str, count: i64) -> Result<Vec<crate::models::Song>, ClientError> {
        let query = vec![
            ("artist".into(), Some(artist.to_string())),
            ("count".into(), Some(count.to_string())),
        ];
        Ok(self
            .get::<crate::models::TopSongs>("getTopSongs.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn playlists(&self) -> Result<Vec<crate::models::Playlist>, ClientError> {
        Ok(self
            .get::<crate::models::Playlists>("getPlaylists.view", &[], &[])
            .await?
            .playlist
            .unwrap_or_default())
    }

    pub async fn playlist_detail(&self, id: &str) -> Result<crate::models::PlaylistDetail, ClientError> {
        self.get("getPlaylist.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn genres(&self, scope: &crate::cache::LibraryScope) -> Result<Vec<crate::models::Genre>, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::Genres>("getGenres.view", &query, &[])
            .await?
            .genre
            .unwrap_or_default())
    }

    pub async fn songs_by_genre(
        &self,
        genre: &str,
        count: i64,
        offset: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::Song>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("count".into(), Some(count.to_string())),
            ("genre".into(), Some(genre.to_string())),
            ("offset".into(), Some(offset.to_string())),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::SongsByGenre>("getSongsByGenre.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn starred(&self, scope: &crate::cache::LibraryScope) -> Result<crate::models::Starred2, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        self.get("getStarred2.view", &query, &[]).await
    }

    pub async fn random_songs(
        &self,
        size: i64,
        genre: Option<&str>,
        from_year: Option<i64>,
        to_year: Option<i64>,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::Song>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("fromYear".into(), from_year.map(|y| y.to_string())),
            ("genre".into(), genre.map(String::from)),
            ("size".into(), Some(size.to_string())),
            ("toYear".into(), to_year.map(|y| y.to_string())),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::RandomSongs>("getRandomSongs.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn artist_info(&self, id: &str, similar_count: i64) -> Result<crate::models::ArtistInfo, ClientError> {
        let query = vec![
            ("count".into(), Some(similar_count.to_string())),
            ("id".into(), Some(id.to_string())),
        ];
        self.get("getArtistInfo2.view", &query, &[]).await
    }

    pub async fn album_info(&self, id: &str) -> Result<crate::models::AlbumInfo, ClientError> {
        self.get("getAlbumInfo2.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn lyrics(&self, song_id: &str) -> Result<Vec<crate::models::StructuredLyrics>, ClientError> {
        Ok(self
            .get::<crate::models::LyricsList>(
                "getLyricsBySongId.view",
                &[("id".into(), Some(song_id.to_string()))],
                &[],
            )
            .await?
            .structured_lyrics
            .unwrap_or_default())
    }

    /// A seed with no id (imported history, a video) is not asked about: the server refuses it.
    pub async fn similar_songs(&self, id: &str, count: i64) -> Result<Vec<crate::models::Song>, ClientError> {
        if id.is_empty() {
            return Ok(Vec::new());
        }
        let query = vec![
            ("count".into(), Some(count.to_string())),
            ("id".into(), Some(id.to_string())),
        ];
        Ok(self
            .get::<crate::models::SimilarSongs>("getSimilarSongs2.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn search(&self, query: &str) -> Result<crate::models::SearchResult3, ClientError> {
        self.search_in(query, 8, 12, 30, &crate::cache::LibraryScope::All).await
    }

    /// `search3` with Swift's counts and the library to look in.
    pub async fn search_in(
        &self,
        query: &str,
        artist_count: i64,
        album_count: i64,
        song_count: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<crate::models::SearchResult3, ClientError> {
        self.search_page(query, artist_count, album_count, song_count, 0, 0, 0, scope)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn search_page(
        &self,
        query: &str,
        artist_count: i64,
        album_count: i64,
        song_count: i64,
        artist_offset: i64,
        album_offset: i64,
        song_offset: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<crate::models::SearchResult3, ClientError> {
        let mut q: Vec<(String, Option<String>)> = vec![
            ("albumCount".into(), Some(album_count.to_string())),
            ("albumOffset".into(), Some(album_offset.to_string())),
            ("artistCount".into(), Some(artist_count.to_string())),
            ("artistOffset".into(), Some(artist_offset.to_string())),
            ("query".into(), Some(query.to_string())),
            ("songCount".into(), Some(song_count.to_string())),
            ("songOffset".into(), Some(song_offset.to_string())),
        ];
        Self::scoped(&mut q, scope);
        self.get("search3.view", &q, &[]).await
    }

    /// One song by id, for the cases where an id is all there is.
    pub async fn song(&self, id: &str) -> Result<crate::models::Song, ClientError> {
        let fetched = self
            .get::<FetchedSong>("getSong.view", &[("id".into(), Some(id.to_string()))], &[])
            .await?;
        Ok(fetched.song)
    }

    // MARK: - Writes (the server stays the source of truth)

    /// `time` is epoch milliseconds of the *listen*, not of the request, so a scrobble
    /// flushed from the outbox days later is still recorded correctly.
    pub async fn scrobble(&self, id: &str, submission: bool, listened_at_ms: Option<i64>) -> Result<(), ClientError> {
        self.perform(
            "scrobble.view",
            &[
                ("id".into(), Some(id.to_string())),
                ("submission".into(), Some(submission.to_string())),
                ("time".into(), listened_at_ms.map(|t| t.to_string())),
            ],
            &[],
        )
        .await
    }

    pub async fn star(&self, id: &str, kind: StarKind) -> Result<(), ClientError> {
        self.perform(
            "star.view",
            &[(kind.parameter().to_string(), Some(id.to_string()))],
            &[],
        )
        .await
    }

    pub async fn unstar(&self, id: &str, kind: StarKind) -> Result<(), ClientError> {
        self.perform_unstar(&[(kind.parameter().to_string(), Some(id.to_string()))])
            .await
    }

    async fn perform_unstar(&self, query: &[(String, Option<String>)]) -> Result<(), ClientError> {
        self.perform("unstar.view", query, &[]).await
    }

    pub async fn set_rating(&self, id: &str, rating: i64) -> Result<(), ClientError> {
        self.perform(
            "setRating.view",
            &[
                ("id".into(), Some(id.to_string())),
                ("rating".into(), Some(rating.to_string())),
            ],
            &[],
        )
        .await
    }

    // MARK: - Playlists (read-write)

    /// Returns the created playlist, so the caller can navigate straight to it.
    pub async fn create_playlist(
        &self,
        name: &str,
        song_ids: &[String],
    ) -> Result<crate::models::Playlist, ClientError> {
        let repeated: Vec<(String, String)> = song_ids.iter().map(|id| ("songId".to_string(), id.clone())).collect();
        let created = self
            .get::<CreatedPlaylist>(
                "createPlaylist.view",
                &[("name".into(), Some(name.to_string()))],
                &repeated,
            )
            .await?;
        Ok(created.playlist)
    }

    /// Appends. `songIdToAdd` always adds to the end -- there is no insert-at-index in
    /// the API.
    pub async fn add_to_playlist(&self, id: &str, song_ids: &[String]) -> Result<(), ClientError> {
        if song_ids.is_empty() {
            return Ok(());
        }
        let repeated: Vec<(String, String)> = song_ids
            .iter()
            .map(|song| ("songIdToAdd".to_string(), song.clone()))
            .collect();
        self.perform(
            "updatePlaylist.view",
            &[("playlistId".into(), Some(id.to_string()))],
            &repeated,
        )
        .await
    }

    /// Indices are positions in the playlist as the server currently has it, so they
    /// are only valid against a freshly fetched copy.
    pub async fn remove_from_playlist(&self, id: &str, indices: &[i64]) -> Result<(), ClientError> {
        if indices.is_empty() {
            return Ok(());
        }
        let repeated: Vec<(String, String)> = indices
            .iter()
            .map(|i| ("songIndexToRemove".to_string(), i.to_string()))
            .collect();
        self.perform(
            "updatePlaylist.view",
            &[("playlistId".into(), Some(id.to_string()))],
            &repeated,
        )
        .await
    }

    pub async fn rename_playlist(&self, id: &str, name: &str, comment: Option<&str>) -> Result<(), ClientError> {
        self.perform(
            "updatePlaylist.view",
            &[
                ("playlistId".into(), Some(id.to_string())),
                ("name".into(), Some(name.to_string())),
                ("comment".into(), comment.map(String::from)),
            ],
            &[],
        )
        .await
    }

    pub async fn delete_playlist(&self, id: &str) -> Result<(), ClientError> {
        self.perform("deletePlaylist.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    // MARK: - Play queue (cross-device)

    /// The queue as last saved by any of this user's clients.
    pub async fn saved_queue(&self) -> Result<crate::models::SavedQueue, ClientError> {
        self.get("getPlayQueue.view", &[], &[]).await
    }

    /// `position` is milliseconds into the current track. `client` is what the server
    /// records as `changedBy`: each device's own name, so the phone and the desktop can
    /// tell each other's saves from their own.
    pub async fn save_queue(
        &self,
        song_ids: &[String],
        current_id: Option<&str>,
        position_milliseconds: i64,
        client: &str,
    ) -> Result<(), ClientError> {
        if song_ids.is_empty() {
            return Ok(());
        }
        let repeated: Vec<(String, String)> = song_ids.iter().map(|id| ("id".to_string(), id.clone())).collect();
        let data = self
            .post(
                "savePlayQueue.view",
                &[
                    ("current".into(), current_id.map(String::from)),
                    ("position".into(), Some(position_milliseconds.max(0).to_string())),
                ],
                &repeated,
                client,
            )
            .await?;
        self.status(&data, "savePlayQueue.view").await?;
        Ok(())
    }

    // MARK: - Resume positions

    pub async fn bookmarks(&self) -> Result<Vec<crate::models::Bookmark>, ClientError> {
        Ok(self
            .get::<crate::models::BookmarkList>("getBookmarks.view", &[], &[])
            .await?
            .bookmark
            .unwrap_or_default())
    }

    pub async fn create_bookmark(
        &self,
        id: &str,
        position_milliseconds: i64,
        comment: Option<&str>,
    ) -> Result<(), ClientError> {
        self.perform(
            "createBookmark.view",
            &[
                ("comment".into(), comment.map(String::from)),
                ("id".into(), Some(id.to_string())),
                ("position".into(), Some(position_milliseconds.max(0).to_string())),
            ],
            &[],
        )
        .await
    }

    pub async fn delete_bookmark(&self, id: &str) -> Result<(), ClientError> {
        self.perform("deleteBookmark.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    // MARK: - Now playing elsewhere

    pub async fn now_playing(&self) -> Result<Vec<crate::models::NowPlayingEntry>, ClientError> {
        Ok(self
            .get::<crate::models::NowPlayingList>("getNowPlaying.view", &[], &[])
            .await?
            .entry
            .unwrap_or_default())
    }

    // MARK: - Library scan

    pub async fn scan_status(&self) -> Result<crate::models::ScanStatus, ClientError> {
        self.get("getScanStatus.view", &[], &[]).await
    }

    /// Returns the status the server reports immediately, which is usually
    /// `scanning: true`.
    pub async fn start_scan(&self) -> Result<crate::models::ScanStatus, ClientError> {
        self.get("startScan.view", &[], &[]).await
    }
}

/// `createPlaylist.view`: the payload *is* the playlist.
#[derive(serde::Deserialize)]
pub struct CreatedPlaylist {
    #[serde(flatten)]
    pub playlist: crate::models::Playlist,
}

impl crate::models::PayloadKeyed for CreatedPlaylist {
    const PAYLOAD_KEY: &'static str = "playlist";
}

/// Which kind of thing a star is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarKind {
    Song,
    Album,
    Artist,
}

impl StarKind {
    pub fn parameter_name(&self) -> &'static str {
        match self {
            StarKind::Song => "song",
            StarKind::Album => "album",
            StarKind::Artist => "artist",
        }
    }

    pub fn parameter(&self) -> &'static str {
        match self {
            StarKind::Song => "id",
            StarKind::Album => "albumId",
            StarKind::Artist => "artistId",
        }
    }
}

impl Default for SubsonicClient {
    fn default() -> Self {
        Self::new()
    }
}

/// `getSong.view` — the payload *is* the song.
#[derive(serde::Deserialize)]
pub struct FetchedSong {
    #[serde(flatten)]
    pub song: crate::models::Song,
}

impl PayloadKeyed for FetchedSong {
    const PAYLOAD_KEY: &'static str = "song";
}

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
}
