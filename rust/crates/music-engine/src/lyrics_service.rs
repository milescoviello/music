//! Lyrics kept on this computer and asked of the server and the sonic service: the kept
//! sets (with a download, or in Caches for a song the stream cache holds), word timing,
//! the service's readings, English translations, lyrics found on LRCLIB and lyrics fixed by
//! hand. Every file is the shape Swift's Codable wrote, so either app reads the other's.
//! (Swift: `LyricsStore`, `LyricTranslationStore`, `WordTimingCache`, the lyrics parts of
//! `SonicClient` and `AppState`.)

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use music_core::lyrics::{self, LyricsTiming, WordCue, WordLine, romanizer::Token};
use music_core::models::{LyricLine, Song, StructuredLyrics};
use music_core::sonic::{SonicClient, SonicError, SonicErrorKind};

use crate::app::App;

/// Where a song's lyrics are kept: with its download, or in Caches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Download,
    Cache,
}

/// What the server had none of, asked again later.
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

/// What a downloaded song's kept lyrics still lack (`DownloadLyrics.Wants`).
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

/// A kept translation and what came with it.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptTranslation {
    pub translations: Vec<Option<String>>,
    pub notes: Vec<Option<String>>,
    pub engine: Option<String>,
}

impl KeptTranslation {
    /// Made from the whole song on the server: nothing better to ask for.
    pub fn is_final(&self) -> bool {
        lyrics::is_whole_song(self.engine.as_deref())
    }
}

#[derive(Serialize, Deserialize)]
struct Readings {
    source: Vec<String>,
    tokens: Vec<Vec<Token>>,
}

/// English for each line asked for, and a note under the lines that need one.
#[derive(Debug, Clone, PartialEq)]
pub struct Translated {
    pub lines: Vec<String>,
    pub notes: Vec<Option<String>>,
    /// The quick model's: shown, not kept.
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
    /// Started, or still going: ask again in a few seconds.
    Translating,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum FoundLyrics {
    Found(StructuredLyrics),
    NotFound,
    Instrumental,
}

/// What the lyrics screen loads for a song.
#[derive(Debug, Clone, Default)]
pub struct Fetched {
    /// Every set, kept or from the server.
    pub sets: Vec<StructuredLyrics>,
    /// The song whose kept lyrics these are: this one, or its downloaded copy's.
    pub kept_id: String,
    /// Kept here, to be checked against the server once on screen.
    pub kept: Vec<StructuredLyrics>,
    /// The server could not be asked.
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
}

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

    /// Where a downloaded song's are kept, or a cached one's; the download's first.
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
        let Ok(data) = serde_json::to_vec(sets) else { return };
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

    /// A kept song's lyrics after `old` was fixed into `new`.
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

    // MARK: Marks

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

    /// What a song's kept lyrics still lack, from its files alone (`DownloadLyrics.wants`):
    /// the check a sweep asks of every download.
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

    // MARK: Word by word

    pub fn save_words(app: &App, lines: &[WordLine], song_id: &str, place: Place) {
        if let Ok(data) = serde_json::to_vec(lines) {
            write_atomic(&Self::kept_file(app, "words.json", song_id, place), &data);
        }
    }

    pub fn kept_words(app: &App, song_id: &str) -> Option<Vec<WordLine>> {
        [Place::Download, Place::Cache]
            .into_iter()
            .find_map(|p| read_json(&Self::kept_file(app, "words.json", song_id, p)))
    }

    /// When each word is sung, from the service: an empty list for a song it has none of,
    /// so that is not asked again every time (`SonicClient.words`).
    pub async fn words(app: &App, song_id: &str) -> Result<Vec<WordLine>, SonicError> {
        #[derive(Deserialize)]
        struct WordList {
            lines: Vec<WordLine>,
        }
        let found = sonic(app)
            .get_if_present::<WordList>(&format!("v1/lyrics/{song_id}/words"), &[], Duration::from_secs(20))
            .await?;
        Ok(found.map(|w| w.lines).unwrap_or_default())
    }

    fn remember_words(cache: &mut WordCache, song_id: &str, lines: Vec<WordLine>) {
        cache.kept.insert(song_id.to_string(), lines);
        cache.failed_at.remove(song_id);
        cache.order.push(song_id.to_string());
        if cache.order.len() > 30 {
            let gone = cache.order.remove(0);
            cache.kept.remove(&gone);
        }
    }

    /// When each word of the lines is sung: kept, or asked of the service and kept in
    /// `place`. Not asked again for two minutes after the service could not answer.
    pub async fn cues(
        &self,
        app: &App,
        song_id: &str,
        lines: &[LyricLine],
        place: Option<Place>,
    ) -> HashMap<usize, Vec<WordCue>> {
        if !lines.iter().any(|l| l.start.is_some()) {
            return HashMap::new();
        }
        let wanted = {
            let mut cache = self.words.lock().unwrap();
            if !cache.kept.contains_key(song_id) {
                if let Some(stored) = Self::kept_words(app, song_id) {
                    Self::remember_words(&mut cache, song_id, stored);
                }
            }
            !cache.kept.contains_key(song_id)
                && cache
                    .failed_at
                    .get(song_id)
                    .is_none_or(|at| at.elapsed() >= Duration::from_secs(120))
        };
        if wanted {
            #[derive(Deserialize)]
            struct WordList {
                lines: Vec<WordLine>,
            }
            let answer = sonic(app)
                .get_if_present::<WordList>(&format!("v1/lyrics/{song_id}/words"), &[], Duration::from_secs(20))
                .await;
            let mut cache = self.words.lock().unwrap();
            match answer {
                Ok(found) => {
                    let found = found.map(|w| w.lines).unwrap_or_default();
                    if let Some(place) = place {
                        Self::save_words(app, &found, song_id, place);
                    }
                    Self::remember_words(&mut cache, song_id, found);
                }
                Err(_) => {
                    cache.failed_at.insert(song_id.to_string(), Instant::now());
                }
            }
        }
        let cache = self.words.lock().unwrap();
        lyrics::word_timing::align(lines, cache.kept.get(song_id).map(Vec::as_slice).unwrap_or(&[]))
    }

    // MARK: Readings

    pub fn save_readings(app: &App, tokens: &[Vec<Token>], lines: &[String], song_id: &str, place: Place) {
        if tokens.len() != lines.len() {
            return;
        }
        if let Ok(data) = serde_json::to_vec(&Readings {
            source: lines.to_vec(),
            tokens: tokens.to_vec(),
        }) {
            write_atomic(&Self::kept_file(app, "readings.json", song_id, place), &data);
        }
    }

    pub fn kept_readings(app: &App, song_id: &str, lines: &[String]) -> Option<Vec<Vec<Token>>> {
        [Place::Download, Place::Cache].into_iter().find_map(|p| {
            let kept: Readings = read_json(&Self::kept_file(app, "readings.json", song_id, p))?;
            (kept.source == lines && kept.tokens.len() == lines.len()).then_some(kept.tokens)
        })
    }

    /// Japanese lines as words with their readings, from the service's MeCab.
    pub async fn readings(app: &App, lines: &[String]) -> Result<Vec<Vec<Token>>, SonicError> {
        #[derive(Serialize)]
        struct Body<'a> {
            lines: &'a [String],
        }
        #[derive(Deserialize)]
        struct Answer {
            lines: Vec<Vec<Token>>,
        }
        let (data, status) = sonic(app)
            .post("v1/lyrics/readings", &Body { lines }, Duration::from_secs(20))
            .await?;
        if status != 200 {
            return Err(if status == 404 {
                SonicError {
                    kind: SonicErrorKind::NotFound,
                }
            } else {
                SonicError::status(status)
            });
        }
        let answer: Answer = serde_json::from_slice(&data).map_err(|_| SonicError::status(status))?;
        if answer.lines.len() != lines.len() {
            return Err(SonicError::status(status));
        }
        Ok(answer.lines)
    }

    /// Each line's romanization: Japanese from the readings (kept, else the service's),
    /// everything else spelled here.
    pub async fn romanize(
        app: &App,
        lines: &[String],
        language: Option<&str>,
        kept_id: &str,
        place: Place,
    ) -> Vec<Option<String>> {
        use lyrics::romanizer;
        if lyrics::language::reads_on_server(language) && lines.iter().any(|l| romanizer::needs_romanization(l)) {
            let mut tokens = Self::kept_readings(app, kept_id, lines);
            if tokens.is_none() && !app.is_server_silent() {
                if let Ok(read) = Self::readings(app, lines).await {
                    Self::save_readings(app, &read, lines, kept_id, place);
                    tokens = Some(read);
                }
            }
            if let Some(tokens) = tokens {
                return lines
                    .iter()
                    .zip(tokens.iter())
                    .map(|(line, t)| {
                        if romanizer::needs_romanization(line) {
                            romanizer::romanize_tokens(t, line)
                        } else {
                            None
                        }
                    })
                    .collect();
            }
        }
        romanizer::romanize(lines, language)
    }

    // MARK: Translations

    fn translation_file(app: &App, song_id: &str) -> PathBuf {
        app.paths.lyric_translations.join(format!("{song_id}.json"))
    }

    fn kept_translation_file(app: &App, song_id: &str) -> PathBuf {
        app.paths.lyrics.join(format!("{song_id}.translation.json"))
    }

    fn kept_of(entry: &TranslationEntry, lines: &[String]) -> KeptTranslation {
        let notes = entry
            .notes
            .clone()
            .filter(|n| n.len() == lines.len())
            .unwrap_or_else(|| vec![None; lines.len()]);
        KeptTranslation {
            translations: entry.translations.clone(),
            notes,
            engine: entry.engine.clone(),
        }
    }

    /// The translation of exactly these lines, if there is one: the cache's, else the
    /// download's.
    pub fn kept_translation(&self, app: &App, song_id: &str, lines: &[String]) -> Option<KeptTranslation> {
        let fits = |e: &TranslationEntry| e.source == lines && e.translations.len() == lines.len();
        let mut memory = self.translations.lock().unwrap();
        let found = memory.get(song_id).filter(|e| fits(e)).cloned().or_else(|| {
            [
                Self::translation_file(app, song_id),
                Self::kept_translation_file(app, song_id),
            ]
            .iter()
            .filter_map(read_json::<TranslationEntry>)
            .find(|e| fits(e))
        })?;
        memory.insert(song_id.to_string(), found.clone());
        Some(Self::kept_of(&found, lines))
    }

    /// The translation kept with the song's download, for offline.
    pub fn kept_with_download(app: &App, song_id: &str, lines: &[String]) -> Option<KeptTranslation> {
        let entry: TranslationEntry = read_json(&Self::kept_translation_file(app, song_id))?;
        (entry.source == lines && entry.translations.len() == lines.len()).then(|| Self::kept_of(&entry, lines))
    }

    /// `keep`: the song is downloaded, so it is kept beside its lyrics too.
    pub fn save_translation(
        &self,
        app: &App,
        translations: &[Option<String>],
        notes: Option<&[Option<String>]>,
        engine: Option<&str>,
        lines: &[String],
        song_id: &str,
        keep: bool,
    ) {
        if translations.len() != lines.len() || notes.is_some_and(|n| n.len() != lines.len()) {
            return;
        }
        let entry = TranslationEntry {
            source: lines.to_vec(),
            translations: translations.to_vec(),
            notes: notes.map(<[_]>::to_vec),
            engine: engine.map(str::to_string),
        };
        self.translations
            .lock()
            .unwrap()
            .insert(song_id.to_string(), entry.clone());
        let Ok(data) = serde_json::to_vec(&entry) else { return };
        write_atomic(&Self::translation_file(app, song_id), &data);
        let kept = Self::kept_translation_file(app, song_id);
        if keep || kept.exists() {
            write_atomic(&kept, &data);
        }
    }

    /// One English line per line: the song's whole-song translation when the server has
    /// one, else from the service's model. The first ask starts the work.
    pub async fn translate(
        app: &App,
        lines: &[String],
        language: &str,
        song_id: Option<&str>,
        timeout: Duration,
        made_only: bool,
    ) -> Result<Translation, SonicError> {
        #[derive(Serialize)]
        struct Body<'a> {
            lines: &'a [String],
            language: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            id: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            made_only: Option<bool>,
        }
        #[derive(Deserialize)]
        struct Answer {
            lines: Option<Vec<String>>,
            notes: Option<Vec<Option<String>>>,
            draft: Option<bool>,
            engine: Option<String>,
            error: Option<String>,
        }
        let body = Body {
            lines,
            language,
            id: song_id,
            made_only: made_only.then_some(true),
        };
        let (data, status) = sonic(app).post("v1/lyrics/translate", &body, timeout).await?;
        let answer: Option<Answer> = serde_json::from_slice(&data).ok();
        match status {
            200 => {
                let answer = answer.ok_or(SonicError::status(status))?;
                let english = answer
                    .lines
                    .filter(|l| l.len() == lines.len())
                    .ok_or(SonicError::status(status))?;
                let notes = answer
                    .notes
                    .filter(|n| n.len() == lines.len())
                    .unwrap_or_else(|| vec![None; lines.len()]);
                Ok(Translation::Done(Translated {
                    lines: english,
                    notes,
                    draft: answer.draft == Some(true),
                    engine: answer.engine,
                }))
            }
            202 => Ok(Translation::Translating),
            503 => Ok(Translation::Failed(
                answer
                    .and_then(|a| a.error)
                    .unwrap_or_else(|| "The translator isn't working.".into()),
            )),
            404 => Err(SonicError {
                kind: SonicErrorKind::NotFound,
            }),
            _ => Err(SonicError::status(status)),
        }
    }

    // MARK: Fetching

    /// A song's lyrics for the screen: kept (its own, else its downloaded copy's), else the
    /// server's, kept now -- with a download, or in Caches.
    pub async fn fetch(&self, app: &App, song: &Song) -> Fetched {
        let mut sets = Self::load(app, &song.id).unwrap_or_default();
        let mut kept_id = song.id.clone();
        let copy = app.downloads_center.lyrics_id(app, song);
        if sets.is_empty() && copy != song.id {
            if let Some(found) = Self::load(app, &copy).filter(|c| !c.is_empty()) {
                sets = found;
                kept_id = copy;
            }
        }
        let kept = sets.clone();
        let mut unanswered = false;
        if sets.is_empty() {
            let client = app.client.read().unwrap().clone_for_tasks();
            match client.lyrics(&song.id).await {
                Ok(found) => sets = found,
                Err(error) => unanswered = error.is_unanswered(),
            }
            if !sets.is_empty() {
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

    /// The server's lyrics for a kept song, when they differ: kept in place of the old.
    pub async fn refresh_kept(
        &self,
        app: &App,
        kept: &[StructuredLyrics],
        kept_id: &str,
    ) -> Option<Vec<StructuredLyrics>> {
        if app.is_server_silent() {
            return None;
        }
        let client = app.client.read().unwrap().clone_for_tasks();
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

    // MARK: Found and fixed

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

    /// LRCLIB's lyrics for a song with none, saved beside it on the server by the sonic
    /// service, and with the download when the song is one.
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

    /// Lyrics timed by hand, into the song's own file on the server.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use music_core::paths::Paths;
    use music_core::settings::Settings;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static N: AtomicUsize = AtomicUsize::new(0);

    /// An app whose kept files live in one fresh folder per test.
    fn app(tag: &str) -> Arc<App> {
        let dir = std::env::temp_dir().join(format!(
            "music-wants-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        App::with(Paths::new(Some(dir), None), Settings::memory())
    }

    fn set(synced: bool, lang: Option<&str>, lines: &[&str]) -> StructuredLyrics {
        StructuredLyrics {
            display_artist: None,
            display_title: None,
            lang: lang.map(str::to_string),
            offset: None,
            synced,
            line: Some(
                lines
                    .iter()
                    .map(|v| LyricLine {
                        start: synced.then_some(0),
                        value: (*v).to_string(),
                    })
                    .collect(),
            ),
        }
    }

    #[test]
    fn no_lyrics_asks_for_them_until_marked() {
        let app = app("none");
        let a = app.clone();
        // Nothing kept, nothing marked: the server's lyrics are wanted.
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
        assert_eq!(
            wants,
            Wants {
                lyrics: true,
                ..Default::default()
            }
        );
        // The server said it has none: asked again only after the retry time.
        LyricsService::mark(&a, Mark::NoLyrics, "s1", Place::Download);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
        assert!(wants.is_empty());
        let later = SystemTime::now() + Duration::from_secs(LYRICS_RETRY.as_secs() + 1);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, later, Place::Download));
        assert_eq!(
            wants,
            Wants {
                lyrics: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn synced_lyrics_without_word_timing_ask_for_it() {
        let app = app("words");
        let a = app.clone();
        a.lyrics
            .save(&a, &[set(true, None, &["one two"])], "s1", Place::Download);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
        assert!(wants.words, "a synced set with no words file wants them");
        // Kept (even empty, as the service having none): the file itself is the mark, and
        // the retry time decides when it is asked again.
        LyricsService::save_words(&a, &[], "s1", Place::Download);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
        assert!(!wants.words, "kept, even empty: not asked again yet");
        let later = SystemTime::now() + Duration::from_secs(WORDS_RETRY.as_secs() + 1);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, later, Place::Download));
        assert!(wants.words, "after the retry time, asked again");
        // Unsycned lyrics are never asked for word timing.
        a.lyrics
            .save(&a, &[set(false, None, &["one two"])], "s2", Place::Download);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s2", false, SystemTime::now(), Place::Download));
        assert!(!wants.words, "unsynced lyrics are not timed");
    }

    #[test]
    fn non_english_lyrics_want_a_translation_until_one_is_kept() {
        let app = app("translate");
        let a = app.clone();
        let lines = ["こんにちは世界", "さようなら"];
        a.lyrics
            .save(&a, &[set(true, Some("ja"), &lines)], "s1", Place::Download);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
        assert!(wants.translation, "a Japanese set with no translation wants one");
        // Kept with the download: nothing more to ask.
        let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        let entry = serde_json::json!({ "source": text, "translations": text.iter().map(|t| Some(t.clone())).collect::<Vec<_>>(), "notes": null, "engine": null });
        std::fs::write(
            a.paths.lyrics.join("s1.translation.json"),
            serde_json::to_vec(&entry).unwrap(),
        )
        .unwrap();
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
        assert!(!wants.translation, "a kept translation settles it");
        // English wants none.
        a.lyrics
            .save(&a, &[set(false, Some("en"), &["hello world"])], "s2", Place::Download);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s2", false, SystemTime::now(), Place::Download));
        assert!(wants.is_empty(), "English lyrics want nothing more");
    }

    #[test]
    fn readings_are_asked_only_where_the_desktop_reads_them() {
        let app = app("readings");
        let a = app.clone();
        let lines = ["こんにちは世界"];
        a.lyrics
            .save(&a, &[set(true, Some("ja"), &lines)], "s1", Place::Download);
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", true, SystemTime::now(), Place::Download));
        assert!(wants.readings, "the desktop's tokenizer needs the service's readings");
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", false, SystemTime::now(), Place::Download));
        assert!(!wants.readings, "the phone reads them itself");
        // Kept readings, of exactly these lines: nothing to ask.
        let tokens: Vec<Vec<music_core::lyrics::romanizer::Token>> = vec![vec![]];
        LyricsService::save_readings(
            &a,
            &tokens,
            &lines.iter().map(|l| l.to_string()).collect::<Vec<_>>(),
            "s1",
            Place::Download,
        );
        let wants = a
            .runtime
            .block_on(a.lyrics.wants(&a, "s1", true, SystemTime::now(), Place::Download));
        assert!(!wants.readings);
    }
}
