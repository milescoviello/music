//! The playlists: fetched and kept, made, added to, taken from, reordered, renamed, deleted;
//! and how the Library shows them -- pinned first, then in the chosen order.
//! (Swift: `PlaylistStore`, `PlaylistArrangement`, `PlaylistMembership`.)

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use music_core::cache::CacheKey;
use music_core::models::{Playlist, PlaylistDetail, Song};
use music_core::subsonic::SubsonicClient;

use crate::app::{App, Event};
use crate::models::recording_key;

mod library;

// MARK: Membership

/// The songs not already in `entries`, by id or by recording, each once.
pub fn missing(songs: &[Song], entries: &[Song]) -> Vec<Song> {
    let mut ids: HashSet<String> = entries.iter().map(|s| s.id.clone()).collect();
    let mut recordings: HashSet<String> = entries.iter().map(recording_key).collect();
    songs
        .iter()
        .filter(|s| ids.insert(s.id.clone()) && recordings.insert(recording_key(s)))
        .cloned()
        .collect()
}

/// How many of the songs a playlist has already, for the picker.
pub struct Membership {
    pub present: usize,
    pub total: usize,
}

impl Membership {
    pub fn of(songs: &[Song], entries: &[Song]) -> Membership {
        let asked = missing(songs, &[]);
        let total = asked.len();
        Membership {
            present: total - missing(&asked, entries).len(),
            total,
        }
    }

    pub fn has_all(&self) -> bool {
        self.total > 0 && self.present == self.total
    }

    pub fn summary(&self) -> Option<String> {
        if self.present == 0 {
            return None;
        }
        Some(if self.total == 1 {
            "Already added".into()
        } else if self.present == self.total {
            format!("All {} already added", self.total)
        } else {
            format!("{} of {} already added", self.present, self.total)
        })
    }
}

// MARK: Arrangement

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Custom,
    Name,
    RecentlyChanged,
    MostSongs,
    Longest,
}

impl Sort {
    pub const ALL: [Sort; 5] = [
        Sort::Custom,
        Sort::Name,
        Sort::RecentlyChanged,
        Sort::MostSongs,
        Sort::Longest,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Sort::Custom => "custom",
            Sort::Name => "name",
            Sort::RecentlyChanged => "recentlyChanged",
            Sort::MostSongs => "mostSongs",
            Sort::Longest => "longest",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|s| s.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Sort::Custom => "My Order",
            Sort::Name => "Name",
            Sort::RecentlyChanged => "Recently Changed",
            Sort::MostSongs => "Most Songs",
            Sort::Longest => "Longest",
        }
    }
}

const PINNED: &str = "playlists.pinned";
const CUSTOM: &str = "playlists.custom";
const SORT: &str = "playlists.sort";
const PICKER: &str = "playlists.picker";

fn by_name(a: &Playlist, b: &Playlist) -> std::cmp::Ordering {
    music_core::genre::standard_compare(&a.name.to_lowercase(), &b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id))
}

/// The ids reordered as a list move: `from` taken out and put before `to`.
pub fn moved(ids: &[String], from: usize, to: usize) -> Vec<String> {
    if from >= ids.len() {
        return ids.to_vec();
    }
    let mut rest: Vec<String> = ids.to_vec();
    let item = rest.remove(from);
    let at = if from < to { to - 1 } else { to };
    rest.insert(at.min(rest.len()), item);
    rest
}

pub struct Arranged {
    pub pinned: Vec<Playlist>,
    pub rest: Vec<Playlist>,
}

impl App {
    pub fn playlist_sort(&self) -> Sort {
        self.settings
            .string(SORT)
            .and_then(|s| Sort::from_raw(&s))
            .unwrap_or(Sort::Name)
    }

    pub fn set_playlist_sort(&self, sort: Sort) {
        self.settings.set(SORT, sort.raw().to_string());
        self.emit(Event::Playlists);
    }

    pub fn pinned_playlists(&self) -> Vec<String> {
        self.settings.strings(PINNED).unwrap_or_default()
    }

    pub fn is_pinned(&self, playlist: &Playlist) -> bool {
        self.pinned_playlists().contains(&playlist.id)
    }

    pub fn toggle_pin(&self, playlist: &Playlist) {
        let mut pinned = self.pinned_playlists();
        match pinned.iter().position(|id| *id == playlist.id) {
            Some(i) => {
                pinned.remove(i);
            }
            None => pinned.push(playlist.id.clone()),
        }
        self.settings.set_strings(PINNED, &pinned);
        self.emit(Event::Playlists);
    }

    pub fn arranged(&self, playlists: &[Playlist]) -> Arranged {
        arrange(
            playlists,
            &self.pinned_playlists(),
            &self.settings.strings(CUSTOM).unwrap_or_default(),
            self.playlist_sort(),
        )
    }

    pub fn move_pinned(&self, from: usize, to: usize, shown: &[Playlist]) {
        let ids: Vec<String> = shown.iter().map(|p| p.id.clone()).collect();
        self.settings.set_strings(PINNED, &moved(&ids, from, to));
        self.emit(Event::Playlists);
    }

    /// Moving one by hand makes the order their own: My Order in the sort menu.
    pub fn move_rest(&self, from: usize, to: usize, shown: &[Playlist]) {
        let ids: Vec<String> = shown.iter().map(|p| p.id.clone()).collect();
        self.settings.set_strings(CUSTOM, &moved(&ids, from, to));
        if self.playlist_sort() != Sort::Custom {
            self.settings.set(SORT, Sort::Custom.raw().to_string());
        }
        self.emit(Event::Playlists);
    }

    pub fn move_picker(&self, from: usize, to: usize, shown: &[Playlist]) {
        let ids: Vec<String> = shown.iter().map(|p| p.id.clone()).collect();
        self.settings.set_strings(PICKER, &moved(&ids, from, to));
    }

    /// The Add to Playlist picker's order: its own, if moved by hand, else the Library's.
    pub fn for_picker(&self, playlists: &[Playlist]) -> Vec<Playlist> {
        let tab = self.arranged(playlists);
        let base: Vec<Playlist> = tab.pinned.into_iter().chain(tab.rest).collect();
        let picker = self.settings.strings(PICKER).unwrap_or_default();
        if picker.is_empty() {
            return base;
        }
        let place: HashMap<&str, usize> = picker
            .iter()
            .enumerate()
            .rev()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut known: Vec<Playlist> = base
            .iter()
            .filter(|p| place.contains_key(p.id.as_str()))
            .cloned()
            .collect();
        known.sort_by_key(|p| place[p.id.as_str()]);
        known.extend(base.into_iter().filter(|p| !place.contains_key(p.id.as_str())));
        known
    }
}

pub fn arrange(playlists: &[Playlist], pinned: &[String], custom: &[String], sort: Sort) -> Arranged {
    let by_id: HashMap<&str, &Playlist> = playlists.iter().rev().map(|p| (p.id.as_str(), p)).collect();
    let pinned_shown: Vec<Playlist> = pinned
        .iter()
        .filter_map(|id| by_id.get(id.as_str()).map(|p| (*p).clone()))
        .collect();
    let pinned_ids: HashSet<&str> = pinned_shown.iter().map(|p| p.id.as_str()).collect();
    let rest: Vec<Playlist> = playlists
        .iter()
        .filter(|p| !pinned_ids.contains(p.id.as_str()))
        .cloned()
        .collect();
    let rest = ordered(rest, custom, sort);
    Arranged {
        pinned: pinned_shown,
        rest,
    }
}

fn ordered(mut playlists: Vec<Playlist>, custom: &[String], sort: Sort) -> Vec<Playlist> {
    match sort {
        Sort::Name => playlists.sort_by(by_name),
        Sort::Custom => {
            let place: HashMap<&str, usize> = custom
                .iter()
                .enumerate()
                .rev()
                .map(|(i, id)| (id.as_str(), i))
                .collect();
            let mut known: Vec<Playlist> = playlists
                .iter()
                .filter(|p| place.contains_key(p.id.as_str()))
                .cloned()
                .collect();
            known.sort_by_key(|p| place[p.id.as_str()]);
            let mut new: Vec<Playlist> = playlists
                .into_iter()
                .filter(|p| !place.contains_key(p.id.as_str()))
                .collect();
            new.sort_by(by_name);
            known.extend(new);
            return known;
        }
        Sort::RecentlyChanged => playlists.sort_by(|a, b| {
            b.changed
                .as_deref()
                .unwrap_or("")
                .cmp(a.changed.as_deref().unwrap_or(""))
                .then_with(|| by_name(a, b))
        }),
        Sort::MostSongs => playlists.sort_by(|a, b| {
            b.song_count
                .unwrap_or(0)
                .cmp(&a.song_count.unwrap_or(0))
                .then_with(|| by_name(a, b))
        }),
        Sort::Longest => playlists.sort_by(|a, b| {
            b.duration
                .unwrap_or(0)
                .cmp(&a.duration.unwrap_or(0))
                .then_with(|| by_name(a, b))
        }),
    }
    playlists
}

// MARK: Offline (Swift: `OfflinePlaylists`)

impl App {
    /// A playlist's songs: the server's, or the saved copy when it does not answer (and then
    /// `true`, saved).
    pub async fn playlist(self: &Arc<Self>, id: &str) -> (Option<PlaylistDetail>, bool) {
        let key = CacheKey::playlist(id);
        if *self.network.read().unwrap() == crate::context::Network::Offline {
            return (self.cache.load(&key), true);
        }
        let client = api(self);
        let fetch = {
            let id = id.to_string();
            move || {
                let client = client.clone_for_tasks();
                let id = id.clone();
                async move { client.playlist_detail(&id).await.map_err(|e| e.message()) }
            }
        };
        if self.is_server_silent()
            && let Some(saved) = self.cache.load::<PlaylistDetail>(&key)
        {
            let app = self.clone();
            self.runtime.spawn(async move {
                let _ = app.cache.value(&key, fetch).await;
            });
            return (Some(saved), true);
        }
        let (value, stale) = self.cache.value(&key, fetch).await;
        (value, stale)
    }

    /// What Play and Shuffle on a playlist start with: every song when the server answered,
    /// and only the songs on this device when it didn't.
    pub async fn playlist_songs_to_play(self: &Arc<Self>, id: &str) -> Vec<Song> {
        let (detail, saved) = self.playlist(id).await;
        let Some(songs) = detail.and_then(|d| d.entry) else {
            return Vec::new();
        };
        if saved { self.playable_here(songs) } else { songs }
    }

    /// The songs with a copy on this device, downloaded or cached, in their order; all of
    /// them when none is here, so a tap still starts something and says why it can't play.
    pub fn playable_here(&self, songs: Vec<Song>) -> Vec<Song> {
        let here: Vec<Song> = songs
            .iter()
            .filter(|s| {
                self.downloads_center.local_path(self, s).is_some() || self.stream_cache.any_file(&s.id).is_some()
            })
            .cloned()
            .collect();
        if here.is_empty() { songs } else { here }
    }
}

// MARK: The store

#[derive(Default)]
pub struct PlaylistStore {
    playlists: Mutex<Vec<Playlist>>,
    loading: std::sync::atomic::AtomicBool,
    loaded_at: Mutex<Option<std::time::Instant>>,
    /// The last thing to tell the user ("Added to …"), for a toast.
    pub last_message: Mutex<Option<String>>,
    editing: tokio::sync::Mutex<()>,
    /// Ids of the playlists `shown` keeps, worked out from their songs (`cut`); None for
    /// every library.
    held: Mutex<Option<HashSet<String>>>,
    /// Each playlist's answer for the chosen library, as of its change stamp and length: a
    /// list loaded again reads only what changed.
    held_as_of: Mutex<HeldAsOf>,
    cut_generation: std::sync::atomic::AtomicU64,
    awaiting_library: std::sync::atomic::AtomicBool,
}

type HeldAsOf = HashMap<String, (Option<String>, Option<i64>, bool)>;

fn api(app: &App) -> SubsonicClient {
    let client = app.client.read().unwrap();
    client.clone_for_tasks()
}

fn naming(names: &[String]) -> String {
    match names.len() {
        1 => format!("“{}”", names[0]),
        2 => format!("“{}” and “{}”", names[0], names[1]),
        n => format!("{n} playlists"),
    }
}

enum Outcome {
    Added(usize, usize),
    AlreadyThere,
    Failed,
    Queued,
}

impl PlaylistStore {
    pub fn playlists(&self) -> Vec<Playlist> {
        self.playlists.lock().unwrap().clone()
    }

    pub fn writable(&self) -> Vec<Playlist> {
        self.playlists()
            .into_iter()
            .filter(|p| p.readonly != Some(true))
            .collect()
    }

    pub fn is_loading(&self) -> bool {
        self.loading.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn say(&self, app: &App, message: String) {
        *self.last_message.lock().unwrap() = Some(message);
        app.emit(Event::PlaylistMessage);
    }

    pub fn take_message(&self) -> Option<String> {
        self.last_message.lock().unwrap().take()
    }

    fn adopt(&self, app: &App, mut playlists: Vec<Playlist>) {
        playlists.sort_by_key(|a| a.name.to_lowercase());
        *self.playlists.lock().unwrap() = playlists.clone();
        app.set_playlists(playlists);
    }

    /// The saved list at once, then the server's.
    pub async fn load(&self, app: &Arc<App>) {
        self.loading.store(true, std::sync::atomic::Ordering::SeqCst);
        *self.loaded_at.lock().unwrap() = Some(std::time::Instant::now());
        app.emit(Event::Playlists);
        if self.playlists.lock().unwrap().is_empty()
            && let Some(saved) = app.cache.load::<Vec<Playlist>>(CacheKey::PLAYLISTS)
        {
            self.adopt(app, saved);
        }
        let client = api(app);
        let fetched = app
            .cached::<Vec<Playlist>, _, _>(CacheKey::PLAYLISTS, move || {
                let client = client.clone_for_tasks();
                async move { client.playlists().await.map_err(|e| e.message()) }
            })
            .await;
        if let Some(fetched) = fetched {
            self.adopt(app, fetched);
        }
        self.loading.store(false, std::sync::atomic::Ordering::SeqCst);
        app.emit(Event::Playlists);
        if !self.awaiting_library.load(std::sync::atomic::Ordering::SeqCst) {
            self.cut(app, app.history.filter(), false).await;
        }
    }

    pub async fn refresh_if_stale(&self, app: &Arc<App>, seconds: u64) {
        if self.is_loading() {
            return;
        }
        if self
            .loaded_at
            .lock()
            .unwrap()
            .is_some_and(|at| at.elapsed().as_secs() < seconds)
        {
            return;
        }
        self.load(app).await;
    }

    pub async fn create(&self, app: &Arc<App>, name: &str, songs: &[Song]) -> Option<Playlist> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
        let created = api(app).create_playlist(name, &ids).await.ok();
        self.load(app).await;
        self.say(
            app,
            match (&created, songs.len()) {
                (None, _) => "Could not create the playlist".into(),
                (Some(_), 0) => format!("Created “{name}”"),
                (Some(_), 1) => format!("Created “{name}” with 1 song"),
                (Some(_), n) => format!("Created “{name}” with {n} songs"),
            },
        );
        created
    }

    /// The playlist's saved copy (for adding or removing while the server is away).
    fn saved(&self, app: &App, id: &str) -> Option<PlaylistDetail> {
        app.cache.load::<PlaylistDetail>(&CacheKey::playlist(id))
    }

    async fn insert(&self, app: &Arc<App>, songs: &[Song], playlist: &Playlist) -> Outcome {
        if app.is_server_unreachable() {
            return self.queue_adding(app, songs, playlist);
        }
        let client = api(app);
        let present = match client.playlist_detail(&playlist.id).await {
            Ok(d) => d.entry.unwrap_or_default(),
            Err(e) if e.is_transport() => return self.queue_adding(app, songs, playlist),
            Err(_) => Vec::new(),
        };
        let adding = missing(songs, &present);
        if adding.is_empty() {
            return Outcome::AlreadyThere;
        }
        let ids: Vec<String> = adding.iter().map(|s| s.id.clone()).collect();
        match client.add_to_playlist(&playlist.id, &ids).await {
            Ok(()) => {
                // A downloaded playlist's download follows: the new songs come down too.
                crate::playlist_sync::PlaylistSync::sync_soon(app, 3);
                Outcome::Added(adding.len(), songs.len() - adding.len())
            }
            Err(e) if e.is_transport() => self.queue_adding(app, &adding, playlist),
            Err(_) => Outcome::Failed,
        }
    }

    fn queue_adding(&self, app: &App, songs: &[Song], playlist: &Playlist) -> Outcome {
        let saved = self.saved(app, &playlist.id);
        let adding = missing(songs, saved.as_ref().and_then(|s| s.entry.as_deref()).unwrap_or(&[]));
        if adding.is_empty() {
            return Outcome::AlreadyThere;
        }
        let ids: Vec<String> = adding.iter().map(|s| s.id.clone()).collect();
        app.outbox.enqueue_playlist_add(&ids, &playlist.id);
        if let Some(mut saved) = saved {
            let mut entries = saved.entry.take().unwrap_or_default();
            entries.extend(adding);
            saved.song_count = Some(entries.len() as i64);
            saved.entry = Some(entries);
            app.cache.store(&saved, &CacheKey::playlist(&playlist.id));
        }
        Outcome::Queued
    }

    pub async fn add(&self, app: &Arc<App>, songs: &[Song], chosen: &[Playlist]) {
        if songs.is_empty() || chosen.is_empty() {
            return;
        }
        if chosen.len() == 1 {
            let playlist = &chosen[0];
            let outcome = self.insert(app, songs, playlist).await;
            let added = matches!(outcome, Outcome::Added(..));
            let message = match outcome {
                Outcome::AlreadyThere if songs.len() == 1 => {
                    format!("Already in “{}”", playlist.name)
                }
                Outcome::AlreadyThere => format!("All {} songs are already in “{}”", songs.len(), playlist.name),
                Outcome::Added(count, skipped) => {
                    let text = if count == 1 {
                        format!("Added to “{}”", playlist.name)
                    } else {
                        format!("Added {count} songs to “{}”", playlist.name)
                    };
                    if skipped == 0 {
                        text
                    } else {
                        format!("{text} · {skipped} already there")
                    }
                }
                Outcome::Failed => format!("Could not add to “{}”", playlist.name),
                Outcome::Queued => format!("Adding to “{}” once the server answers", playlist.name),
            };
            self.say(app, message);
            if added {
                self.load(app).await;
            }
            return;
        }
        let (mut added, mut failed, mut queued) = (Vec::new(), Vec::new(), Vec::new());
        for playlist in chosen {
            match self.insert(app, songs, playlist).await {
                Outcome::Added(..) => added.push(playlist.name.clone()),
                Outcome::AlreadyThere => {}
                Outcome::Failed => failed.push(playlist.name.clone()),
                Outcome::Queued => queued.push(playlist.name.clone()),
            }
        }
        let mut parts = Vec::new();
        if !added.is_empty() {
            parts.push(format!("Added to {}", naming(&added)));
        }
        if !queued.is_empty() {
            parts.push(format!("Adding to {} once the server answers", naming(&queued)));
        }
        if !failed.is_empty() {
            parts.push(format!("Could not add to {}", naming(&failed)));
        }
        self.say(
            app,
            if parts.is_empty() {
                "Already in all of them".into()
            } else {
                parts.join(" · ")
            },
        );
        if !added.is_empty() {
            self.load(app).await;
        }
    }

    fn nearest(id: &str, index: usize, ids: &[String]) -> Option<usize> {
        ids.iter()
            .enumerate()
            .filter(|(_, x)| *x == id)
            .map(|(i, _)| i)
            .min_by_key(|i| (*i as i64 - index as i64).abs())
    }

    /// Takes the song shown at `index` off the playlist (the copy nearest there, when it is
    /// listed twice). Edits run one at a time.
    pub async fn remove(&self, app: &Arc<App>, song: &Song, index: usize, playlist_id: &str) -> bool {
        let _one = self.editing.lock().await;
        if app.is_server_unreachable() {
            return self.queue_removing(app, song, index, playlist_id);
        }
        let client = api(app);
        let ids: Vec<String> = match client.playlist_detail(playlist_id).await {
            Ok(d) => d.entry.unwrap_or_default().into_iter().map(|s| s.id).collect(),
            Err(e) if e.is_transport() => {
                return self.queue_removing(app, song, index, playlist_id);
            }
            Err(_) => {
                self.say(app, "Could not remove that track".into());
                return false;
            }
        };
        let Some(position) = Self::nearest(&song.id, index, &ids) else {
            return true;
        };
        match client.remove_from_playlist(playlist_id, &[position as i64]).await {
            Ok(()) => {
                // And its download: the song leaves it, deleted unless something else has it.
                crate::playlist_sync::PlaylistSync::sync_soon(app, 3);
                true
            }
            Err(e) if e.is_transport() => self.queue_removing(app, song, index, playlist_id),
            Err(_) => {
                self.say(app, "Could not remove that track".into());
                false
            }
        }
    }

    fn queue_removing(&self, app: &App, song: &Song, index: usize, playlist_id: &str) -> bool {
        app.outbox.enqueue_playlist_remove(&song.id, index as i64, playlist_id);
        if let Some(mut saved) = self.saved(app, playlist_id) {
            let mut entries = saved.entry.take().unwrap_or_default();
            let ids: Vec<String> = entries.iter().map(|s| s.id.clone()).collect();
            if let Some(position) = Self::nearest(&song.id, index, &ids) {
                entries.remove(position);
            }
            saved.song_count = Some(entries.len() as i64);
            saved.entry = Some(entries);
            app.cache.store(&saved, &CacheKey::playlist(playlist_id));
        }
        self.say(app, "Taking it off once the server answers".into());
        true
    }

    /// Moves the song shown at `index` to before `anchor` (or to the end), through
    /// Navidrome's own API: Subsonic can only replace a playlist whole.
    pub async fn move_song(
        &self,
        app: &Arc<App>,
        song: &Song,
        index: usize,
        anchor: Option<(&Song, usize)>,
        playlist_id: &str,
    ) {
        let _one = self.editing.lock().await;
        let client = api(app);
        let Ok(detail) = client.playlist_detail(playlist_id).await else {
            return;
        };
        let ids: Vec<String> = detail.entry.unwrap_or_default().into_iter().map(|s| s.id).collect();
        let Some(position) = Self::nearest(&song.id, index, &ids) else {
            return;
        };
        let target = match anchor {
            Some((a, i)) => match Self::nearest(&a.id, i, &ids) {
                Some(t) => t,
                None => return,
            },
            None => ids.len(),
        };
        if target == position || target == position + 1 {
            return;
        }
        match app
            .native
            .move_playlist_track(playlist_id, position + 1, target + 1)
            .await
        {
            // The downloaded copy's order follows.
            Ok(_) => crate::playlist_sync::PlaylistSync::sync_soon(app, 3),
            Err(e) => app.log("playlist", &format!("reorder failed: {}", e.message())),
        }
    }

    pub async fn rename(&self, app: &Arc<App>, playlist: &Playlist, name: &str, comment: Option<&str>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        match api(app).rename_playlist(&playlist.id, name, comment).await {
            Ok(()) => self.load(app).await,
            Err(_) => self.say(app, format!("Could not rename “{}”", playlist.name)),
        }
    }

    pub async fn delete(&self, app: &Arc<App>, playlist: &Playlist) {
        match api(app).delete_playlist(&playlist.id).await {
            Ok(()) => {
                self.say(app, format!("Deleted “{}”", playlist.name));
                self.load(app).await;
            }
            Err(_) => self.say(app, format!("Could not delete “{}”", playlist.name)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, name: &str, count: i64) -> Playlist {
        serde_json::from_value(serde_json::json!({"id": id, "name": name, "songCount": count})).unwrap()
    }

    #[test]
    fn pinned_first_then_the_order_chosen() {
        let all = vec![
            p("a", "Zed", 1),
            p("b", "alpha", 9),
            p("c", "Mid 10", 3),
            p("d", "Mid 2", 3),
        ];
        let by_name = arrange(&all, &["c".into()], &[], Sort::Name);
        assert_eq!(by_name.pinned.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["c"]);
        assert_eq!(
            by_name.rest.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
            ["b", "d", "a"]
        );
        let custom = arrange(&all, &[], &["a".into(), "b".into()], Sort::Custom);
        assert_eq!(
            custom.rest.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
            ["a", "b", "d", "c"],
            "new ones by name, numbers by value"
        );
        let most = arrange(&all, &[], &[], Sort::MostSongs);
        assert_eq!(most.rest[0].id, "b");
        assert_eq!(moved(&["a".into(), "b".into(), "c".into()], 0, 2), ["b", "a", "c"]);
    }
}
