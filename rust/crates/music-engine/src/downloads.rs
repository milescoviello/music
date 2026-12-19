//! Downloads: songs fetched to keep, alone or as an album or playlist, and what the screens
//! show of them -- downloaded, arriving and how far, waiting. (Swift: `DownloadCenter`.)
//!
//! The catalog (`catalog.json`) is the Swift app's own, so both apps see the same downloads.
//! Each file is fetched to a `.part` beside it and moved into place when it is whole and
//! is audio (a server error comes back as a small JSON or XML body, and is not kept).
//! Four at a time; ones left waiting by a quit are asked for again at launch, and a stalled
//! one after five minutes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use music_core::download_catalog::{CollectionState, DownloadQuality, Entry, Membership, SwiftDate};
use music_core::models::Song;

use crate::app::{App, Event};
use crate::models::recording_key;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    None,
    Waiting,
    Downloading(f64),
    Downloaded,
}

#[derive(Default)]
struct State {
    progress: HashMap<String, f64>,
    asking: HashMap<String, HashSet<String>>,
    asked_at: HashMap<String, Instant>,
    /// Recording -> (song id, album id) of each downloaded song: the same recording in the
    /// other library plays from it.
    copies: HashMap<String, (String, Option<String>)>,
    copies_generation: u64,
    resuming: bool,
}

pub struct DownloadCenter {
    state: Mutex<State>,
    slots: Arc<tokio::sync::Semaphore>,
}

impl Default for DownloadCenter {
    fn default() -> Self {
        DownloadCenter {
            state: Mutex::new(State::default()),
            slots: Arc::new(tokio::sync::Semaphore::new(4)),
        }
    }
}

impl DownloadCenter {
    fn refresh_copies(&self, app: &App) {
        let mut downloads = app.downloads.lock().unwrap();
        let catalog = downloads.catalog();
        let mut copies = HashMap::new();
        for entry in catalog.entries.values() {
            copies.insert(
                recording_key(&entry.song),
                (entry.song.id.clone(), entry.song.album_id.clone()),
            );
        }
        drop(downloads);
        let mut state = self.state.lock().unwrap();
        state.copies = copies;
        state.copies_generation += 1;
    }

    fn copy_of(&self, song: &Song) -> Option<String> {
        let state = self.state.lock().unwrap();
        let (id, album) = state.copies.get(&recording_key(song))?;
        if *id == song.id || (album.is_some() && *album == song.album_id) {
            return None;
        }
        Some(id.clone())
    }

    /// The song whose kept lyrics go with this one: its own when it is downloaded, else its
    /// copy's from the other library when that is. Its own id otherwise.
    pub fn lyrics_id(&self, app: &App, song: &Song) -> String {
        if self.is_downloaded_id(app, &song.id) {
            return song.id.clone();
        }
        match self.copy_of(song) {
            Some(copy) if self.is_downloaded_id(app, &copy) => copy,
            _ => song.id.clone(),
        }
    }

    pub fn is_downloaded_id(&self, app: &App, song_id: &str) -> bool {
        app.downloads.lock().unwrap().catalog().entries.contains_key(song_id)
    }

    /// This song, or the same recording from the other library.
    pub fn is_downloaded(&self, app: &App, song: &Song) -> bool {
        self.is_downloaded_id(app, &song.id) || self.copy_of(song).is_some_and(|c| self.is_downloaded_id(app, &c))
    }

    pub fn local_path(&self, app: &App, song: &Song) -> Option<std::path::PathBuf> {
        app.download_path_of(&song.id)
            .or_else(|| self.copy_of(song).and_then(|c| app.download_path_of(&c)))
    }

    pub fn status(&self, app: &App, song_id: &str) -> Status {
        let mut downloads = app.downloads.lock().unwrap();
        let catalog = downloads.catalog();
        if catalog.entries.contains_key(song_id) {
            return Status::Downloaded;
        }
        let pending = catalog.pending.contains_key(song_id);
        drop(downloads);
        if let Some(f) = self.state.lock().unwrap().progress.get(song_id) {
            return Status::Downloading(*f);
        }
        if pending { Status::Waiting } else { Status::None }
    }

    pub fn is_arriving(&self, app: &App, song_id: &str) -> bool {
        matches!(self.status(app, song_id), Status::Waiting | Status::Downloading(_))
    }

    pub fn active_count(&self) -> usize {
        self.state.lock().unwrap().progress.len()
    }

    /// The songs a transfer is behind right now: for a report's "stalled downloads" (the
    /// waiting ones that are not these).
    pub fn downloading(&self) -> Vec<String> {
        self.state.lock().unwrap().progress.keys().cloned().collect()
    }

    /// How far one download has got, while a transfer is behind it.
    pub fn progress_of(&self, song_id: &str) -> Option<f64> {
        self.state.lock().unwrap().progress.get(song_id).copied()
    }

    pub fn has_download(&self, app: &App, group_id: &str) -> bool {
        app.downloads.lock().unwrap().catalog().group_ids().contains(group_id)
            || self.state.lock().unwrap().asking.contains_key(group_id)
    }

    pub fn collection_state(&self, app: &App, songs: &[Song], group_id: &str) -> CollectionState {
        let (progress, asked) = {
            let state = self.state.lock().unwrap();
            (state.progress.clone(), state.asking.contains_key(group_id))
        };
        let ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
        app.downloads
            .lock()
            .unwrap()
            .catalog()
            .collection_state(&ids, group_id, &progress, asked)
    }

    pub fn is_fully_local(&self, app: &App, songs: &[Song]) -> bool {
        !songs.is_empty() && songs.iter().all(|s| self.is_downloaded(app, s))
    }

    /// Where a song comes from for keeping: the file as stored, or an MP3 at the quality's
    /// rate (and for the formats the player cannot read).
    fn request(app: &App, song: &Song, quality: DownloadQuality) -> Option<(String, String)> {
        let bit_rate = quality.max_bit_rate().unwrap_or(320);
        let transcode =
            quality != DownloadQuality::Original || crate::controller::needs_transcode(song.suffix.as_deref());
        if transcode {
            let url = app.signed_url(
                "stream.view",
                &[
                    ("id".into(), song.id.clone()),
                    ("format".into(), "mp3".into()),
                    ("maxBitRate".into(), bit_rate.to_string()),
                ],
            )?;
            Some((url, "mp3".into()))
        } else {
            let url = app.signed_url("download.view", &[("id".into(), song.id.clone())])?;
            Some((url, song.suffix.clone().unwrap_or_else(|| "mp3".into())))
        }
    }

    /// Downloads `songs`, as part of `group` (an album or playlist) when given. Songs already
    /// here or on the way join the group instead.
    pub fn download(app: &Arc<App>, songs: &[Song], group: Option<(&str, &str)>, quality: DownloadQuality) {
        let me = &app.downloads_center;
        let membership = group
            .map(|(id, name)| Membership {
                id: id.to_string(),
                name: Some(name.to_string()),
            })
            .unwrap_or_else(Membership::own);
        let present: Vec<String> = songs
            .iter()
            .filter(|s| me.status(app, &s.id) != Status::None)
            .map(|s| s.id.clone())
            .collect();
        if !present.is_empty() {
            app.downloads.lock().unwrap().join(&present, &membership);
        }
        let wanted: Vec<&Song> = songs.iter().filter(|s| me.status(app, &s.id) == Status::None).collect();
        let wanted_songs: Vec<Song> = wanted.iter().map(|s| (*s).clone()).collect();
        let what = group
            .map(|(_, n)| format!("“{n}”"))
            .unwrap_or_else(|| format!("{} songs", songs.len()));
        app.log(
            "download",
            &format!(
                "asked for {what}: {} to download, {} already here or on the way, {}",
                wanted.len(),
                present.len(),
                quality.raw()
            ),
        );
        if wanted.is_empty() {
            app.emit(Event::Downloads);
            return;
        }
        let mut queued: Vec<(Entry, String)> = Vec::new();
        for song in wanted {
            let Some((url, suffix)) = Self::request(app, song, quality) else {
                continue;
            };
            let entry = Entry {
                song: song.clone(),
                filename: format!("{}.{suffix}", song.id),
                byte_count: quality.estimated_bytes(song),
                added_at: SwiftDate::now(),
                group_id: group.map(|(id, _)| id.to_string()),
                group_name: group.map(|(_, n)| n.to_string()),
                quality_raw: Some(quality.raw().to_string()),
                memberships_stored: None,
            };
            queued.push((entry, url));
        }
        if queued.is_empty() {
            return;
        }
        {
            let mut state = me.state.lock().unwrap();
            for (entry, _) in &queued {
                state.progress.entry(entry.song.id.clone()).or_insert(0.0);
                state.asked_at.insert(entry.song.id.clone(), Instant::now());
            }
            if let Some((id, _)) = group {
                state
                    .asking
                    .entry(id.to_string())
                    .or_default()
                    .extend(queued.iter().map(|(e, _)| e.song.id.clone()));
            }
        }
        app.downloads
            .lock()
            .unwrap()
            .mark_pending(queued.iter().map(|(e, _)| e.clone()).collect());
        if let Some((id, _)) = group {
            let mut state = me.state.lock().unwrap();
            if let Some(asked) = state.asking.get_mut(id) {
                for (e, _) in &queued {
                    asked.remove(&e.song.id);
                }
                if asked.is_empty() {
                    state.asking.remove(id);
                }
            }
        }
        app.emit(Event::Downloads);
        for (entry, url) in queued {
            Self::fetch(app, entry, url);
        }
        // Lyrics, their translation and word timing, and cover art are fetched now rather
        // than at play time: offline is exactly when they cannot be fetched. Two songs at
        // a time, and asked again until kept (Swift's `downloadExtras.keep`).
        crate::download_extras::DownloadExtras::keep(app, &wanted_songs);
    }

    fn fetch(app: &Arc<App>, entry: Entry, url: String) {
        let app = app.clone();
        let slots = app.downloads_center.slots.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            let Ok(_slot) = slots.acquire().await else {
                return;
            };
            let id = entry.song.id.clone();
            // Withdrawn while it waited for a slot.
            if !app.downloads_center.state.lock().unwrap().progress.contains_key(&id) {
                return;
            }
            match fetch_file(&app, &entry, &url).await {
                Ok(bytes) => app.downloads_center.finished(&app, &id, bytes),
                Err(Failure::Interrupted(reason)) => app.downloads_center.interrupted(&app, &id, &reason),
                Err(Failure::Failed(reason)) => app.downloads_center.failed(&app, &id, &reason),
                Err(Failure::Withdrawn) => {}
            }
        });
    }

    fn progressed(&self, app: &App, song_id: &str, fraction: f64) {
        let stepped = (fraction * 100.0).floor() / 100.0;
        let changed = {
            let mut state = self.state.lock().unwrap();
            match state.progress.get_mut(song_id) {
                Some(current) if *current != stepped => {
                    *current = stepped;
                    true
                }
                _ => false,
            }
        };
        if changed {
            app.emit(Event::Downloads);
        }
    }

    fn finished(&self, app: &App, song_id: &str, bytes: i64) {
        let title = app
            .downloads
            .lock()
            .unwrap()
            .catalog()
            .pending
            .get(song_id)
            .map(|e| e.song.title.clone())
            .unwrap_or_else(|| song_id.to_string());
        app.log(
            "download",
            &format!("“{title}” ({song_id}) downloaded, {}", size_text(bytes)),
        );
        {
            let mut state = self.state.lock().unwrap();
            state.progress.remove(song_id);
            state.asked_at.remove(song_id);
        }
        app.downloads.lock().unwrap().complete(song_id, bytes);
        self.refresh_copies(app);
        app.emit(Event::Downloads);
    }

    fn interrupted(&self, app: &Arc<App>, song_id: &str, reason: &str) {
        let title = app
            .downloads
            .lock()
            .unwrap()
            .catalog()
            .pending
            .get(song_id)
            .map(|e| e.song.title.clone())
            .unwrap_or_else(|| song_id.to_string());
        app.log(
            "download",
            &format!("“{title}” ({song_id}) interrupted, trying again in a minute: {reason}"),
        );
        self.state.lock().unwrap().progress.remove(song_id);
        app.emit(Event::Downloads);
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            DownloadCenter::resume_waiting(&app);
        });
    }

    fn failed(&self, app: &App, song_id: &str, reason: &str) {
        let title = app
            .downloads
            .lock()
            .unwrap()
            .catalog()
            .pending
            .get(song_id)
            .map(|e| e.song.title.clone())
            .unwrap_or_else(|| song_id.to_string());
        app.log("download", &format!("“{title}” ({song_id}) failed: {reason}"));
        self.state.lock().unwrap().progress.remove(song_id);
        app.downloads.lock().unwrap().cancel_pending(song_id);
        app.emit(Event::Downloads);
    }

    /// Asks again for what was left waiting: by a quit, or an interruption.
    pub fn resume_waiting(app: &Arc<App>) {
        if app.is_server_silent() {
            return;
        }
        let me = &app.downloads_center;
        {
            let mut state = me.state.lock().unwrap();
            if state.resuming {
                return;
            }
            state.resuming = true;
        }
        let pending: Vec<Entry> = app
            .downloads
            .lock()
            .unwrap()
            .catalog()
            .pending
            .values()
            .cloned()
            .collect();
        let mut restarted = Vec::new();
        for entry in pending {
            let id = entry.song.id.clone();
            let running = {
                let state = me.state.lock().unwrap();
                state.progress.contains_key(&id)
                    && state.asked_at.get(&id).is_some_and(|at| at.elapsed().as_secs() <= 30)
            };
            if running {
                continue;
            }
            let Some((url, _)) = Self::request(app, &entry.song, entry.quality()) else {
                continue;
            };
            {
                let mut state = me.state.lock().unwrap();
                state.progress.insert(id.clone(), 0.0);
                state.asked_at.insert(id.clone(), Instant::now());
            }
            restarted.push(entry.song.title.clone());
            Self::fetch(app, entry, url);
        }
        me.state.lock().unwrap().resuming = false;
        if !restarted.is_empty() {
            let names: Vec<String> = restarted.iter().take(3).map(|t| format!("“{t}”")).collect();
            app.log(
                "download",
                &format!(
                    "resumed {} waiting: {}{}",
                    restarted.len(),
                    names.join(", "),
                    if restarted.len() > 3 { "…" } else { "" }
                ),
            );
            app.emit(Event::Downloads);
        }
    }

    /// At launch: the copies index, copies the player cannot read queued again, then what
    /// was waiting.
    pub fn start(app: &Arc<App>) {
        app.downloads_center.refresh_copies(app);
        Self::replace_unreadable(app);
        Self::resume_waiting(app);
    }

    /// Copies an earlier app kept in a format this player cannot read (Opus, WMA, APE,
    /// WavPack), queued to be fetched again as the MP3 that new downloads of them are. Each
    /// stays, playing through the server's conversion, until its MP3 is in.
    fn replace_unreadable(app: &Arc<App>) {
        let replacements: Vec<Entry> = {
            let mut downloads = app.downloads.lock().unwrap();
            let catalog = downloads.catalog();
            catalog
                .entries
                .values()
                .filter(|e| unreadable(e) && !catalog.pending.contains_key(&e.song.id))
                .map(|e| Entry {
                    filename: format!("{}.mp3", e.song.id),
                    ..e.clone()
                })
                .collect()
        };
        if replacements.is_empty() {
            return;
        }
        let names: Vec<String> = replacements
            .iter()
            .take(3)
            .map(|e| format!("“{}”", e.song.title))
            .collect();
        app.log(
            "downloads",
            &format!(
                "{} kept in a format this player cannot read, fetched again as MP3: {}{}",
                replacements.len(),
                names.join(", "),
                if replacements.len() > 3 { "…" } else { "" }
            ),
        );
        app.downloads.lock().unwrap().mark_pending(replacements);
    }

    /// Takes back audio the catalog lost track of (`untracked_media`): each file says which
    /// song it is, so the server is asked for that song. One it no longer has loses its
    /// file; a lookup that fails any other way (offline, the server down) leaves every
    /// remaining file for next time, so nothing is deleted on a bad network. Before the
    /// syncs, so a lost catalog's playlists are joined again rather than downloaded a second
    /// time. (Swift: `DownloadCenter.readoptUntracked`.)
    pub async fn readopt_untracked(app: &Arc<App>) {
        let untracked = app.downloads.lock().unwrap().untracked_media();
        if untracked.is_empty() {
            return;
        }
        let client = app.tasks_client();
        let (mut adopted, mut removed) = (0usize, 0usize);
        for (song_id, file) in &untracked {
            match client.song(song_id).await {
                Ok(song) => {
                    app.downloads.lock().unwrap().adopt(&song, file);
                    adopted += 1;
                }
                Err(music_core::subsonic::ClientError::Rejected(_)) => {
                    // A test copy deletes nothing.
                    if !app.is_test_copy() {
                        let _ = std::fs::remove_file(file);
                    }
                    removed += 1;
                }
                Err(_) => break,
            }
        }
        app.log(
            "downloads",
            &format!(
                "found {} untracked files: re-adopted {adopted}, removed {removed}",
                untracked.len()
            ),
        );
        if adopted > 0 || removed > 0 {
            app.emit(Event::Downloads);
        }
    }

    pub fn remove(app: &App, song_ids: &[String]) {
        {
            let mut state = app.downloads_center.state.lock().unwrap();
            for id in song_ids {
                state.progress.remove(id);
            }
        }
        app.downloads.lock().unwrap().remove(song_ids);
        app.downloads_center.refresh_copies(app);
        app.emit(Event::Downloads);
    }

    pub fn remove_group(app: &App, group_id: &str, song_ids: Option<&HashSet<String>>) {
        let removed = app.downloads.lock().unwrap().leave(group_id, song_ids);
        {
            let mut state = app.downloads_center.state.lock().unwrap();
            if let Some(asked) = state.asking.get(group_id).cloned() {
                let leaving: HashSet<String> = match song_ids {
                    Some(ids) => asked.intersection(ids).cloned().collect(),
                    None => asked.clone(),
                };
                let rest: HashSet<String> = asked.difference(&leaving).cloned().collect();
                if rest.is_empty() {
                    state.asking.remove(group_id);
                } else {
                    state.asking.insert(group_id.to_string(), rest);
                }
                for id in leaving {
                    state.progress.remove(&id);
                }
            }
            for id in &removed {
                state.progress.remove(id);
            }
        }
        app.downloads_center.refresh_copies(app);
        app.emit(Event::Downloads);
    }

    pub fn remove_all(app: &App) {
        app.downloads_center.state.lock().unwrap().progress.clear();
        app.downloads.lock().unwrap().remove_all();
        app.sonic.downloads_analyses(app).forget_all();
        app.downloads_center.refresh_copies(app);
        app.emit(Event::Downloads);
    }

    /// Removes a Downloads-screen folder: its album's or playlist's download when it has
    /// one, so songs other downloads share stay; otherwise -- songs downloaded one at a
    /// time with no album id to file them by -- `song_ids`, the songs only it shows.
    /// (Swift: `DownloadCenter.removeFolder(key:otherwise:)`.)
    pub fn remove_folder(app: &App, key: &str, song_ids: &[String]) {
        let filed = {
            let mut store = app.downloads.lock().unwrap();
            !store.catalog().song_ids_downloaded_as(key).is_empty()
        };
        if filed {
            Self::remove_group(app, key, None);
        } else {
            Self::remove(app, song_ids);
        }
    }
}

enum Failure {
    Interrupted(String),
    Failed(String),
    Withdrawn,
}

/// A copy in a format the player cannot read, which `request` now fetches as MP3.
fn unreadable(entry: &Entry) -> bool {
    crate::controller::needs_transcode(entry.song.suffix.as_deref()) && !entry.filename.ends_with(".mp3")
}

fn size_text(bytes: i64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{} KB", (bytes / 1000).max(1))
    }
}

/// Fetches a song to its `.part` file and moves it into place. The size of what arrived.
async fn fetch_file(app: &Arc<App>, entry: &Entry, url: &str) -> Result<i64, Failure> {
    use tokio::io::AsyncWriteExt;
    let id = entry.song.id.clone();
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        // A read that stalls this long is a stalled download: asked for again.
        .read_timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| Failure::Failed(e.to_string()))?;
    let answer = client
        .get(url)
        .send()
        .await
        .map_err(|e| Failure::Interrupted(e.to_string()))?;
    let status = answer.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(Failure::Failed(format!("HTTP {status}")));
    }
    let kind = answer
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_string();
    if kind.contains("json") || kind.contains("xml") {
        return Err(Failure::Failed("the server sent an error, not audio".into()));
    }
    let total = answer.content_length().unwrap_or(0);
    let destination = entry.path(&app.paths);
    let part = destination.with_extension(format!(
        "{}.part",
        destination.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    let _ = tokio::fs::create_dir_all(&app.paths.media).await;
    let mut file = tokio::fs::File::create(&part)
        .await
        .map_err(|e| Failure::Failed(format!("couldn't keep the file: {e}")))?;
    let mut answer = answer;
    let mut written: u64 = 0;
    loop {
        if !app.downloads_center.state.lock().unwrap().progress.contains_key(&id) {
            drop(file);
            let _ = tokio::fs::remove_file(&part).await;
            return Err(Failure::Withdrawn);
        }
        match answer.chunk().await {
            Ok(Some(chunk)) => {
                file.write_all(&chunk)
                    .await
                    .map_err(|e| Failure::Failed(format!("couldn't keep the file: {e}")))?;
                written += chunk.len() as u64;
                if total > 0 {
                    app.downloads_center.progressed(app, &id, written as f64 / total as f64);
                }
            }
            Ok(None) => break,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return Err(Failure::Interrupted(e.to_string()));
            }
        }
    }
    file.flush().await.map_err(|e| Failure::Failed(e.to_string()))?;
    drop(file);
    if music_core::download_catalog::DownloadCatalogStore::is_error_body(&part) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(Failure::Failed("the server sent an error, not audio".into()));
    }
    let _ = tokio::fs::remove_file(&destination).await;
    tokio::fs::rename(&part, &destination)
        .await
        .map_err(|e| Failure::Failed(format!("couldn't keep the file: {e}")))?;
    Ok(written as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(suffix: &str, filename: &str) -> Entry {
        Entry {
            song: Song {
                id: "s1".into(),
                suffix: Some(suffix.into()),
                ..Default::default()
            },
            filename: filename.into(),
            byte_count: 1,
            added_at: SwiftDate::now(),
            group_id: None,
            group_name: None,
            quality_raw: Some("original".into()),
            memberships_stored: None,
        }
    }

    #[test]
    fn a_copy_kept_in_a_format_the_player_cannot_read_is_replaced() {
        assert!(unreadable(&entry("opus", "s1.opus")));
        assert!(unreadable(&entry("wma", "s1.wma")));
        assert!(!unreadable(&entry("opus", "s1.mp3")));
        assert!(!unreadable(&entry("flac", "s1.flac")));
    }
}
