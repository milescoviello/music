//! The downloads as the Downloads page shows them: albums and playlists, each with what has
//! arrived and what is on the way, and every downloaded song for searching offline.
//! (Swift: `DownloadFolders`, `DownloadFolderStore`.)

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use unicode_normalization::UnicodeNormalization;

use music_core::cache::CacheKey;
use music_core::download_catalog::{DownloadCatalog, Entry, SwiftDate};
use music_core::models::{PlaylistDetail, Song};
use music_core::search::SearchRanking;

use crate::app::App;
use crate::library_filter::LibraryFilter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Album,
    Playlist,
}

impl Kind {
    pub fn raw(self) -> &'static str {
        match self {
            Kind::Album => "album",
            Kind::Playlist => "playlist",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    AddedAt,
    Name,
}

impl Sort {
    pub fn raw(self) -> &'static str {
        match self {
            Sort::AddedAt => "addedAt",
            Sort::Name => "name",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Sort::AddedAt => "Date Added",
            Sort::Name => "Name",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub id: String,
    pub kind: Kind,
    pub key: String,
    pub name: String,
    pub artist: Option<String>,
    pub cover_art: Option<String>,
    pub songs: Vec<Song>,
    pub waiting: Vec<Song>,
    pub byte_count: i64,
    pub duration: i64,
    pub added_at: SwiftDate,
    sort_key: String,
    search_key: String,
}

impl Folder {
    pub fn track_count(&self) -> usize {
        self.songs.len() + self.waiting.len()
    }

    pub fn is_downloading(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub fn fraction_done(&self) -> f64 {
        if self.track_count() == 0 {
            1.0
        } else {
            self.songs.len() as f64 / self.track_count() as f64
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub albums: Vec<Folder>,
    pub playlists: Vec<Folder>,
    pub songs: Vec<Song>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.albums.is_empty() && self.playlists.is_empty() && self.songs.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct DownloadFolders {
    pub albums: Vec<Folder>,
    pub playlists: Vec<Folder>,
    pub songs: Vec<Song>,
    pub total_bytes: i64,
    pub total_duration: i64,
    song_keys: Vec<String>,
    by_id: HashMap<String, Folder>,
    memberships: HashMap<String, usize>,
}

/// Case and accents folded, as Foundation's `folding(.caseInsensitive, .diacriticInsensitive)`.
pub fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(|c| c.to_lowercase())
        .collect::<String>()
        .nfc()
        .collect()
}

/// The catalog cut to the songs `filter`'s library holds; the whole of it with none.
pub fn within(catalog: &DownloadCatalog, filter: Option<&LibraryFilter>) -> DownloadCatalog {
    let Some(filter) = filter else {
        return catalog.clone();
    };
    let held = |entries: &std::collections::BTreeMap<String, Entry>| {
        entries
            .iter()
            .filter(|(_, e)| filter.holds_song(&e.song))
            .map(|(id, e)| (id.clone(), e.clone()))
            .collect()
    };
    DownloadCatalog {
        version: catalog.version,
        entries: held(&catalog.entries),
        pending: held(&catalog.pending),
    }
}

pub fn album_key(song: &Song) -> String {
    song.album_id
        .clone()
        .unwrap_or_else(|| format!("album-{}", song.album.clone().unwrap_or_else(|| song.id.clone())))
}

fn playing_order(a: &Song, b: &Song) -> std::cmp::Ordering {
    a.album_order()
        .cmp(&b.album_order())
        .then_with(|| (a.title.as_str(), a.id.as_str()).cmp(&(b.title.as_str(), b.id.as_str())))
}

fn album_artist(songs: &[Song]) -> Option<String> {
    if let Some(a) = songs
        .iter()
        .find_map(|s| s.album_artists.as_ref().and_then(|a| a.first()).map(|a| a.name.clone()))
    {
        return Some(a);
    }
    let artists: HashSet<&str> = songs.iter().filter_map(|s| s.artist.as_deref()).collect();
    if artists.len() > 1 {
        return Some("Various Artists".into());
    }
    artists.into_iter().next().map(String::from)
}

#[derive(Clone)]
struct Item {
    entry: Entry,
    done: bool,
}

impl DownloadFolders {
    pub fn is_empty(&self) -> bool {
        self.albums.is_empty() && self.playlists.is_empty()
    }

    pub fn new(catalog: &DownloadCatalog, playlist_orders: &HashMap<String, Vec<String>>) -> DownloadFolders {
        let mut items: HashMap<String, Item> = HashMap::new();
        for e in catalog.pending.values() {
            items.insert(
                e.song.id.clone(),
                Item {
                    entry: e.clone(),
                    done: false,
                },
            );
        }
        for e in catalog.entries.values() {
            items.insert(
                e.song.id.clone(),
                Item {
                    entry: e.clone(),
                    done: true,
                },
            );
        }
        let mut album_groups: HashSet<String> = HashSet::new();
        for item in items.values() {
            for m in item.entry.memberships() {
                if Some(&m.id) == item.entry.song.album_id.as_ref() {
                    album_groups.insert(m.id);
                }
            }
        }
        let mut by_album: HashMap<String, Vec<Item>> = HashMap::new();
        let mut albums_asked: HashMap<String, Vec<Item>> = HashMap::new();
        let mut playlists_asked: HashMap<String, Vec<Item>> = HashMap::new();
        let mut playlist_names: HashMap<String, String> = HashMap::new();
        for item in items.values() {
            by_album
                .entry(album_key(&item.entry.song))
                .or_default()
                .push(item.clone());
            for m in item.entry.memberships() {
                if m.is_own() {
                    albums_asked
                        .entry(album_key(&item.entry.song))
                        .or_default()
                        .push(item.clone());
                } else if album_groups.contains(&m.id) {
                    albums_asked.entry(m.id.clone()).or_default().push(item.clone());
                } else {
                    playlists_asked.entry(m.id.clone()).or_default().push(item.clone());
                    if let Some(name) = m.name.clone() {
                        playlist_names.entry(m.id.clone()).or_insert(name);
                    }
                }
            }
        }
        let split = |members: &[Item]| -> (Vec<Song>, Vec<Song>, i64, i64) {
            let (mut songs, mut waiting, mut bytes, mut duration) = (Vec::new(), Vec::new(), 0, 0);
            for item in members {
                if item.done {
                    songs.push(item.entry.song.clone());
                    bytes += item.entry.byte_count;
                    duration += item.entry.song.duration.unwrap_or(0);
                } else {
                    waiting.push(item.entry.song.clone());
                }
            }
            (songs, waiting, bytes, duration)
        };
        let earliest = |asked: &[Item]| {
            asked
                .iter()
                .map(|i| i.entry.added_at)
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or(SwiftDate(f64::MIN))
        };
        let mut albums = Vec::new();
        for (key, asked) in &albums_asked {
            let mut seen = HashSet::new();
            let mut members: Vec<Item> = asked
                .iter()
                .chain(by_album.get(key).into_iter().flatten())
                .filter(|i| seen.insert(i.entry.song.id.clone()))
                .cloned()
                .collect();
            members.sort_by(|a, b| playing_order(&a.entry.song, &b.entry.song));
            let (songs, waiting, bytes, duration) = split(&members);
            let all: Vec<Song> = members.iter().map(|i| i.entry.song.clone()).collect();
            let name = all
                .iter()
                .find_map(|s| s.album.clone())
                .or_else(|| asked.iter().find_map(|i| i.entry.group_name.clone()))
                .unwrap_or_else(|| "Unknown Album".into());
            let artist = album_artist(&all);
            albums.push(Folder {
                id: format!("album:{key}"),
                kind: Kind::Album,
                key: key.clone(),
                sort_key: SearchRanking::normalised(&name),
                search_key: fold(&format!("{name} {}", artist.as_deref().unwrap_or(""))),
                name,
                artist,
                cover_art: all.iter().find_map(|s| s.cover_art.clone()),
                songs,
                waiting,
                byte_count: bytes,
                duration,
                added_at: earliest(asked),
            });
        }
        let mut playlists = Vec::new();
        for (key, asked) in &playlists_asked {
            let mut arrived = asked.clone();
            arrived.sort_by(|a, b| {
                a.entry
                    .added_at
                    .0
                    .partial_cmp(&b.entry.added_at.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.entry.song.id.cmp(&b.entry.song.id))
            });
            let mut seen = HashSet::new();
            let mut members: Vec<Item> = Vec::new();
            for id in playlist_orders.get(key).into_iter().flatten() {
                if let Some(item) = items.get(id)
                    && seen.insert(id.clone())
                {
                    members.push(item.clone());
                }
            }
            for item in arrived {
                if seen.insert(item.entry.song.id.clone()) {
                    members.push(item);
                }
            }
            let (songs, waiting, bytes, duration) = split(&members);
            let name = playlist_names.get(key).cloned().unwrap_or_else(|| {
                if key == "favourites" {
                    "Favourites".into()
                } else {
                    "Playlist".into()
                }
            });
            playlists.push(Folder {
                id: format!("playlist:{key}"),
                kind: Kind::Playlist,
                key: key.clone(),
                sort_key: SearchRanking::normalised(&name),
                search_key: fold(&name),
                name,
                artist: None,
                cover_art: members.iter().find_map(|i| i.entry.song.cover_art.clone()),
                songs,
                waiting,
                byte_count: bytes,
                duration,
                added_at: earliest(asked),
            });
        }
        let oldest_first = |a: &Folder, b: &Folder| {
            a.added_at
                .0
                .partial_cmp(&b.added_at.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        };
        albums.sort_by(oldest_first);
        playlists.sort_by(oldest_first);
        let mut out = DownloadFolders::default();
        for folder in albums.iter().chain(playlists.iter()) {
            out.by_id.insert(folder.id.clone(), folder.clone());
            for s in folder.songs.iter().chain(folder.waiting.iter()) {
                *out.memberships.entry(s.id.clone()).or_insert(0) += 1;
            }
        }
        let mut keyed: Vec<(Song, String, String, String)> = catalog
            .entries
            .values()
            .map(|e| {
                let s = &e.song;
                (
                    s.clone(),
                    SearchRanking::normalised(s.artist.as_deref().unwrap_or("")),
                    SearchRanking::normalised(s.album.as_deref().unwrap_or("")),
                    fold(&format!(
                        "{} {} {}",
                        s.title,
                        s.artist.as_deref().unwrap_or(""),
                        s.album.as_deref().unwrap_or("")
                    )),
                )
            })
            .collect();
        keyed.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| playing_order(&a.0, &b.0))
        });
        out.total_duration = keyed.iter().map(|k| k.0.duration.unwrap_or(0)).sum();
        out.song_keys = keyed.iter().map(|k| k.3.clone()).collect();
        out.songs = keyed.into_iter().map(|k| k.0).collect();
        out.total_bytes = catalog.total_bytes();
        out.albums = albums;
        out.playlists = playlists;
        out
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.by_id.get(id)
    }

    pub fn sorted(&self, folders: &[Folder], sort: Sort, ascending: bool) -> Vec<Folder> {
        match sort {
            Sort::AddedAt => {
                let mut v = folders.to_vec();
                if !ascending {
                    v.reverse();
                }
                v
            }
            Sort::Name => {
                let mut v = folders.to_vec();
                v.sort_by(|a, b| {
                    let order = music_core::genre::standard_compare(&a.sort_key, &b.sort_key);
                    if order == std::cmp::Ordering::Equal {
                        return a.id.cmp(&b.id);
                    }
                    if ascending { order } else { order.reverse() }
                });
                v
            }
        }
    }

    pub fn play_all(&self, sort: Sort, ascending: bool) -> Vec<Song> {
        let mut seen = HashSet::new();
        self.sorted(&self.albums, sort, ascending)
            .into_iter()
            .chain(self.sorted(&self.playlists, sort, ascending))
            .flat_map(|f| f.songs)
            .filter(|s| seen.insert(s.id.clone()))
            .collect()
    }

    pub fn search(&self, query: &str) -> SearchResults {
        let folded = fold(query);
        let words: Vec<&str> = folded.split_whitespace().collect();
        if words.is_empty() {
            return SearchResults::default();
        }
        let matches = |key: &str| words.iter().all(|w| key.contains(w));
        SearchResults {
            albums: self.albums.iter().filter(|f| matches(&f.search_key)).cloned().collect(),
            playlists: self
                .playlists
                .iter()
                .filter(|f| matches(&f.search_key))
                .cloned()
                .collect(),
            songs: self
                .songs
                .iter()
                .zip(&self.song_keys)
                .filter(|(_, k)| matches(k))
                .map(|(s, _)| s.clone())
                .collect(),
        }
    }

    /// The songs removing a folder takes away: those in no other folder.
    pub fn song_ids_to_remove(&self, folder: &Folder) -> Vec<String> {
        folder
            .songs
            .iter()
            .chain(folder.waiting.iter())
            .map(|s| s.id.clone())
            .filter(|id| self.memberships.get(id).copied().unwrap_or(0) <= 1)
            .collect()
    }
}

/// The folders, built when asked for and again after the catalog or the chosen library
/// changes; a playlist's own order from its saved copy.
#[derive(Default)]
pub struct DownloadFolderStore {
    folders: Mutex<Arc<DownloadFolders>>,
    /// The catalog's generation and the library filter's it was built for.
    built_for: Mutex<Option<(u64, u64)>>,
    orders: Mutex<HashMap<String, Vec<String>>>,
    looked_up: Mutex<HashSet<String>>,
}

impl DownloadFolderStore {
    /// The chosen library's downloads: a song from the other library is in none of them, and
    /// a playlist keeps the songs it has from this one.
    pub fn folders(&self, app: &App, generation: u64) -> Arc<DownloadFolders> {
        let built_for = (generation, app.history.filter_generation.load(Ordering::SeqCst));
        if *self.built_for.lock().unwrap() != Some(built_for) {
            let filter = app.history.filter();
            let orders = self.orders.lock().unwrap().clone();
            let built = {
                let mut d = app.downloads.lock().unwrap();
                DownloadFolders::new(&within(d.catalog(), filter.as_deref()), &orders)
            };
            // Playlists' orders from their saved copies, once each.
            let wanted: Vec<String> = {
                let mut looked = self.looked_up.lock().unwrap();
                built
                    .playlists
                    .iter()
                    .map(|f| f.key.clone())
                    .filter(|k| looked.insert(k.clone()))
                    .collect()
            };
            let mut found = false;
            for key in wanted {
                if let Some(detail) = app.cache.load::<PlaylistDetail>(&CacheKey::playlist(&key)) {
                    self.orders.lock().unwrap().insert(
                        key,
                        detail.entry.unwrap_or_default().into_iter().map(|s| s.id).collect(),
                    );
                    found = true;
                }
            }
            let built = if found {
                let orders = self.orders.lock().unwrap().clone();
                let mut d = app.downloads.lock().unwrap();
                DownloadFolders::new(&within(d.catalog(), filter.as_deref()), &orders)
            } else {
                built
            };
            *self.folders.lock().unwrap() = Arc::new(built);
            *self.built_for.lock().unwrap() = Some(built_for);
        }
        self.folders.lock().unwrap().clone()
    }

    pub fn update_order(&self, key: &str, song_ids: Vec<String>) {
        let mut orders = self.orders.lock().unwrap();
        if orders.get(key) != Some(&song_ids) {
            orders.insert(key.to_string(), song_ids);
            *self.built_for.lock().unwrap() = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use music_core::models::Album;

    fn entry(id: &str, album_id: &str, album: &str, artist: &str) -> Entry {
        Entry {
            song: Song {
                id: id.into(),
                title: format!("Song {id}"),
                album: Some(album.into()),
                album_id: Some(album_id.into()),
                artist: Some(artist.into()),
                ..Default::default()
            },
            filename: format!("{id}.flac"),
            byte_count: 1,
            added_at: SwiftDate(0.0),
            group_id: None,
            group_name: None,
            quality_raw: Some("original".into()),
            memberships_stored: None,
        }
    }

    #[test]
    fn downloads_keep_to_the_chosen_library() {
        let mut catalog = DownloadCatalog::default();
        catalog
            .entries
            .insert("a".into(), entry("a", "al1", "Salt Year", "Glass Harbor"));
        catalog
            .entries
            .insert("b".into(), entry("b", "al2", "Other Year", "Test Artist"));
        catalog
            .pending
            .insert("c".into(), entry("c", "al2", "Other Year", "Test Artist"));
        let filter = LibraryFilter::new(&[Album {
            id: "al1".into(),
            name: "Salt Year".into(),
            artist: Some("Glass Harbor".into()),
            ..Default::default()
        }]);
        let cut = within(&catalog, Some(&filter));
        assert_eq!(cut.entries.keys().collect::<Vec<_>>(), vec!["a"]);
        assert!(cut.pending.is_empty());
        assert_eq!(within(&catalog, None), catalog);
        let folders = DownloadFolders::new(&cut, &HashMap::new());
        assert_eq!(folders.songs.len(), 1);
    }
}
