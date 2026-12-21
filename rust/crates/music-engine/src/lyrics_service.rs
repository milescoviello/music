use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use futures::future::{BoxFuture, FutureExt, Shared};
use serde::{Deserialize, Serialize};

use music_core::lyrics::{self, LyricsTiming, WordCue, WordLine, romanizer::Token};
use music_core::models::{LyricLine, Song, StructuredLyrics};
use music_core::sonic::{SonicClient, SonicError, SonicErrorKind};

use crate::app::App;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Download,
    Cache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    NoLyrics,
    NoTranslation,
    Words,
}

impl Mark {
    fn file(self) -> &'static str {
        match self {
            Mark::NoLyrics => "no-lyrics",
            Mark::NoTranslation => "no-translation",
            Mark::Words => "words.json",
        }
    }
}

pub const LYRICS_RETRY: Duration = Duration::from_secs(7 * 86_400);
pub const TRANSLATION_RETRY: Duration = Duration::from_secs(3 * 86_400);
pub const WORDS_RETRY: Duration = Duration::from_secs(30 * 86_400);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Wants {
    pub lyrics: bool,
    pub words: bool,
    pub translation: bool,
    pub readings: bool,
}

impl Wants {
    pub fn is_empty(&self) -> bool {
        !self.lyrics && !self.words && !self.translation && !self.readings
    }
}
const CACHE_LIMIT: usize = 6_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct TranslationEntry {
    source: Vec<String>,
    translations: Vec<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notes: Option<Vec<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeptTranslation {
    pub translations: Vec<Option<String>>,
    pub notes: Vec<Option<String>>,
    pub engine: Option<String>,
}

impl KeptTranslation {
    pub fn is_final(&self) -> bool {
        lyrics::is_whole_song(self.engine.as_deref())
    }
}

#[derive(Serialize, Deserialize)]
struct Readings {
    source: Vec<String>,
    tokens: Vec<Vec<Token>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Translated {
    pub lines: Vec<String>,
    pub notes: Vec<Option<String>>,
    pub draft: bool,
    pub engine: Option<String>,
}

impl Translated {
    pub fn is_whole_song(&self) -> bool {
        lyrics::is_whole_song(self.engine.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Translation {
    Done(Translated),
    Translating,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum FoundLyrics {
    Found(StructuredLyrics),
    NotFound,
    Instrumental,
}

#[derive(Debug, Clone, Default)]
pub struct Fetched {
    pub sets: Vec<StructuredLyrics>,
    pub kept_id: String,
    pub kept: Vec<StructuredLyrics>,
    pub unanswered: bool,
}

#[derive(Default)]
struct WordCache {
    kept: HashMap<String, Vec<WordLine>>,
    order: Vec<String>,
    failed_at: HashMap<String, Instant>,
}

#[derive(Default)]
pub struct LyricsService {
    words: Mutex<WordCache>,
    translations: Mutex<HashMap<String, TranslationEntry>>,
    saves_since_trim: AtomicUsize,
    asking: Mutex<HashMap<String, Asking>>,
}

type Asking = Shared<BoxFuture<'static, Result<Vec<StructuredLyrics>, bool>>>;

fn read_json<T: serde::de::DeserializeOwned>(path: &PathBuf) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Written whole and renamed over, as `.atomic` did.
fn write_atomic(path: &PathBuf, data: &[u8]) {
    let temporary = path.with_extension(format!(
        "{}.part",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    if std::fs::write(&temporary, data).is_ok() {
        let _ = std::fs::rename(&temporary, path);
    }
}

fn sonic(app: &App) -> SonicClient {
    app.sonic.client(app)
}

#[derive(Serialize)]
struct SignIn {
    u: String,
    t: String,
    s: String,
}

#[derive(Deserialize)]
struct Refusal {
    error: Option<String>,
}

impl LyricsService {
    fn directory(app: &App, place: Place) -> PathBuf {
        match place {
            Place::Download => app.paths.lyrics.clone(),
            Place::Cache => app.paths.cached_lyrics.clone(),
        }
    }

    fn file(app: &App, song_id: &str, place: Place) -> PathBuf {
        Self::directory(app, place).join(format!("{song_id}.json"))
    }

    fn kept_file(app: &App, kind: &str, song_id: &str, place: Place) -> PathBuf {
        Self::directory(app, place).join(format!("{song_id}.{kind}"))
    }

    pub fn place_of(app: &App, song_id: &str) -> Option<Place> {
        [Place::Download, Place::Cache]
            .into_iter()
            .find(|p| Self::file(app, song_id, *p).exists())
    }

    pub fn place_for(app: &App, song_id: &str) -> Place {
        if app.downloads_center.is_downloaded_id(app, song_id) {
            Place::Download
        } else {
            Place::Cache
        }
    }

    pub fn load(app: &App, song_id: &str) -> Option<Vec<StructuredLyrics>> {
        [Place::Download, Place::Cache]
            .into_iter()
            .find_map(|p| read_json(&Self::file(app, song_id, p)))
    }

    pub fn save(&self, app: &App, sets: &[StructuredLyrics], song_id: &str, place: Place) {
        if sets.is_empty() {
            return;
        }
        let Ok(data) = serde_json::to_vec(sets) else {
            return;
        };
        let changed = Self::load(app, song_id).as_deref() != Some(sets);
        write_atomic(&Self::file(app, song_id, place), &data);
        Self::clear_mark(app, Mark::NoLyrics, song_id, place);
        // New lines may have a translation the old ones had none of.
        if changed {
            Self::clear_mark(app, Mark::NoTranslation, song_id, place);
        }
        if place == Place::Cache {
            self.trim_cache(app);
        }
    }

    pub fn replace(&self, app: &App, old: &StructuredLyrics, new: &StructuredLyrics, song_id: &str) {
        let (Some(place), Some(mut sets)) = (Self::place_of(app, song_id), Self::load(app, song_id)) else {
            return;
        };
        let index = sets.iter().position(|s| s == old).or_else(|| {
            sets.iter().position(|s| {
                s.synced == old.synced
                    && s.lines()
                        .iter()
                        .map(|l| &l.value)
                        .eq(old.lines().iter().map(|l| &l.value))
            })
        });
        let Some(index) = index else { return };
        sets[index] = new.clone();
        self.save(app, &sets, song_id, place);
    }

    fn trim_cache(&self, app: &App) {
        if self.saves_since_trim.fetch_add(1, Ordering::SeqCst) + 1 < 100 {
            return;
        }
        self.saves_since_trim.store(0, Ordering::SeqCst);
        let Ok(entries) = std::fs::read_dir(&app.paths.cached_lyrics) else {
            return;
        };
        let mut files: Vec<(PathBuf, SystemTime)> = entries
            .flatten()
            .map(|e| {
                (
                    e.path(),
                    e.metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH),
                )
            })
            .collect();
        if files.len() <= CACHE_LIMIT {
            return;
        }
        files.sort_by_key(|f| f.1);
        let excess = files.len() - CACHE_LIMIT;
        for (file, _) in files.into_iter().take(excess) {
            let _ = std::fs::remove_file(file);
        }
    }

    pub fn mark(app: &App, mark: Mark, song_id: &str, place: Place) {
        write_atomic(&Self::kept_file(app, mark.file(), song_id, place), b"");
    }

    pub fn clear_mark(app: &App, mark: Mark, song_id: &str, place: Place) {
        let _ = std::fs::remove_file(Self::kept_file(app, mark.file(), song_id, place));
    }

    pub fn is_marked(app: &App, mark: Mark, song_id: &str, retry: Duration, place: Place) -> bool {
        Self::is_marked_at(app, mark, song_id, retry, place, SystemTime::now())
    }

    pub fn is_marked_at(app: &App, mark: Mark, song_id: &str, retry: Duration, place: Place, now: SystemTime) -> bool {
        let file = Self::kept_file(app, mark.file(), song_id, place);
        let Ok(modified) = std::fs::metadata(file).and_then(|m| m.modified()) else {
            return false;
        };
        now.duration_since(modified).map(|d| d < retry).unwrap_or(true)
    }

    pub async fn wants(&self, app: &App, song_id: &str, reads_on_server: bool, now: SystemTime, place: Place) -> Wants {
        let sets = match Self::load(app, song_id) {
            Some(sets) if !sets.is_empty() => sets,
            _ => {
                return if Self::is_marked_at(app, Mark::NoLyrics, song_id, LYRICS_RETRY, place, now) {
                    Wants::default()
                } else {
                    Wants {
                        lyrics: true,
                        ..Default::default()
                    }
                };
            }
        };
        let Some(shown) = lyrics::shown(&sets, lyrics::preferred_language().as_deref()) else {
            return Wants::default();
        };
        if shown.lines().is_empty() {
            return Wants::default();
        }
        let mut wants = Wants::default();
        let text: Vec<String> = shown.lines().iter().map(|l| l.value.clone()).collect();

        if shown.synced {
            // An empty list is the service having none: asked again after a while.
            let file = Self::kept_file(app, "words.json", song_id, place);
            let size = std::fs::metadata(file).map(|m| m.len()).ok();
            let marked = Self::is_marked_at(app, Mark::Words, song_id, WORDS_RETRY, place, now);
            if size.is_none() || (size.unwrap_or(0) <= 2 && !marked) {
                wants.words = true;
            }
        }

        let language = lyrics::language::detect(&text, shown.lang.as_deref());
        let has_translation = if place == Place::Download {
            Self::kept_with_download(app, song_id, &text).is_some()
        } else {
            self.kept_translation(app, song_id, &text).is_some()
        };
        if !lyrics::language::is_english(language.as_deref())
            && !lyrics::language::lines_to_translate(&text).is_empty()
            && !has_translation
            && !Self::is_marked_at(app, Mark::NoTranslation, song_id, TRANSLATION_RETRY, place, now)
        {
            wants.translation = true;
        }

        // Not for one already in Latin letters: nothing in it to read.
        if reads_on_server
            && lyrics::language::reads_on_server(language.as_deref())
            && text.iter().any(|line| lyrics::romanizer::needs_romanization(line))
            && Self::kept_readings(app, song_id, &text).is_none()
        {
            wants.readings = true;
        }
        wants
    }

    pub async fn fetch(&self, app: &App, song: &Song) -> Fetched {
        let mut sets = Self::load(app, &song.id).unwrap_or_default();
        let mut kept_id = song.id.clone();
        let copy = app.downloads_center.lyrics_id(app, song);
        if sets.is_empty()
            && copy != song.id
            && let Some(found) = Self::load(app, &copy).filter(|c| !c.is_empty())
        {
            sets = found;
            kept_id = copy;
        }
        let kept = sets.clone();
        let mut unanswered = false;
        if sets.is_empty() {
            let (answer, keeps) = self.ask_server(app, &song.id).await;
            match answer {
                Ok(found) => sets = found,
                Err(not_answered) => unanswered = not_answered,
            }
            if keeps && !sets.is_empty() {
                self.save(app, &sets, &song.id, Self::place_for(app, &song.id));
            }
        }
        Fetched {
            sets,
            kept_id,
            kept,
            unanswered,
        }
    }

    async fn ask_server(&self, app: &App, song_id: &str) -> (Result<Vec<StructuredLyrics>, bool>, bool) {
        let request = {
            let mut asking = self.asking.lock().unwrap();
            asking
                .entry(song_id.to_string())
                .or_insert_with(|| {
                    let client = app.tasks_client();
                    let id = song_id.to_string();
                    async move { client.lyrics(&id).await.map_err(|error| error.is_unanswered()) }
                        .boxed()
                        .shared()
                })
                .clone()
        };
        let answer = request.clone().await;
        let mut asking = self.asking.lock().unwrap();
        let first_back = asking.get(song_id).is_some_and(|out| out.ptr_eq(&request));
        if first_back {
            asking.remove(song_id);
        }
        (answer, first_back)
    }

    pub async fn refresh_kept(
        &self,
        app: &App,
        kept: &[StructuredLyrics],
        kept_id: &str,
    ) -> Option<Vec<StructuredLyrics>> {
        if app.is_server_silent() {
            return None;
        }
        let client = app.tasks_client();
        let server = client.lyrics(kept_id).await.ok();
        let fresh = lyrics::update(kept, server.as_deref())?;
        self.save(
            app,
            &fresh,
            kept_id,
            Self::place_of(app, kept_id).unwrap_or(Place::Cache),
        );
        Some(fresh)
    }

    fn sign_in(app: &App) -> Result<SignIn, String> {
        let Some((username, password)) = app.sign_in_secret() else {
            return Err("Sign in to the server first.".into());
        };
        let salt = music_core::subsonic::SubsonicAuth::make_salt();
        Ok(SignIn {
            t: music_core::subsonic::SubsonicAuth::token(&password, &salt),
            u: username,
            s: salt,
        })
    }

    fn refusal(data: &[u8], status: u16, what: &str) -> String {
        let reason = serde_json::from_slice::<Refusal>(data).ok().and_then(|r| r.error);
        if status == 404 && reason.as_deref() == Some("no such endpoint") {
            return format!("The sonic service is too old to {what}. Update it on the server.");
        }
        reason.unwrap_or_else(|| format!("The sonic service answered {status}."))
    }

    pub async fn find(&self, app: &App, song_id: &str) -> Result<FoundLyrics, String> {
        #[derive(Serialize)]
        struct Body<'a> {
            id: &'a str,
            auth: SignIn,
        }
        #[derive(Deserialize)]
        struct Answer {
            found: bool,
            instrumental: Option<bool>,
            synced: Option<bool>,
            lines: Option<Vec<LyricLine>>,
        }
        if app.is_test_copy() {
            return Err("A test copy doesn't write to the server.".into());
        }
        let body = Body {
            id: song_id,
            auth: Self::sign_in(app)?,
        };
        let (data, status) = sonic(app)
            .post("v1/lyrics/find", &body, Duration::from_secs(60))
            .await
            .map_err(|e| e.to_string())?;
        if status != 200 {
            return Err(Self::refusal(&data, status, "find lyrics"));
        }
        let answer: Answer = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        let found = match answer.lines.filter(|l| answer.found && !l.is_empty()) {
            Some(lines) => FoundLyrics::Found(StructuredLyrics {
                display_artist: None,
                display_title: None,
                lang: None,
                offset: None,
                synced: answer.synced == Some(true),
                line: Some(lines),
            }),
            None if answer.instrumental == Some(true) => FoundLyrics::Instrumental,
            None => FoundLyrics::NotFound,
        };
        match &found {
            FoundLyrics::Found(lyrics) => {
                if app.downloads_center.is_downloaded_id(app, song_id) {
                    self.save(app, std::slice::from_ref(lyrics), song_id, Place::Download);
                }
                app.log(
                    "lyrics",
                    &format!("found {} lines for {song_id} on LRCLIB", lyrics.lines().len()),
                );
            }
            FoundLyrics::NotFound => app.log("lyrics", &format!("none on LRCLIB for {song_id}")),
            FoundLyrics::Instrumental => app.log("lyrics", &format!("LRCLIB has {song_id} as instrumental")),
        }
        Ok(found)
    }

    pub async fn save_timed(
        &self,
        app: &App,
        timing: &LyricsTiming,
        lyrics: &StructuredLyrics,
        song_id: &str,
    ) -> Result<StructuredLyrics, String> {
        #[derive(Serialize)]
        struct Line<'a> {
            start: Option<i64>,
            value: &'a str,
        }
        #[derive(Serialize)]
        struct Body<'a> {
            id: &'a str,
            original: &'a [String],
            synced: bool,
            lines: Vec<Line<'a>>,
            auth: SignIn,
        }
        if !timing.can_save() {
            return Err("Every line needs a time before the lyrics can be saved.".into());
        }
        if app.is_test_copy() {
            return Err("A test copy doesn't write to the server.".into());
        }
        let complete = timing.is_complete();
        let lines = timing
            .lines()
            .iter()
            .map(|l| Line {
                start: if complete { l.start } else { None },
                value: &l.value,
            })
            .collect();
        let body = Body {
            id: song_id,
            original: &timing.original,
            synced: timing.was_synced,
            lines,
            auth: Self::sign_in(app)?,
        };
        // Long: the service copies the file, checks its audio and puts it back.
        let (data, status) = sonic(app)
            .post("v1/lyrics/save", &body, Duration::from_secs(120))
            .await
            .map_err(|e| e.to_string())?;
        if status != 200 {
            return Err(Self::refusal(&data, status, "save lyrics"));
        }
        let saved = timing.saved(lyrics);
        self.replace(app, lyrics, &saved, song_id);
        app.log(
            "lyrics",
            &format!("saved {} timed lines into {song_id}", timing.lines().len()),
        );
        Ok(saved)
    }
}

mod translation;
mod words;

#[cfg(test)]
mod tests;
