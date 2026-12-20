//! The sonic analysis service on the server machine: similar songs, radio, mood stations,
//! Sonic Adventure paths, lyric search, loudness levels. (Swift: `SonicService`.)
//!
//! Its answers are ids; songs come from the Subsonic server, kept here once fetched. Every
//! question returns `None` when the service has analysed nothing or does not answer, so the
//! caller falls back to the server's own similar songs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use music_core::models::{Album, Artist, Song};
use music_core::sonic::{Configuration, LyricHit, SonicClient, Status};
use music_core::subsonic::SubsonicClient;

use crate::app::App;

pub const CONFIGURATION_KEY: &str = "sonic.configuration";

/// The address Settings names, else the service beside the server signed in to.
pub fn configured(settings: &music_core::settings::Settings) -> Configuration {
    settings
        .json::<Configuration>(CONFIGURATION_KEY)
        .or_else(|| beside_sign_in(settings))
        .unwrap_or_else(Configuration::unconfigured)
}

fn beside_sign_in(settings: &music_core::settings::Settings) -> Option<Configuration> {
    settings
        .string(music_core::keychain::LAST_SERVER_KEY)
        .and_then(|server| Configuration::beside(&server))
}
pub const MAXIMUM_EXCLUDED: usize = 1500;

pub struct SonicService {
    /// The address Settings names, if any; without one, the service beside the server signed
    /// in to (`Configuration::beside`).
    chosen: RwLock<Option<Configuration>>,
    /// The server the phone signed in to: its Keychain hands the sign-in over and nothing
    /// here saves it, so `signIn.server` is not set there.
    signed_in: RwLock<Option<String>>,
    settings: music_core::settings::Settings,
    status: RwLock<Option<Status>>,
    last_error: RwLock<Option<String>>,
    last_check: Mutex<Option<Instant>>,
    songs: Mutex<HashMap<String, Song>>,
    /// The instrumental filter and the server's list behind it.
    pub voices: crate::voices::VoicesService,
    /// Copies of one recording, counted as one song.
    pub recordings: crate::same_recordings::SameRecordings,
    /// The queued songs' keys, for Up Next's warnings.
    pub queue_keys: crate::queue_keys::QueueKeys,
}

pub struct LyricMatch {
    pub song: Song,
    pub line: String,
}

/// A ranked list drawn from with a lean to the top: the first few nearly always, the
/// tail now and then, in roughly ranked order. (Swift: `RadioVariety`.)
pub mod variety {
    pub fn pool_size(count: usize) -> usize {
        (count.max(1) * 4).min(500)
    }

    pub fn draw<T: Clone>(ranked: &[T], count: usize, random: &mut impl FnMut() -> f64) -> Vec<T> {
        if count == 0 || ranked.is_empty() {
            return Vec::new();
        }
        let spread = count as f64 * 1.5;
        let mut keyed: Vec<(usize, f64)> = (0..ranked.len())
            .map(|rank| {
                let weight = (-(rank as f64) / spread).exp();
                let draw = random().max(f64::MIN_POSITIVE);
                (rank, draw.powf(1.0 / weight))
            })
            .collect();
        keyed.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        keyed.truncate(count);
        let jitter = count as f64 / 2.0;
        let mut placed: Vec<(usize, f64)> = keyed
            .into_iter()
            .map(|(rank, _)| (rank, rank as f64 + random() * jitter))
            .collect();
        placed.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        placed.into_iter().map(|(rank, _)| ranked[rank].clone()).collect()
    }
}

/// A copy of the Subsonic client, the lock let go at once.
fn api(app: &App) -> SubsonicClient {
    let client = app.client.read().unwrap();
    client.clone_for_tasks()
}

fn random_unit() -> f64 {
    use rand::Rng;
    rand::rng().random::<f64>()
}

impl SonicService {
    pub fn new(settings: &music_core::settings::Settings) -> SonicService {
        SonicService {
            chosen: RwLock::new(settings.json::<Configuration>(CONFIGURATION_KEY)),
            signed_in: RwLock::new(None),
            settings: settings.clone(),
            status: RwLock::new(None),
            last_error: RwLock::new(None),
            last_check: Mutex::new(None),
            songs: Mutex::new(HashMap::new()),
            voices: crate::voices::VoicesService::new(settings),
            recordings: Default::default(),
            queue_keys: Default::default(),
        }
    }

    pub fn configuration(&self) -> Configuration {
        self.chosen
            .read()
            .unwrap()
            .clone()
            .or_else(|| {
                self.signed_in
                    .read()
                    .unwrap()
                    .as_deref()
                    .and_then(Configuration::beside)
            })
            .or_else(|| beside_sign_in(&self.settings))
            .unwrap_or_else(Configuration::unconfigured)
    }

    /// The server signed in to, or `None` once signed out: the service is asked beside it
    /// unless Settings names another address.
    pub fn signed_in_to(&self, server: Option<&str>) {
        *self.signed_in.write().unwrap() = server.map(String::from);
        *self.last_check.lock().unwrap() = None;
    }

    pub fn set_configuration(&self, app: &App, configuration: Configuration) {
        app.settings.set_json(CONFIGURATION_KEY, &configuration);
        *self.chosen.write().unwrap() = Some(configuration);
        *self.last_check.lock().unwrap() = None;
    }

    pub fn client(&self, app: &App) -> SonicClient {
        SonicClient::with_route(self.configuration(), Some(app.route.clone()))
    }

    /// A track's analysis: the server's, kept for next time (with the download, if the track
    /// is downloaded); the copy kept when the server cannot be asked; `NotYet` before the
    /// server has analysed it.
    pub async fn analysis(
        &self,
        app: &App,
        song_id: &str,
    ) -> Result<music_core::analysis::Fetched, music_core::sonic::SonicError> {
        let client = self.client(app);
        let (shelf, other) = self.shelves(app, song_id);
        // Downloaded since it was kept in Caches, or no longer downloaded: moved first, so a
        // server out of reach still finds it.
        if !shelf.has(song_id)
            && let Some(analysis) = other.kept(song_id)
            && shelf.keep(song_id, &analysis).is_ok()
        {
            other.forget(song_id);
        }
        shelf.fetch(&client, song_id).await
    }

    /// Whether a copy of the track's analysis is kept where it belongs: with its download,
    /// or in Caches.
    pub fn has_analysis(&self, app: &App, song_id: &str) -> bool {
        self.shelves(app, song_id).0.has(song_id)
    }

    /// A copy of the track's analysis kept on this device, wherever it is.
    pub fn kept_analysis(&self, app: &App, song_id: &str) -> Option<music_core::analysis::Analysis> {
        let (shelf, other) = self.shelves(app, song_id);
        shelf.kept(song_id).or_else(|| other.kept(song_id))
    }

    /// The copies kept in Caches for songs not downloaded: a sixteenth of the stream cache's
    /// size (an analysis is about a megabyte, a song's audio tens), and each goes with its
    /// song's audio when the stream cache makes room (`forget_cached_analysis`).
    fn cached_analyses(&self, app: &App) -> music_core::analysis::AnalysisStore {
        let limit = (app.stream_cache.max_bytes() / 16).max(0) as u64;
        music_core::analysis::AnalysisStore::for_server(&app.paths.caches, &self.base_url()).limited_to(limit)
    }

    /// A song's audio left the stream cache: its analysis kept in Caches goes too.
    pub fn forget_cached_analysis(&self, app: &App, song_id: &str) {
        self.cached_analyses(app).forget(song_id);
    }

    /// The downloads' analyses.
    pub fn downloads_analyses(&self, app: &App) -> music_core::analysis::AnalysisStore {
        music_core::analysis::AnalysisStore::for_downloads(&app.paths.analyses, &self.base_url())
    }

    /// Where the track's analysis belongs, then the other place.
    fn shelves(
        &self,
        app: &App,
        song_id: &str,
    ) -> (music_core::analysis::AnalysisStore, music_core::analysis::AnalysisStore) {
        let downloads = self.downloads_analyses(app);
        let caches = self.cached_analyses(app);
        if app.downloads_center.is_downloaded_id(app, song_id) {
            (downloads, caches)
        } else {
            (caches, downloads)
        }
    }

    fn base_url(&self) -> String {
        self.configuration().base_url.as_str().to_string()
    }

    /// The analyses made on this device for tracks this server had not analysed.
    pub fn made_here(&self, app: &App) -> music_core::analysis::AnalysisStore {
        let client = self.client(app);
        music_core::analysis::AnalysisStore::made_here(&app.paths.caches, client.configuration.base_url.as_str())
    }

    pub fn status(&self) -> Option<Status> {
        self.status.read().unwrap().clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.read().unwrap().clone()
    }

    pub fn is_available(&self) -> bool {
        self.status.read().unwrap().as_ref().is_some_and(|s| s.analysed > 0)
    }

    /// Asks the service how far along it is, at most once a minute unless `force`. Its
    /// other addresses are learnt for the server route when it runs on the server's machine.
    pub async fn refresh_status(&self, app: &App, force: bool) {
        {
            let mut last = self.last_check.lock().unwrap();
            if !force && last.is_some_and(|at| at.elapsed().as_secs() < 60) {
                return;
            }
            *last = Some(Instant::now());
        }
        let client = self.client(app);
        let answer = client.status().await;
        // The address changed while it was out (the launch's check, then Settings'): the
        // answer is about a service no longer asked.
        if self.configuration().base_url != client.configuration.base_url {
            return;
        }
        match answer {
            Ok(status) => {
                let host = self.configuration().base_url.host_str().map(String::from);
                let server_host = app.server_host();
                if let (Some(host), Some(others)) = (host, status.also_at.clone())
                    && !others.is_empty()
                    && server_host.as_deref() == Some(host.as_str())
                {
                    app.route.learn(&host, &others);
                }
                *self.status.write().unwrap() = Some(status);
                *self.last_error.write().unwrap() = None;
                self.recordings.load(app).await;
            }
            Err(error) => {
                *self.status.write().unwrap() = None;
                *self.last_error.write().unwrap() = Some(error.to_string());
            }
        }
    }

    /// Songs for ids, in order; fetched from the server once and kept.
    async fn hydrate(&self, client: &SubsonicClient, ids: &[String]) -> Option<Vec<Song>> {
        let missing: Vec<String> = {
            let songs = self.songs.lock().unwrap();
            ids.iter().filter(|id| !songs.contains_key(*id)).cloned().collect()
        };
        let fetched = futures::future::join_all(missing.iter().map(|id| {
            let client = client.clone_for_tasks();
            let id = id.clone();
            async move { client.song(&id).await.ok() }
        }))
        .await;
        let mut songs = self.songs.lock().unwrap();
        for song in fetched.into_iter().flatten() {
            songs.insert(song.id.clone(), song);
        }
        let result: Vec<Song> = ids.iter().filter_map(|id| songs.get(id).cloned()).collect();
        (!result.is_empty()).then_some(result)
    }

    pub async fn similar_songs(
        &self,
        app: &App,
        song: &Song,
        limit: i64,
        excluding_artist: bool,
        max_distance: Option<f64>,
    ) -> Option<Vec<Song>> {
        if !self.is_available() {
            return None;
        }
        let mut hits = self
            .client(app)
            .similar_tracks(&song.id, limit, excluding_artist)
            .await
            .ok()
            .filter(|h| !h.is_empty())?;
        if let Some(max) = max_distance {
            hits.retain(|h| h.distance <= max);
        }
        let ids: Vec<String> = hits.into_iter().map(|h| h.id).collect();
        self.hydrate(&api(app), &ids).await
    }

    /// More like this (`/v1/tracks/{id}/alike`): the nearest by sound in order with the tempo
    /// and the key, each song with the server's words for why ("the same tempo").
    pub async fn more_like_this(&self, app: &App, song_id: &str, limit: i64) -> Option<Vec<(Song, Vec<String>)>> {
        #[derive(serde::Deserialize)]
        struct Item {
            id: String,
            why: Vec<String>,
        }
        #[derive(serde::Deserialize)]
        struct Answer {
            items: Vec<Item>,
        }
        if !self.is_available() {
            return None;
        }
        let answer: Answer = self
            .client(app)
            .get(
                &format!("v1/tracks/{song_id}/alike"),
                &[("limit".into(), limit.to_string())],
                std::time::Duration::from_secs(15),
            )
            .await
            .ok()?;
        let ids: Vec<String> = answer.items.iter().map(|i| i.id.clone()).collect();
        let songs = self.hydrate(&api(app), &ids).await?;
        let why: HashMap<String, Vec<String>> = answer.items.into_iter().map(|i| (i.id, i.why)).collect();
        Some(
            songs
                .into_iter()
                .map(|song| {
                    let reasons = why.get(&song.id).cloned().unwrap_or_default();
                    (song, reasons)
                })
                .collect(),
        )
    }

    pub async fn distant_songs(&self, app: &App, song: &Song, limit: i64) -> Option<Vec<Song>> {
        if !self.is_available() {
            return None;
        }
        let hits = self
            .client(app)
            .distant_tracks(&song.id, limit)
            .await
            .ok()
            .filter(|h| !h.is_empty())?;
        let ids: Vec<String> = hits.into_iter().map(|h| h.id).collect();
        self.hydrate(&api(app), &ids).await
    }

    /// A radio around `seeds`. `varied`: drawn from a pool four times the size, leaning to
    /// the nearest, so the same seeds do not give the same list every time.
    pub async fn radio(
        &self,
        app: &App,
        seeds: &[String],
        excluding: &[String],
        limit: usize,
        varied: bool,
    ) -> Option<Vec<Song>> {
        if !self.is_available() || seeds.is_empty() {
            return None;
        }
        let asked = if varied { variety::pool_size(limit) } else { limit };
        let excluded: Vec<String> = excluding.iter().rev().take(MAXIMUM_EXCLUDED).rev().cloned().collect();
        let hits = self
            .client(app)
            .radio(seeds, &excluded, asked as i64)
            .await
            .ok()
            .filter(|h| !h.is_empty())?;
        let mut ids: Vec<String> = hits.into_iter().map(|h| h.id).collect();
        if varied {
            ids = variety::draw(&ids, limit, &mut random_unit);
        }
        self.hydrate(&api(app), &ids).await
    }

    pub async fn path(&self, app: &App, start: &Song, end: &Song, steps: i64) -> Option<Vec<Song>> {
        if !self.is_available() {
            return None;
        }
        let hits = self
            .client(app)
            .path(&start.id, &end.id, steps)
            .await
            .ok()
            .filter(|h| !h.is_empty())?;
        let ids: Vec<String> = hits.into_iter().map(|h| h.id).collect();
        self.hydrate(&api(app), &ids).await
    }

    pub async fn tagged(&self, app: &App, tag: &str, limit: i64) -> Option<Vec<Song>> {
        if !self.is_available() {
            return None;
        }
        let hits = self
            .client(app)
            .tagged(tag, limit)
            .await
            .ok()
            .filter(|h| !h.is_empty())?;
        let ids: Vec<String> = hits.into_iter().map(|h| h.id).collect();
        self.hydrate(&api(app), &ids).await
    }

    pub async fn lyric_hits(&self, app: &App, query: &str, limit: i64) -> Option<Vec<LyricHit>> {
        if !self.is_available() {
            return None;
        }
        self.client(app).lyric_search(query, limit).await.ok()
    }

    pub async fn lyric_matches(&self, app: &App, query: &str, limit: i64) -> Option<Vec<LyricMatch>> {
        let hits = self.lyric_hits(app, query, limit).await?;
        if hits.is_empty() {
            return Some(Vec::new());
        }
        let ids: Vec<String> = hits.iter().map(|h| h.id.clone()).collect();
        let songs = self.hydrate(&api(app), &ids).await.unwrap_or_default();
        let by_id: HashMap<&str, &Song> = songs.iter().map(|s| (s.id.as_str(), s)).collect();
        Some(
            hits.into_iter()
                .filter_map(|h| {
                    by_id.get(h.id.as_str()).map(|s| LyricMatch {
                        song: (*s).clone(),
                        line: h.line,
                    })
                })
                .collect(),
        )
    }

    /// Albums that sound like one, with the song when an album is a single.
    pub async fn similar_albums_with_singles(
        &self,
        app: &App,
        album_id: &str,
        limit: i64,
    ) -> Option<Vec<(Album, Option<Song>)>> {
        if !self.is_available() {
            return None;
        }
        let hits = self
            .client(app)
            .similar_albums(album_id, limit)
            .await
            .ok()
            .filter(|h| !h.is_empty())?;
        let client = api(app);
        let found = futures::future::join_all(hits.iter().map(|h| {
            let client = client.clone_for_tasks();
            let id = h.id.clone();
            async move {
                let detail = client.album_detail(&id).await.ok()?;
                let songs = detail.song.clone().unwrap_or_default();
                let single = (songs.len() == 1).then(|| songs[0].clone());
                Some((detail.summary(), single))
            }
        }))
        .await;
        let found: Vec<(Album, Option<Song>)> = found.into_iter().flatten().collect();
        (!found.is_empty()).then_some(found)
    }

    pub async fn similar_artists(&self, app: &App, artist_id: &str, limit: i64) -> Option<Vec<Artist>> {
        if !self.is_available() {
            return None;
        }
        let hits = self
            .client(app)
            .similar_artists(artist_id, limit)
            .await
            .ok()
            .filter(|h| !h.is_empty())?;
        let client = api(app);
        let found = futures::future::join_all(hits.iter().map(|h| {
            let client = client.clone_for_tasks();
            let id = h.id.clone();
            async move {
                let detail = client.artist_detail(&id).await.ok()?;
                Some(Artist {
                    id: detail.id.clone(),
                    name: detail.name.clone(),
                    cover_art: detail.cover_art.clone(),
                    album_count: detail.album_count,
                    artist_image_url: None,
                    starred: None,
                })
            }
        }))
        .await;
        let found: Vec<Artist> = found.into_iter().flatten().collect();
        (!found.is_empty()).then_some(found)
    }

    /// Your top artists, most played first, as `(name, plays)`: each one's standing. Empty from
    /// a service too old to know, or when ListenBrainz could not be reached. `range`:
    /// ListenBrainz's span, all time when nil; Wrapped asks for its year's
    /// (`recap::listen_brainz_range`). (Swift: `SonicClient.standing`.)
    pub async fn standing(&self, app: &App, artists: &[(String, usize)], range: Option<&str>) -> Vec<Standing> {
        #[derive(serde::Serialize)]
        struct Artist {
            name: String,
            plays: usize,
        }
        #[derive(serde::Serialize)]
        struct Body<'a> {
            artists: Vec<Artist>,
            range: Option<&'a str>,
        }
        #[derive(serde::Deserialize)]
        struct Answer {
            items: Vec<Standing>,
        }
        let body = Body {
            artists: artists
                .iter()
                .map(|(name, plays)| Artist {
                    name: name.clone(),
                    plays: *plays,
                })
                .collect(),
            range,
        };
        let client = self.client(app);
        let Ok((data, status)) = client
            .post("v1/standing", &body, std::time::Duration::from_secs(60))
            .await
        else {
            return Vec::new();
        };
        if !(200..300).contains(&status) {
            return Vec::new();
        }
        serde_json::from_slice::<Answer>(&data)
            .map(|a| a.items)
            .unwrap_or_default()
    }

    /// New releases by the artists actually played, that the library does not have. Nil
    /// when the service is too old to know or cannot be reached. (Swift:
    /// `SonicClient.radar`.)
    pub async fn radar(&self, app: &App) -> Option<music_core::sonic::Radar> {
        self.client(app).radar().await.ok()
    }

    /// Nil when the service has no Ticketmaster key: no shelf. (Swift:
    /// `SonicClient.shows`.)
    pub async fn shows(
        &self,
        app: &App,
    ) -> Result<Option<Vec<music_core::sonic::Show>>, music_core::sonic::SonicError> {
        self.client(app).shows().await
    }

    /// A radar release's cover, through the service. Nil when it has none.
    pub async fn radar_cover(&self, app: &App, path: &str) -> Result<Option<Vec<u8>>, music_core::sonic::SonicError> {
        self.client(app).radar_cover(path).await
    }

    /// A year's Audio Twin and Wrapped Party (the service's `twin`), from that year's top
    /// artists, most played first. Nil from a service too old to know. The first ask for a
    /// year takes half a minute, while ListenBrainz is read. (Swift: `SonicClient.company`.)
    pub async fn company(&self, app: &App, year: i32, artists: &[(String, usize)]) -> Option<crate::recap::Company> {
        #[derive(serde::Serialize)]
        struct Artist {
            name: String,
            plays: usize,
        }
        #[derive(serde::Serialize)]
        struct Body {
            year: i32,
            artists: Vec<Artist>,
        }
        let body = Body {
            year,
            artists: artists
                .iter()
                .map(|(name, plays)| Artist {
                    name: name.clone(),
                    plays: *plays,
                })
                .collect(),
        };
        let client = self.client(app);
        let Ok((data, status)) = client.post("v1/twin", &body, std::time::Duration::from_secs(120)).await else {
            return None;
        };
        if !(200..300).contains(&status) {
            return None;
        }
        serde_json::from_slice(&data).ok()
    }
}

/// Where you stand among one artist's ListenBrainz listeners (the service's `standing`).
/// (Swift: `SonicClient.Standing`.)
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Standing {
    pub name: String,
    pub plays: usize,
    /// Everyone on ListenBrainz who has played them.
    pub listeners: Option<usize>,
    pub average_plays: Option<f64>,
    /// Your plays over the average listener's.
    pub times: Option<f64>,
    /// The share of their listeners with more plays than you, in percent.
    #[serde(rename = "topPercent")]
    pub top_percent: Option<f64>,
    /// True when you outplay one of their listed top listeners, so the rank is known; false
    /// when it is estimated from the spread of everyone's plays.
    pub exact: Option<bool>,
    pub rank: Option<i32>,
}

impl SonicService {
    /// Albums held in both libraries, each with its copies weakest first.
    /// (Swift: `SonicClient.duplicateAlbums`.)
    pub async fn duplicate_albums(
        &self,
        app: &App,
    ) -> Result<Vec<music_core::sonic::DuplicateAlbum>, music_core::sonic::SonicError> {
        self.client(app).duplicate_albums().await
    }

    /// Whether requests can be made: the service relays to music-grab, which answers.
    /// (Swift: `SonicClient.grabAvailable`.)
    pub async fn grab_available(&self, app: &App) -> bool {
        #[derive(serde::Deserialize)]
        struct Health {
            ok: bool,
        }
        self.client(app)
            .get_if_present::<Health>("v1/grab/health", &[], std::time::Duration::from_secs(6))
            .await
            .ok()
            .flatten()
            .is_some_and(|h| h.ok)
    }
}

pub type Shared = Arc<SonicService>;

#[cfg(test)]
mod tests {
    use super::{SonicService, variety};

    #[test]
    fn the_service_is_asked_beside_the_server_the_phone_signed_in_to() {
        let service = SonicService::new(&music_core::settings::Settings::memory());
        assert_eq!(service.configuration().base_url.as_str(), "http://localhost:8650/");
        service.signed_in_to(Some("https://music.example.test:4533/navidrome"));
        assert_eq!(
            service.configuration().base_url.as_str(),
            "https://music.example.test:8650/"
        );
        service.signed_in_to(None);
        assert_eq!(service.configuration().base_url.as_str(), "http://localhost:8650/");
    }

    #[test]
    fn a_varied_draw_keeps_count_and_leans_to_the_top() {
        let ranked: Vec<usize> = (0..100).collect();
        let mut seed = 1u64;
        let mut random = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut top = 0;
        for _ in 0..50 {
            let drawn = variety::draw(&ranked, 25, &mut random);
            assert_eq!(drawn.len(), 25);
            top += drawn.iter().filter(|r| **r < 25).count();
        }
        // Uniform picks would take about 6 of 25 from the nearest quarter; the lean doubles it.
        assert!(top > 50 * 9, "leans to the nearest quarter: {top}");
        assert_eq!(variety::pool_size(25), 100);
    }
}
