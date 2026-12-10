//! Our own sonic analysis service (`server/sonic`, running beside Navidrome): Plex's
//! sonic analysis, rebuilt. Port of the client half of `SonicClient.swift`.
//!
//! Every call is optional by design: a track not analysed yet answers 404, which is
//! nil here, and a service that cannot be reached is an error the caller treats as "use
//! what Navidrome has instead".

use serde::de::DeserializeOwned;
use url::Url;

use crate::server_route::ServerRoute;

/// Plexamp's seekbar shape, from loudness readings in LUFS to bar heights in points —
/// `ProcessLoudnessData` in Plexamp's player, with its constants: readings floored at
/// −35, squared for contrast, normalised, given a 1.2 power curve, and scaled so the
/// loudest point is `maximumHeight` tall.
pub struct SeekbarShape;

impl SeekbarShape {
    pub const FLOOR: f32 = -35.0;
    pub const MAXIMUM_HEIGHT: f32 = 35.0;

    pub fn heights(from_levels: &[f32]) -> Vec<f32> {
        let mut values: Vec<f32> = from_levels
            .iter()
            .map(|&level| {
                let mut value = (level.max(Self::FLOOR) - Self::FLOOR) * (100.0 / -Self::FLOOR);
                value *= value / 100.0 * 1.5;
                if value.is_finite() { value } else { 3.0 }
            })
            .collect();
        if let Some(top) = values.iter().copied().reduce(f32::max)
            && top != 0.0
        {
            values = values.iter().map(|v| v * (90.0 / 2.2) / top).collect();
        }
        let curved: Vec<f32> = values.iter().map(|v| v.powf(1.2) / 2.4).collect();
        let peak = curved.iter().copied().reduce(f32::max);
        match peak {
            Some(peak) if peak != 0.0 => curved.iter().map(|v| v * (Self::MAXIMUM_HEIGHT / peak)).collect(),
            _ => vec![0.0; curved.len()],
        }
    }

    /// Resamples to `count` points by linear interpolation, as Plexamp does before
    /// drawing, so the curve has the same detail whatever the source had.
    pub fn interpolate(values: &[f32], count: usize) -> Vec<f32> {
        if count == 0 || values.is_empty() {
            return Vec::new();
        }
        if values.len() > 1 && count > 1 {
            return (0..count)
                .map(|index| {
                    let position = index as f32 * (values.len() - 1) as f32 / (count - 1) as f32;
                    let lower = position as usize;
                    let upper = (lower + 1).min(values.len() - 1);
                    let fraction = position - lower as f32;
                    values[lower] + (values[upper] - values[lower]) * fraction
                })
                .collect();
        }
        vec![values[0]; count]
    }
}

#[derive(Debug, Clone)]
pub struct SonicError {
    pub kind: SonicErrorKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SonicErrorKind {
    BadURL,
    NotFound,
    Status(u16),
    /// The service read the request and said no, in its own words.
    Refused(String),
    /// A transport failure (unreachable, refused, timed out).
    Transport(String),
}

impl SonicError {
    pub fn status(code: u16) -> Self {
        Self {
            kind: SonicErrorKind::Status(code),
        }
    }

    /// Whether a failure is the service's as a whole — not reached, not let in, or
    /// failing — rather than about the one track asked after.
    ///
    /// A reply that arrived but could not be read is about that track alone. The service
    /// once sent `NaN` in the levels of every 96 kHz track, 2,887 of them, and a reply
    /// with `NaN` is not JSON; taken for the service being down, any one of those tracks
    /// blanked every seekbar for the two minutes after it.
    pub fn is_service_wide(&self) -> bool {
        match &self.kind {
            SonicErrorKind::Transport(_) => true,
            SonicErrorKind::BadURL => true,
            SonicErrorKind::NotFound | SonicErrorKind::Refused(_) => false,
            SonicErrorKind::Status(code) => *code >= 500 || *code == 401 || *code == 403,
        }
    }
}

impl std::fmt::Display for SonicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.kind {
            SonicErrorKind::BadURL => write!(f, "bad URL"),
            SonicErrorKind::NotFound => write!(f, "not found"),
            SonicErrorKind::Status(code) => write!(f, "status {code}"),
            SonicErrorKind::Refused(said) => write!(f, "{said}"),
            SonicErrorKind::Transport(said) => write!(f, "{said}"),
        }
    }
}

impl std::error::Error for SonicError {}

/// Paths and queries, so they are tested: sorted, "+" kept a "+", spaces in a path
/// segment percent-encoded.
pub fn build_url(base: &Url, route: Option<&ServerRoute>, path: &str, query: &[(String, String)]) -> Option<Url> {
    let base = match route {
        Some(route) => route.resolve(base),
        None => base.clone(),
    };
    let mut url = base.join(path).ok()?;
    if !query.is_empty() {
        // Sorted, so the same request is always the same URL.
        let mut sorted: Vec<&(String, String)> = query.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let encoded = sorted
            .iter()
            .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
            .collect::<Vec<_>>()
            .join("&");
        url.set_query(Some(&encoded));
    }
    Some(url)
}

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

/// The client. One per configured service.
#[derive(Clone)]
pub struct SonicClient {
    http: reqwest::Client,
    pub configuration: Configuration,
    route: Option<std::sync::Arc<ServerRoute>>,
}

/// Kept under `sonic.configuration` as Swift's Codable wrote it: `{"baseURL":..,"token":..}`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Configuration {
    #[serde(rename = "baseURL")]
    pub base_url: Url,
    /// Sent as `X-Sonic-Token` when set. The service is LAN-only; this is for a host
    /// that wants one anyway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// The service's port where it runs, beside the music server.
pub const PORT: u16 = 8650;

impl Configuration {
    /// The service on the music server's own machine, at its port: where it runs, beside
    /// Navidrome, unless Settings names another address. None for an address with no host.
    pub fn beside(server: &str) -> Option<Configuration> {
        let mut base_url = Url::parse(server).ok()?;
        base_url.host_str()?;
        base_url.set_port(Some(PORT)).ok()?;
        base_url.set_path("");
        base_url.set_query(None);
        base_url.set_fragment(None);
        Some(Configuration { base_url, token: None })
    }

    /// Before any server is signed in to: this machine, where nothing may answer.
    pub fn unconfigured() -> Configuration {
        Configuration {
            base_url: Url::parse("http://localhost:8650").unwrap(),
            token: None,
        }
    }
}

impl SonicClient {
    pub fn new(configuration: Configuration) -> Self {
        Self::with_route(configuration, None)
    }

    pub fn with_route(configuration: Configuration, route: Option<std::sync::Arc<ServerRoute>>) -> Self {
        Self {
            http: reqwest::Client::new(),
            configuration,
            route,
        }
    }

    pub fn url(&self, path: &str, query: &[(String, String)]) -> Option<Url> {
        build_url(&self.configuration.base_url, self.route.as_deref(), path, query)
    }

    fn request(&self, url: Url) -> reqwest::RequestBuilder {
        let mut request = self.http.get(url);
        if let Some(token) = self.configuration.token.as_deref().filter(|t| !t.is_empty()) {
            request = request.header("X-Sonic-Token", token);
        }
        request
    }

    /// Nil for a 404 — not analysed, or not known — and an error for anything else.
    pub async fn get_if_present<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(String, String)],
        timeout: std::time::Duration,
    ) -> Result<Option<T>, SonicError> {
        let url = self.url(path, query).ok_or(SonicError {
            kind: SonicErrorKind::BadURL,
        })?;
        let answer = self
            .request(url)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| SonicError {
                kind: SonicErrorKind::Transport(e.to_string()),
            })?;
        let status = answer.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&status) {
            return Err(SonicError::status(status));
        }
        let data = answer.bytes().await.map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        // A reply with NaN is not JSON, and must not be taken for a working service.
        serde_json::from_slice(&data).map(Some).map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(format!("unreadable: {e}")),
        })
    }

    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(String, String)],
        timeout: std::time::Duration,
    ) -> Result<T, SonicError> {
        self.get_if_present(path, query, timeout).await?.ok_or(SonicError {
            kind: SonicErrorKind::NotFound,
        })
    }

    pub async fn post<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
        timeout: std::time::Duration,
    ) -> Result<(Vec<u8>, u16), SonicError> {
        let url = self.url(path, &[]).ok_or(SonicError {
            kind: SonicErrorKind::BadURL,
        })?;
        let mut request = self.http.post(url).timeout(timeout).json(body);
        if let Some(token) = self.configuration.token.as_deref().filter(|t| !t.is_empty()) {
            request = request.header("X-Sonic-Token", token);
        }
        let answer = request.send().await.map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        let status = answer.status().as_u16();
        let data = answer.bytes().await.map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        Ok((data.to_vec(), status))
    }

    /// Momentary loudness (BS.1770, 400 ms windows) through the whole track, in LUFS,
    /// floored at −40 — Plex's `/levels`. Nil when the track has not been analysed yet.
    pub async fn levels(&self, song_id: &str, points: i64) -> Result<Option<Levels>, SonicError> {
        self.get_if_present(
            &format!("v1/tracks/{song_id}/levels"),
            &[("points".into(), points.to_string())],
            std::time::Duration::from_secs(10),
        )
        .await
    }

    /// Nil when the track has not been analysed yet.
    pub async fn rhythm(&self, song_id: &str) -> Result<Option<Rhythm>, SonicError> {
        self.get_if_present(
            &format!("v1/tracks/{song_id}/rhythm"),
            &[],
            std::time::Duration::from_secs(10),
        )
        .await
    }

    /// Plexamp's Sonically Similar tracks, nearest first.
    pub async fn similar_tracks(
        &self,
        song_id: &str,
        limit: i64,
        excluding_artist: bool,
    ) -> Result<Vec<Neighbour>, SonicError> {
        self.items(
            &format!("v1/tracks/{song_id}/similar"),
            &[
                ("limit".into(), limit.to_string()),
                ("exclude_artist".into(), if excluding_artist { "1" } else { "0" }.into()),
            ],
        )
        .await
    }

    /// Plexamp's Outside Your Comfort Zone: related, but not close.
    pub async fn distant_tracks(&self, song_id: &str, limit: i64) -> Result<Vec<Neighbour>, SonicError> {
        self.items(
            &format!("v1/tracks/{song_id}/distant"),
            &[("limit".into(), limit.to_string())],
        )
        .await
    }

    /// Plexamp's Sonic Adventure: the tracks between two, in order, not including either.
    pub async fn path(&self, from: &str, to: &str, steps: i64) -> Result<Vec<Neighbour>, SonicError> {
        self.items(
            "v1/path",
            &[
                ("from".into(), from.into()),
                ("to".into(), to.into()),
                ("steps".into(), steps.to_string()),
            ],
        )
        .await
    }

    /// A radio around one or more seeds, leaving out what has played.
    pub async fn radio(
        &self,
        seeds: &[String],
        excluding: &[String],
        limit: i64,
    ) -> Result<Vec<Neighbour>, SonicError> {
        self.items(
            "v1/radio",
            &[
                ("seed".into(), seeds.join(",")),
                ("exclude".into(), excluding.join(",")),
                ("limit".into(), limit.to_string()),
            ],
        )
        .await
    }

    /// The tracks that sound most like one of the model's 50 tags ("chill", "sad",
    /// "party"…), at most two per artist.
    pub async fn tagged(&self, tag: &str, limit: i64) -> Result<Vec<Neighbour>, SonicError> {
        self.items(&format!("v1/tags/{tag}/tracks"), &[("limit".into(), limit.to_string())])
            .await
    }

    pub async fn status(&self) -> Result<Status, SonicError> {
        self.get("v1/status", &[], std::time::Duration::from_secs(10)).await
    }

    /// What the library's names in other languages mean in English, by the id of the song,
    /// album or artist: for the search on the device. Nil from a service without them.
    pub async fn search_meanings(&self) -> Result<Option<std::collections::HashMap<String, Vec<String>>>, SonicError> {
        self.get_if_present("v1/search/aliases", &[], std::time::Duration::from_secs(60))
            .await
    }

    /// New releases by the artists actually played, that the library does not have.
    pub async fn radar(&self) -> Result<Radar, SonicError> {
        self.get("v1/radar", &[], std::time::Duration::from_secs(10)).await
    }

    /// A release's cover image, through the service, which fetches it from the archive
    /// once. Nil when it has none; an error for anything else.
    pub async fn radar_cover(&self, path: &str) -> Result<Option<Vec<u8>>, SonicError> {
        let url = self.url(path, &[]).ok_or(SonicError {
            kind: SonicErrorKind::BadURL,
        })?;
        let answer = self
            .request(url)
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| SonicError {
                kind: SonicErrorKind::Transport(e.to_string()),
            })?;
        let status = answer.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        let data = answer.bytes().await.map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        if status == 200 && !data.is_empty() {
            return Ok(Some(data.to_vec()));
        }
        Err(SonicError::status(status))
    }

    /// Nil when the service has no Ticketmaster key: no shelf.
    pub async fn shows(&self) -> Result<Option<Vec<Show>>, SonicError> {
        #[derive(serde::Deserialize)]
        struct ShowList {
            items: Vec<Show>,
        }
        Ok(self
            .get_if_present::<ShowList>("v1/shows", &[], std::time::Duration::from_secs(10))
            .await?
            .map(|l| l.items))
    }

    /// An album held in both libraries, its copies weakest first (`duplicates.py`).
    /// Smooth Shuffle's order: `ids` put in a sonically smooth order starting from `start`.
    /// `None` from a service too old to know. (Swift: `SonicClient.smooth`.)
    pub async fn smooth(&self, ids: &[String], start: Option<&str>) -> Result<Option<Vec<String>>, SonicError> {
        #[derive(serde::Serialize)]
        struct Body<'a> {
            ids: &'a [String],
            start: Option<&'a str>,
        }
        #[derive(serde::Deserialize)]
        struct Answer {
            ids: Vec<String>,
        }
        let (data, status) = self
            .post("v1/smooth", &Body { ids, start }, std::time::Duration::from_secs(30))
            .await?;
        if !(200..300).contains(&status) {
            return Ok(None);
        }
        Ok(serde_json::from_slice::<Answer>(&data).ok().map(|a| a.ids))
    }

    pub async fn duplicate_albums(&self) -> Result<Vec<DuplicateAlbum>, SonicError> {
        #[derive(serde::Deserialize)]
        struct DuplicateList {
            items: Vec<DuplicateAlbum>,
        }
        Ok(self
            .get::<DuplicateList>("v1/library/duplicates", &[], std::time::Duration::from_secs(10))
            .await?
            .items)
    }

    /// Every reading, unsampled: the track's whole shape.
    pub async fn all_levels(&self, song_id: &str) -> Result<Option<Levels>, SonicError> {
        self.levels(song_id, 0).await
    }

    pub async fn similar_albums(&self, album_id: &str, limit: i64) -> Result<Vec<Neighbour>, SonicError> {
        self.items(
            &format!("v1/albums/{album_id}/similar"),
            &[("limit".into(), limit.to_string())],
        )
        .await
    }

    pub async fn similar_artists(&self, artist_id: &str, limit: i64) -> Result<Vec<Neighbour>, SonicError> {
        self.items(
            &format!("v1/artists/{artist_id}/similar"),
            &[("limit".into(), limit.to_string())],
        )
        .await
    }

    pub async fn lyric_search(&self, query: &str, limit: i64) -> Result<Vec<LyricHit>, SonicError> {
        #[derive(serde::Deserialize)]
        struct Hits {
            items: Vec<LyricHit>,
        }
        Ok(self
            .get_if_present::<Hits>(
                "v1/lyrics/search",
                &[("q".into(), query.into()), ("limit".into(), limit.to_string())],
                std::time::Duration::from_secs(10),
            )
            .await?
            .map(|h| h.items)
            .unwrap_or_default())
    }

    pub async fn history_links(&self) -> Result<std::collections::HashMap<String, String>, SonicError> {
        #[derive(serde::Deserialize)]
        struct Links {
            links: std::collections::HashMap<String, String>,
        }
        Ok(self
            .get_if_present::<Links>("v1/history/links", &[], std::time::Duration::from_secs(10))
            .await?
            .map(|l| l.links)
            .unwrap_or_default())
    }

    /// Hands a Send Logs report to the service, which keeps it as a file in its `data/logs`
    /// on the server. Returns the file's name. A service too old to take one answers 404.
    pub async fn send_logs(
        &self,
        text: &str,
        source: &str,
        timeout: std::time::Duration,
    ) -> Result<String, SonicError> {
        self.post_logs("v1/logs", text, source, timeout).await
    }

    /// One piece of the log sent by itself (`AutoLogs`): the service appends it to that
    /// device's file for the day, `data/logs/auto/<source>/<date>.log`.
    pub async fn send_auto_logs(&self, text: &str, source: &str) -> Result<(), SonicError> {
        self.post_logs("v1/logs/auto", text, source, std::time::Duration::from_secs(20))
            .await
            .map(|_| ())
    }

    async fn post_logs(
        &self,
        path: &str,
        text: &str,
        source: &str,
        timeout: std::time::Duration,
    ) -> Result<String, SonicError> {
        let url = self.url(path, &[]).ok_or(SonicError {
            kind: SonicErrorKind::BadURL,
        })?;
        let mut request = self
            .http
            .post(url)
            .timeout(timeout)
            .header("Content-Type", "text/plain; charset=utf-8")
            .header("X-Log-Source", source)
            .body(text.to_string());
        if let Some(token) = self.configuration.token.as_deref().filter(|t| !t.is_empty()) {
            request = request.header("X-Sonic-Token", token);
        }
        let answer = request.send().await.map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        let status = answer.status().as_u16();
        let data = answer.bytes().await.map_err(|e| SonicError {
            kind: SonicErrorKind::Transport(e.to_string()),
        })?;
        if !(200..300).contains(&status) {
            return Err(SonicError::status(status));
        }
        #[derive(serde::Deserialize)]
        struct Kept {
            name: String,
        }
        Ok(serde_json::from_slice::<Kept>(&data)
            .map(|k| k.name)
            .unwrap_or_default())
    }

    async fn items(&self, path: &str, query: &[(String, String)]) -> Result<Vec<Neighbour>, SonicError> {
        #[derive(serde::Deserialize)]
        struct Items {
            items: Vec<Neighbour>,
        }
        Ok(self
            .get::<Items>(path, query, std::time::Duration::from_secs(10))
            .await?
            .items)
    }
}

/// Tracks Navidrome has, and what the service has made of them.
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Tracks Navidrome has.
    pub tracks: i64,
    /// Tracks with a sonic vector and loudness levels.
    pub analysed: i64,
    /// Whether an analysis pass is running now.
    pub analysing: bool,
    pub model: String,
    pub version: i64,
    /// The machine's other addresses (its Tailscale one), for `ServerRoute`.
    #[serde(default, rename = "alsoAt")]
    pub also_at: Option<Vec<String>>,
}

/// Momentary loudness through the whole track, in LUFS, floored at −40 — Plex's
/// `/levels`. `hop` is the seconds between readings *before* subsampling; with `points`
/// asked for, the readings are that many bucket means.
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct Levels {
    pub id: String,
    pub hop: f64,
    pub levels: Vec<f32>,
}

/// Beats, tempo and key — not something Plex has; for beat-matched crossfades.
///
/// `beats` are seconds from the start of the file, from Essentia's multi-feature beat
/// tracker; `confidence` is its own, 0 to about 5.3, where above 3.5 is excellent,
/// 1.5–3.5 usable and under 1 not to be trusted. `bpm` is nil and `beats` empty when no
/// beat was found.
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rhythm {
    pub id: String,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub confidence: Option<f64>,
    pub beats: Vec<f64>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub scale: Option<String>,
    #[serde(default)]
    pub key_strength: Option<f64>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub loudness: Option<f64>,
}

#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct Neighbour {
    pub id: String,
    /// Cosine distance, 0 for identical; Plex's "maxDistance" is on this scale.
    pub distance: f64,
}

/// A new release by an artist played, that the library does not have yet.
/// (Swift: `SonicClient.RadarItem`.)
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct RadarItem {
    pub id: String,
    pub artist: String,
    pub title: String,
    /// "Album", "EP", "Single".
    #[serde(rename = "type")]
    pub kind: String,
    /// `yyyy-mm-dd`.
    pub date: String,
    pub upcoming: bool,
    #[serde(default)]
    pub cover: Option<String>,
    /// The cover through the service, which fetches it from the archive once: the
    /// archive's own address redirects to archive.org, which some networks refuse.
    #[serde(default, rename = "coverPath")]
    pub cover_path: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct Radar {
    pub items: Vec<RadarItem>,
    #[serde(default)]
    pub updated: Option<f64>,
    pub refreshing: bool,
}

/// A concert by an artist played lots, near home (`shows.py`).
/// (Swift: `SonicClient.Show`.)
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct Show {
    pub id: String,
    pub artist: String,
    pub name: String,
    /// "2026-12-05", the venue's own date.
    pub date: String,
    /// "20:00:00", when it is known.
    #[serde(default)]
    pub time: Option<String>,
    pub venue: String,
    pub city: String,
    pub url: String,
    #[serde(default)]
    pub image: Option<String>,
}

/// An album held in both libraries, its copies weakest first (`duplicates.py`).
/// (Swift: `SonicClient.DuplicateAlbum`.)
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct DuplicateAlbum {
    pub name: String,
    pub artist: String,
    /// Every copy the same format, depth, rate and track count.
    pub alike: bool,
    pub copies: Vec<DuplicateCopy>,
}

#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct DuplicateCopy {
    #[serde(rename = "albumId")]
    pub album_id: String,
    pub name: String,
    pub artist: String,
    pub library: String,
    pub tracks: i64,
    pub format: String,
    pub size: i64,
    pub plays: i64,
    #[serde(default)]
    pub year: Option<i64>,
    pub folder: String,
    pub lossless: bool,
}

impl DuplicateAlbum {
    /// The copies' album ids joined, as the pair's identity.
    pub fn id(&self) -> String {
        self.copies
            .iter()
            .map(|copy| copy.album_id.clone())
            .collect::<Vec<_>>()
            .join("+")
    }
}

/// A song with a line of lyrics matching a search, and that line.
#[derive(Debug, Clone, serde::Deserialize, PartialEq)]
pub struct LyricHit {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub line: String,
    /// 4 the phrase in one line, 3 across two, 2 every word in one, 1 in the song.
    pub score: i64,
    /// Milliseconds into the track the line starts, when the lyrics are synced.
    #[serde(default)]
    pub at: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> SonicClient {
        SonicClient::new(Configuration::beside("http://192.0.2.10:4533").unwrap())
    }

    #[test]
    fn the_service_is_found_beside_the_music_server() {
        let found = Configuration::beside("https://192.0.2.10:4533/navidrome/?x=1").unwrap();
        assert_eq!(found.base_url.as_str(), "https://192.0.2.10:8650/");
        assert_eq!(found.token, None);
        assert!(Configuration::beside("not an address").is_none());
    }

    #[test]
    fn paths_and_queries_are_the_services_contract() {
        let c = client();
        assert_eq!(
            c.url("v1/tracks/abc/levels", &[("points".into(), "128".into())])
                .unwrap()
                .as_str(),
            "http://192.0.2.10:8650/v1/tracks/abc/levels?points=128"
        );
        // Sorted, so the same request is always the same URL.
        assert_eq!(
            c.url(
                "v1/path",
                &[
                    ("to".into(), "b".into()),
                    ("from".into(), "a".into()),
                    ("steps".into(), "10".into())
                ]
            )
            .unwrap()
            .as_str(),
            "http://192.0.2.10:8650/v1/path?from=a&steps=10&to=b"
        );
    }

    #[test]
    fn responses_decode() {
        let levels: Levels = serde_json::from_str(r#"{"id":"s","hop":0.1,"levels":[-39.9,-12.5]}"#).unwrap();
        assert_eq!(levels.levels, [-39.9, -12.5]);
        let status: Status =
            serde_json::from_str(r#"{"tracks":10,"analysed":4,"analysing":true,"model":"musicnn","version":1}"#)
                .unwrap();
        assert_eq!(status.analysed, 4);

        // The service's real answer, extra keys and all.
        let rhythm: Rhythm = serde_json::from_str(
            r#"{"id":"s","bpm":88.77,"confidence":1.434,"beats":[0.65,1.3,1.95],"key":"A","scale":"major","keyStrength":0.81,"duration":193.5,"loudness":-16.65}"#,
        )
        .unwrap();
        assert_eq!(rhythm.beats.len(), 3);
        assert_eq!(rhythm.key.as_deref(), Some("A"));
        let none: Rhythm = serde_json::from_str(
            r#"{"id":"s","bpm":null,"confidence":null,"beats":[],"key":null,"scale":null,"keyStrength":null,"duration":10,"loudness":null}"#,
        )
        .unwrap();
        assert!(none.bpm.is_none());
    }

    #[test]
    fn radar_and_shows_decode() {
        let radar: Radar = serde_json::from_str(
            r#"{"items":[{"id":"r1","artist":"A","title":"T","type":"EP","date":"2026-12-10","upcoming":true,"coverPath":"v1/radar/covers/r1"}],"updated":1.0,"refreshing":false}"#,
        )
        .unwrap();
        assert_eq!(radar.items.len(), 1);
        assert!(radar.items[0].upcoming);
        assert_eq!(radar.items[0].cover_path.as_deref(), Some("v1/radar/covers/r1"));
        #[derive(serde::Deserialize)]
        struct ShowList {
            items: Vec<Show>,
        }
        let shows: ShowList = serde_json::from_str(
            r#"{"items":[{"id":"s1","artist":"A","name":"Concert","date":"2026-12-05","time":"20:00:00","venue":"V","city":"C","url":"https://tix","image":null}]}"#,
        )
        .unwrap();
        assert_eq!(shows.items.len(), 1);
        assert_eq!(shows.items[0].time.as_deref(), Some("20:00:00"));
        assert!(shows.items[0].image.is_none());
    }

    #[test]
    fn duplicates_decode() {
        #[derive(serde::Deserialize)]
        struct DuplicateList {
            items: Vec<DuplicateAlbum>,
        }
        let list: DuplicateList = serde_json::from_str(
            r#"{"items":[{"name":"Salt Year","artist":"Glass Harbor","alike":true,"copies":[
                {"albumId":"al1","name":"Salt Year","artist":"Glass Harbor","library":"music","tracks":10,"format":"FLAC","size":300000000,"plays":2,"year":2024,"folder":"Salt Year","lossless":true},
                {"albumId":"al2","name":"Salt Year","artist":"Glass Harbor","library":"my_music","tracks":10,"format":"MP3","size":90000000,"plays":0,"folder":"Salt Year","lossless":false}]}]}"#,
        )
        .unwrap();
        assert_eq!(list.items.len(), 1);
        let pair = &list.items[0];
        assert!(pair.alike);
        assert_eq!(pair.copies.len(), 2);
        assert_eq!(pair.copies[0].album_id, "al1");
        assert_eq!(pair.copies[1].year, None);
        assert_eq!(pair.id(), "al1+al2");
    }

    #[test]
    fn a_reply_with_nan_is_not_readable() {
        // Python's json writes NaN as a bare word unless told not to; the server now
        // never sends one, and this is why it must not.
        let reply = r#"{"id":"a","hop":0.1,"levels":[NaN,-9.0]}"#;
        assert!(serde_json::from_str::<Levels>(reply).is_err());
    }

    #[test]
    fn a_plus_in_a_query_stays_a_plus() {
        // A bare "+" in a query is a space to the service, as it is to Navidrome.
        let c = client();
        assert_eq!(
            c.url(
                "v1/lyrics/search",
                &[("q".into(), "salt + cedar".into()), ("limit".into(), "5".into())]
            )
            .unwrap()
            .as_str(),
            "http://192.0.2.10:8650/v1/lyrics/search?limit=5&q=salt%20%2B%20cedar"
        );
    }

    #[test]
    fn tags_with_spaces_still_make_a_path() {
        let c = client();
        assert_eq!(
            c.url("v1/tags/female vocalists/tracks", &[("limit".into(), "5".into())])
                .unwrap()
                .as_str(),
            "http://192.0.2.10:8650/v1/tags/female%20vocalists/tracks?limit=5"
        );
    }

    #[test]
    fn only_a_failure_of_the_whole_service_stops_the_asking() {
        assert!(
            SonicError {
                kind: SonicErrorKind::Transport("no route".into())
            }
            .is_service_wide()
        );
        assert!(SonicError::status(503).is_service_wide());
        assert!(SonicError::status(401).is_service_wide());
        assert!(
            SonicError {
                kind: SonicErrorKind::BadURL
            }
            .is_service_wide()
        );
        // About the one track: a refusal of it, or a 400.
        assert!(
            !SonicError {
                kind: SonicErrorKind::Refused("no".into())
            }
            .is_service_wide()
        );
        assert!(!SonicError::status(400).is_service_wide());
        assert!(
            !SonicError {
                kind: SonicErrorKind::NotFound
            }
            .is_service_wide()
        );
    }

    #[test]
    fn the_seekbar_shape_is_plexamps_transform() {
        let heights = SeekbarShape::heights(&[-60.0, -35.0, -20.0, -10.0, -10.0]);
        // Anything at or under the floor is flat zero; the loudest reaches the full height.
        assert_eq!(heights[0], 0.0);
        assert_eq!(heights[1], 0.0);
        assert!((heights[3] - SeekbarShape::MAXIMUM_HEIGHT).abs() < 0.001);
        assert!(heights[2] > 0.0 && heights[2] < heights[3]);
        assert_eq!(SeekbarShape::heights(&[-50.0, -50.0]), [0.0, 0.0]);
    }

    #[test]
    fn interpolation_keeps_the_ends_and_fills_between() {
        assert_eq!(SeekbarShape::interpolate(&[0.0, 10.0], 5), [0.0, 2.5, 5.0, 7.5, 10.0]);
        assert_eq!(SeekbarShape::interpolate(&[3.0], 3), [3.0, 3.0, 3.0]);
        assert!(SeekbarShape::interpolate(&[], 3).is_empty());
    }
}
