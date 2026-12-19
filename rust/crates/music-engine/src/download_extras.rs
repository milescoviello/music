//! What a download keeps besides its audio, so the song works offline as it does online:
//! its lyrics, the server's translation of them with its notes, when each word is sung,
//! the desktop's readings for a script it has no tokenizer of its own for, its analysis,
//! and the covers (Swift: `DownloadExtras`, `DownloadLyrics`, `ArtworkStore.persistAll`).
//!
//! Every download is swept for what it lacks -- at launch, back in the foreground, when
//! the network returns -- and each piece is asked for until it is kept, or the server says
//! it has none, which is asked again after a time (the retry times in `LyricsService`).
//! Nothing already here is fetched again, and the audio never is. Two songs at a time; a
//! sweep stops at the first request the server leaves unanswered and carries on once it
//! answers.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use music_core::cache::CacheKey;
use music_core::lyrics;
use music_core::models::Song;

use crate::app::App;
use crate::lyrics_service::{LYRICS_RETRY, LyricsService, Mark, Place, Translation, Wants};

/// The desktop reads some scripts through the service; the phone reads them itself,
/// offline as well (`DownloadExtras.readsOnServer`).
pub fn reads_on_server() -> bool {
    cfg!(target_os = "linux")
}

const CONCURRENT: usize = 2;
/// A sweep that went through every download is not run again for this long: the retries it
/// would make are days apart.
const SWEEP_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Default)]
struct Tally {
    lyrics: usize,
    no_lyrics: usize,
    words: usize,
    translations: usize,
    readings: usize,
    abouts: usize,
    analyses: usize,
    /// Of the songs above, how many the stream cache holds rather than Downloads.
    cached: usize,
}

impl Tally {
    fn is_empty(&self) -> bool {
        self.lyrics + self.no_lyrics + self.words + self.translations + self.readings + self.abouts + self.analyses == 0
    }
}

#[derive(Default)]
struct State {
    /// Songs to look at, in turn; new downloads go ahead of what a sweep found, and songs
    /// the stream cache just took after both.
    waiting: Vec<(Song, Place)>,
    queued: HashSet<String>,
    running: usize,
    /// Looked at this session and lacking nothing: a sweep passes them without reading
    /// their files again.
    complete: HashSet<String>,
    sweeping: bool,
    /// Whether the songs queued came from a sweep, which counts as done once they are.
    sweep_queued: bool,
    swept_at: Option<SystemTime>,
    /// A sweep the server's silence stopped, to carry on when it answers.
    stopped_by_silence: bool,
    tally: Tally,
    /// Albums whose About was looked for this session.
    about_albums: HashSet<String>,
    summary_running: bool,
}

/// What one song's keep ended as (Swift's `Outcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Nothing left to ask for now.
    Kept,
    /// Something could not be had -- the sonic service down, a song the server refuses:
    /// the next sweep asks again.
    Partly,
    /// The music server answered nothing: the sweep stops here.
    Silent,
}

#[derive(Default)]
pub struct DownloadExtras {
    state: Mutex<State>,
}

impl DownloadExtras {
    /// Songs just asked to be downloaded, ahead of anything a sweep found.
    pub fn keep(app: &Arc<App>, songs: &[Song]) {
        let mut state = app.download_extras.state.lock().unwrap();
        let mut jobs = Vec::new();
        for song in songs {
            if state.queued.contains(&song.id) {
                continue;
            }
            state.queued.insert(song.id.clone());
            state.complete.remove(&song.id);
            jobs.push((song.clone(), Place::Download));
        }
        if jobs.is_empty() {
            return;
        }
        state.waiting.splice(0..0, jobs);
        drop(state);
        Self::pump(app);
    }

    /// A song the stream cache just took, ahead of playing it: offline it plays from there,
    /// and its lyrics, translation and word timing should be there too. Kept in Caches with
    /// it. Not for a downloaded song, which has its own.
    pub fn keep_cached(app: &Arc<App>, song: &Song) {
        if app.downloads_center.is_downloaded_id(app, &song.id) {
            return;
        }
        let mut state = app.download_extras.state.lock().unwrap();
        if state.queued.contains(&song.id) || state.complete.contains(&song.id) {
            return;
        }
        state.queued.insert(song.id.clone());
        state.waiting.push((song.clone(), Place::Cache));
        drop(state);
        Self::pump(app);
    }

    /// The server answers again: what its silence held up carries on.
    pub fn server_answered(app: &Arc<App>) {
        let stopped = app.download_extras.state.lock().unwrap().stopped_by_silence;
        if stopped {
            let a = app.clone();
            app.runtime.spawn(async move { Self::sweep(&a, false).await });
        }
        Self::pump(app);
    }

    /// Every download, for what it lacks. Returns at once; cheap when a sweep went through
    /// them all a little while ago. `force`: whatever the last sweep was, as overnight.
    pub async fn sweep(app: &Arc<App>, force: bool) {
        {
            let mut state = app.download_extras.state.lock().unwrap();
            if state.sweeping {
                return;
            }
            if app.sign_in_secret().is_none() {
                return;
            }
            // Every song's first request would wait out its timeout; picked up when it answers.
            if force {
                state.swept_at = None;
            }
            if app.is_server_silent() {
                state.stopped_by_silence = true;
                return;
            }
            if !state.stopped_by_silence
                && let Some(at) = state.swept_at
                && at.elapsed().map(|d| d < SWEEP_EVERY).unwrap_or(false)
            {
                return;
            }
            state.sweeping = true;
        }
        let songs: Vec<Song> = {
            let mut store = app.downloads.lock().unwrap();
            let catalog = store.catalog();
            catalog
                .entries
                .values()
                .chain(catalog.pending.values())
                .map(|e| e.song.clone())
                .collect()
        };
        let candidates: Vec<Song> = {
            let state = app.download_extras.state.lock().unwrap();
            songs
                .iter()
                .filter(|s| !state.complete.contains(&s.id) && !state.queued.contains(&s.id))
                .cloned()
                .collect()
        };
        // The files of a few hundred songs read and their languages told: off the caller's
        // thread, one at a time so the marks stay honest.
        let mut lacking = Vec::new();
        for song in &candidates {
            if !app.sonic.has_analysis(app, &song.id)
                || !app
                    .lyrics
                    .wants(app, &song.id, reads_on_server(), SystemTime::now(), Place::Download)
                    .await
                    .is_empty()
            {
                lacking.push(song.clone());
            }
        }
        // The analyses of songs no longer downloaded go (an empty list could be a catalog
        // that did not read, so nothing goes then).
        if !songs.is_empty() {
            app.sonic
                .downloads_analyses(app)
                .keep_only(songs.iter().map(|song| song.id.as_str()));
        }
        {
            let lacking_ids: HashSet<String> = lacking.iter().map(|s| s.id.clone()).collect();
            let mut state = app.download_extras.state.lock().unwrap();
            for song in &candidates {
                if !lacking_ids.contains(&song.id) {
                    state.complete.insert(song.id.clone());
                }
            }
            state.stopped_by_silence = false;
            state.sweeping = false;
        }

        if lacking.is_empty() {
            app.download_extras.state.lock().unwrap().swept_at = Some(SystemTime::now());
        } else {
            app.log(
                "downloads",
                &format!(
                    "{} of {} downloads lack their analysis, lyrics, translation or word timing: fetching them",
                    lacking.len(),
                    songs.len()
                ),
            );
            {
                let mut state = app.download_extras.state.lock().unwrap();
                state.sweep_queued = true;
                for song in &lacking {
                    state.queued.insert(song.id.clone());
                }
                state
                    .waiting
                    .extend(lacking.iter().cloned().map(|s| (s, Place::Download)));
            }
            Self::pump(app);
        }
        Self::keep_covers(app, &songs).await;
    }

    /// Returns once nothing is left to fetch: a sweep and everything it queued. False when
    /// the server stopped answering. (Swift also stops on cancellation; the engine task
    /// that awaits this is dropped instead.)
    pub async fn idle(app: &Arc<App>) -> bool {
        loop {
            {
                let state = app.download_extras.state.lock().unwrap();
                if !state.sweeping && state.running == 0 && state.waiting.is_empty() {
                    return !state.stopped_by_silence;
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    /// Covers for every download, each album's once: a file check for those already kept.
    async fn keep_covers(app: &Arc<App>, songs: &[Song]) {
        let mut seen = HashSet::new();
        for song in songs {
            let Some(cover) = song.cover_art.as_ref().filter(|c| seen.insert((*c).clone())) else {
                continue;
            };
            // Each would wait out its own timeout; the next sweep tries again.
            if app.is_server_silent() {
                return;
            }
            persist_all(app, cover).await;
        }
    }

    fn pump(app: &Arc<App>) {
        // Held while the server answers nothing, rather than each asking and timing out.
        if app.is_server_silent() {
            return;
        }
        let mut jobs = Vec::new();
        {
            let mut state = app.download_extras.state.lock().unwrap();
            while state.running < CONCURRENT && !state.waiting.is_empty() {
                jobs.push(state.waiting.remove(0));
                state.running += 1;
            }
        }
        for (song, place) in jobs {
            let a = app.clone();
            app.runtime.spawn(async move {
                let outcome = Self::keep_extras(&a, &song, place).await;
                if place == Place::Cache && outcome == Outcome::Kept {
                    a.download_extras.state.lock().unwrap().tally.cached += 1;
                }
                Self::finished(&a, &song.id, outcome);
            });
        }
    }

    fn finished(app: &Arc<App>, song_id: &str, outcome: Outcome) {
        let mut summary = false;
        {
            let mut state = app.download_extras.state.lock().unwrap();
            state.running -= 1;
            state.queued.remove(song_id);
            match outcome {
                Outcome::Kept => {
                    state.complete.insert(song_id.to_string());
                }
                Outcome::Partly => {}
                Outcome::Silent => {
                    if !state.stopped_by_silence {
                        state.stopped_by_silence = true;
                        let left = state.waiting.len() + 1;
                        app.log(
                            "downloads",
                            &format!("the server isn't answering: {left} downloads' lyrics left for when it does"),
                        );
                    }
                    // Downloads are found again by the next sweep; cached songs when next cached.
                    let gone: Vec<String> = state.waiting.drain(..).map(|(song, _)| song.id).collect();
                    for id in gone {
                        state.queued.remove(&id);
                    }
                }
            }
            if state.running == 0 && state.waiting.is_empty() {
                if state.sweep_queued && !state.stopped_by_silence {
                    state.swept_at = Some(SystemTime::now());
                }
                state.sweep_queued = false;
                // Once for a run of them: the stream cache takes songs one at a time, and
                // each was a line of its own in the log.
                summary = !state.tally.is_empty() && !state.summary_running;
            }
        }
        if summary {
            app.download_extras.state.lock().unwrap().summary_running = true;
            let a = app.clone();
            app.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Self::log_tally(&a);
            });
        }
    }

    fn log_tally(app: &Arc<App>) {
        let done = std::mem::take(&mut app.download_extras.state.lock().unwrap().tally);
        app.download_extras.state.lock().unwrap().summary_running = false;
        if done.is_empty() {
            return;
        }
        let readings = if reads_on_server() {
            format!(", readings for {}", done.readings)
        } else {
            String::new()
        };
        let cached = if done.cached > 0 {
            format!("; {} of the songs are cached, not downloaded", done.cached)
        } else {
            String::new()
        };
        app.log(
            "downloads",
            &format!(
                "kept with downloads: lyrics for {} ({} with none on the server), word timing for {}, {} translations{readings}, About for {}, analyses for {}{cached}",
                done.lyrics, done.no_lyrics, done.words, done.translations, done.abouts, done.analyses
            ),
        );
    }

    async fn keep_extras(app: &Arc<App>, song: &Song, place: Place) -> Outcome {
        let id = song.id.clone();
        // Removed meanwhile: from Downloads, or from the stream cache.
        match place {
            Place::Download => {
                if app.downloads_center.status(app, &id) == crate::downloads::Status::None {
                    return Outcome::Kept;
                }
            }
            Place::Cache => {
                if app.stream_cache.any_file(&id).is_none() || app.downloads_center.is_downloaded_id(app, &id) {
                    return Outcome::Kept;
                }
            }
        }
        if place == Place::Download && !app.is_server_silent() {
            // Its covers first: a file check once the album's are kept.
            if let Some(cover) = song.cover_art.as_ref() {
                persist_all(app, cover).await;
            }
            // The seekbar's shape, which the phone could only measure itself offline.
            crate::seekbar_levels::SeekbarLevels::request(app, &id);
        }
        let mut sets = LyricsService::load(app, &id).unwrap_or_default();
        if sets.is_empty() && !LyricsService::is_marked(app, Mark::NoLyrics, &id, LYRICS_RETRY, place) {
            let client = app.tasks_client();
            match client.lyrics(&id).await {
                Ok(found) => {
                    if found.is_empty() {
                        LyricsService::mark(app, Mark::NoLyrics, &id, place);
                        app.download_extras.state.lock().unwrap().tally.no_lyrics += 1;
                    } else {
                        app.lyrics.save(app, &found, &id, place);
                        app.download_extras.state.lock().unwrap().tally.lyrics += 1;
                    }
                    sets = found;
                }
                Err(error) if error.is_transport() => return Outcome::Silent,
                Err(_) => return Outcome::Partly,
            }
        }

        if !app.sonic.is_available() {
            return Outcome::Partly;
        }
        let mut outcome = Outcome::Kept;
        if !Self::keep_analysis(app, &id).await {
            outcome = Outcome::Partly;
        }
        if place == Place::Download && !Self::keep_about(app, song).await {
            outcome = Outcome::Partly;
        }

        // What the kept lyrics still lack (the .lyrics part was just asked for above).
        let wants = Wants {
            lyrics: false,
            ..app
                .lyrics
                .wants(app, &id, reads_on_server(), SystemTime::now(), place)
                .await
        };
        if wants.is_empty() {
            return outcome;
        }
        let Some(shown) = lyrics::shown(&sets, lyrics::preferred_language().as_deref()) else {
            return outcome;
        };
        if shown.lines().is_empty() {
            return outcome;
        }
        let text: Vec<String> = shown.lines().iter().map(|l| l.value.clone()).collect();
        let language = lyrics::language::detect(&text, shown.lang.as_deref());

        if wants.words {
            match LyricsService::words(app, &id).await {
                Ok(found) => {
                    LyricsService::save_words(app, &found, &id, place);
                    if !found.is_empty() {
                        app.download_extras.state.lock().unwrap().tally.words += 1;
                    }
                }
                Err(_) => outcome = Outcome::Partly,
            }
        }

        if wants.translation {
            let asked = lyrics::language::lines_to_translate(&text);
            let asked_lines: Vec<String> = asked.iter().map(|i| text[*i].clone()).collect();
            // Only one the server has made already: asking for one it has not would set its
            // model going on every downloaded song, opened or not.
            match LyricsService::translate(
                app,
                &asked_lines,
                language.as_deref().unwrap_or(""),
                Some(&id),
                Duration::from_secs(20),
                true,
            )
            .await
            {
                // The phone shows the server's whole-song translations and makes its own
                // otherwise; the desktop shows whatever the service made.
                Ok(Translation::Done(made)) if made.is_whole_song() || (reads_on_server() && !made.draft) => {
                    let (lines, notes) = lyrics::placed(&made.lines, &made.notes, &asked, &text);
                    app.lyrics.save_translation(
                        app,
                        &lines,
                        Some(&notes),
                        made.engine.as_deref(),
                        &text,
                        &id,
                        place == Place::Download,
                    );
                    app.download_extras.state.lock().unwrap().tally.translations += 1;
                }
                Ok(_) => {
                    LyricsService::mark(app, Mark::NoTranslation, &id, place);
                }
                Err(error) if error.kind == music_core::sonic::SonicErrorKind::NotFound => {
                    LyricsService::mark(app, Mark::NoTranslation, &id, place);
                }
                Err(_) => outcome = Outcome::Partly,
            }
        }

        if wants.readings {
            match LyricsService::readings(app, &text).await {
                Ok(tokens) => {
                    LyricsService::save_readings(app, &tokens, &text, &id, place);
                    app.download_extras.state.lock().unwrap().tally.readings += 1;
                }
                Err(_) => outcome = Outcome::Partly,
            }
        }
        outcome
    }

    /// The song's About, and its album's once a session, as the service has them already
    /// (`stored_only`: nothing looked up for this). Kept where the About sheet and the
    /// album page look when the service can't be reached. False when the service could not
    /// answer.
    /// The song's analysis, kept beside its audio (with the download, never trimmed, or in
    /// Caches with the cached audio). False when the server could not be asked; a song the
    /// server has not analysed yet is asked again by a later sweep.
    async fn keep_analysis(app: &Arc<App>, id: &str) -> bool {
        if app.sonic.has_analysis(app, id) {
            return true;
        }
        match app.sonic.analysis(app, id).await {
            Ok(music_core::analysis::Fetched::Server(_)) => {
                app.download_extras.state.lock().unwrap().tally.analyses += 1;
                true
            }
            Ok(_) => true,
            Err(_) => false,
        }
    }

    async fn keep_about(app: &Arc<App>, song: &Song) -> bool {
        let song_key = CacheKey::about("song", &song.id);
        let result: Result<bool, music_core::sonic::SonicError> = async {
            if app.cache.load::<crate::about::SongAbout>(&song_key).is_none()
                && let Some(about) = crate::about::stored_song(app, &song.id).await?
            {
                app.cache.store(&about, &song_key);
                app.download_extras.state.lock().unwrap().tally.abouts += 1;
            }
            if let Some(album_id) = song.album_id.as_ref()
                && app
                    .download_extras
                    .state
                    .lock()
                    .unwrap()
                    .about_albums
                    .insert(album_id.clone())
            {
                let album_key = CacheKey::about("album", album_id);
                if app.cache.load::<crate::about::SongAbout>(&album_key).is_none()
                    && let Some(about) = crate::about::stored_album(
                        app,
                        album_id,
                        song.album.as_deref().unwrap_or(""),
                        song.album_artists
                            .as_ref()
                            .and_then(|a| a.first())
                            .map(|a| a.name.as_str())
                            .or(song.artist.as_deref()),
                    )
                    .await?
                {
                    app.cache.store(&about, &album_key);
                }
            }
            Ok(true)
        }
        .await;
        result.unwrap_or(false)
    }
}

/// Every size a downloaded track needs (Swift's `ArtworkStore.persistAll`: thumb, card,
/// full), as the server's own bytes: no decode and no second pass.
async fn persist_all(app: &Arc<App>, cover_id: &str) {
    for size in [160u32, 512, 1200] {
        persist(app, cover_id, size).await;
    }
}

fn persisting() -> &'static Mutex<HashSet<String>> {
    static PERSISTING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    PERSISTING.get_or_init(Default::default)
}

async fn persist(app: &Arc<App>, cover_id: &str, size: u32) {
    let safe = cover_id.replace('/', "_");
    let cached = app.paths.covers.join(format!("{safe}@{size}"));
    let destination = app.paths.artwork.join(format!("{safe}@{size}.jpg"));
    {
        let mut persisting = persisting().lock().unwrap();
        if persisting.contains(&destination.to_string_lossy().into_owned()) || destination.exists() {
            return;
        }
        persisting.insert(destination.to_string_lossy().into_owned());
    }
    // The server's own bytes, fetched into the cover cache and copied. Off this task's
    // caller; a failure leaves nothing behind and the next sweep tries again.
    if !cached.exists() {
        let Some(url) = app.cover_url(&safe, size) else {
            persisting()
                .lock()
                .unwrap()
                .remove(&destination.to_string_lossy().into_owned());
            return;
        };
        let data = match reqwest::get(url).await.ok() {
            Some(response) => response.bytes().await.ok(),
            None => None,
        };
        let Some(data) = data else {
            persisting()
                .lock()
                .unwrap()
                .remove(&destination.to_string_lossy().into_owned());
            return;
        };
        if std::fs::write(&cached, data).is_err() {
            persisting()
                .lock()
                .unwrap()
                .remove(&destination.to_string_lossy().into_owned());
            return;
        }
    }
    let _ = std::fs::copy(&cached, &destination);
    persisting()
        .lock()
        .unwrap()
        .remove(&destination.to_string_lossy().into_owned());
}
