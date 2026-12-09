//! Last-known copies of everything the library screens display, and which of the
//! server's music folders is being browsed. Ports of `LibraryCache.swift`, its
//! `CacheKey` and `LibraryScope.swift`'s store half.
//!
//! This is what lets the normal routes work with the server switched off. Playlists,
//! albums and artists are cached to disk whenever they are successfully fetched, and
//! served from disk when a fetch fails — so Library → Playlists → tap → play behaves
//! the same offline as on, rather than being a special "Downloads" mode.
//!
//! Deliberately a *fallback* rather than a read-through cache: online, the server is
//! always asked and always wins, because stars and play counts change from the desktop
//! client too. Stale data is only ever shown when the alternative is nothing.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Which of the server's music folders the UI is currently browsing.
///
/// `.all` is expressed by *omitting* `musicFolderId` from the request. Subsonic treats
/// an absent folder id as "every folder", so there is no fan-out, no merge and no
/// de-duplication to write — the whole feature is one optional query parameter.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LibraryScope {
    All,
    Folder { id: i64, name: String },
}

impl LibraryScope {
    pub fn folder_id(&self) -> Option<i64> {
        match self {
            LibraryScope::Folder { id, .. } => Some(*id),
            LibraryScope::All => None,
        }
    }

    /// `nil` means "do not send the parameter", i.e. all folders.
    pub fn query_value(&self) -> Option<String> {
        self.folder_id().map(|id| id.to_string())
    }

    /// As a log line says it, so a report shows which library a mix was built from.
    pub fn log_name(&self) -> String {
        match self {
            LibraryScope::All => "both libraries".into(),
            LibraryScope::Folder { id, name } => {
                if name.is_empty() {
                    format!("library {id}")
                } else {
                    name.clone()
                }
            }
        }
    }

    pub fn short_name(&self) -> String {
        match self {
            LibraryScope::Folder { name, .. } => name.clone(),
            LibraryScope::All => "All".into(),
        }
    }

    /// Part of a cache filename, so every cached list is scoped to the folder it came
    /// from. Defined once here because six screens need it and a per-screen version
    /// would eventually disagree with itself.
    pub fn cache_key(&self) -> String {
        self.folder_id()
            .map(|id| id.to_string())
            .unwrap_or_else(|| "all".into())
    }
}

/// The store half of `LibraryScopeStore`: the folders the server last named, the saved
/// choice, and the one answer for every caller.
pub struct LibraryScopeStore {
    settings: crate::settings::Settings,
    folders: std::sync::Mutex<Vec<crate::models::MusicFolder>>,
    /// Bumped on every change of library, for screens to load again.
    pub generation: std::sync::atomic::AtomicU64,
}

const SCOPE_KEY: &str = "libraryScopeFolderID";
const FOLDERS_KEY: &str = "libraryFolders";
/// The daily mixes' own library, chosen apart from the one being browsed; -1 for all.
pub const MIXES_KEY: &str = "mixes.folderID";

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredFolder {
    id: i64,
    name: String,
}

/// Kept as Swift kept them (checked against the stored settings 12-07): the choice an
/// integer, 0 for all; the folders JSON data, `[{"id":..,"name":..}]`.
impl LibraryScopeStore {
    pub fn new(settings: crate::settings::Settings) -> Self {
        let folders = settings
            .json::<Vec<StoredFolder>>(FOLDERS_KEY)
            .map(|stored| {
                stored
                    .into_iter()
                    .map(|f| crate::models::MusicFolder { id: f.id, name: f.name })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Self {
            settings,
            folders: std::sync::Mutex::new(folders),
            generation: Default::default(),
        }
    }

    /// Adopts the server's folder list, then restores the saved selection. A saved id
    /// that no longer exists on the server falls back to `.all` rather than silently
    /// filtering everything out.
    pub fn adopt(&self, folders: &[crate::models::MusicFolder]) {
        let before = self.scope();
        let stored: Vec<StoredFolder> = folders
            .iter()
            .map(|f| StoredFolder {
                id: f.id,
                name: f.name.clone(),
            })
            .collect();
        self.settings.set_json(FOLDERS_KEY, &stored);
        *self.folders.lock().unwrap() = folders.to_vec();
        if self.scope() != before {
            self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    pub fn folders(&self) -> Vec<crate::models::MusicFolder> {
        self.folders.lock().unwrap().clone()
    }

    /// The saved choice: an id 0 (or one the server no longer has) means all.
    pub fn scope(&self) -> LibraryScope {
        Self::restored(self.settings.int(SCOPE_KEY).unwrap_or(0), &self.folders.lock().unwrap())
    }

    /// Records a choice: the id, 0 for all.
    pub fn set_scope(&self, scope: &LibraryScope) {
        let old = self.scope();
        if *scope == old {
            return;
        }
        self.settings.set(SCOPE_KEY, scope.folder_id().unwrap_or(0));
        self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        crate::settings_log::changed("Browsing", &old.log_name(), &scope.log_name());
    }

    fn restored(saved_id: i64, folders: &[crate::models::MusicFolder]) -> LibraryScope {
        if saved_id == 0 {
            return LibraryScope::All;
        }
        match folders.iter().find(|f| f.id == saved_id) {
            Some(folder) => LibraryScope::Folder {
                id: folder.id,
                name: folder.name.clone(),
            },
            None => LibraryScope::All,
        }
    }

    /// The library for a folder id as stored by a picker, where -1 means all of them.
    /// An id the server no longer has means all, rather than an empty answer. Before
    /// any folder list is known — a first launch, until the server answers — the id is
    /// taken at its word, unnamed: reading it as all built a round of mixes from both
    /// libraries only to throw them away a few seconds later.
    pub fn scope_for_folder_id(&self, id: i64) -> LibraryScope {
        if id == -1 {
            return LibraryScope::All;
        }
        let folders = self.folders.lock().unwrap();
        if folders.is_empty() {
            return LibraryScope::Folder {
                id,
                name: String::new(),
            };
        }
        match folders.iter().find(|f| f.id == id) {
            Some(folder) => LibraryScope::Folder {
                id: folder.id,
                name: folder.name.clone(),
            },
            None => LibraryScope::All,
        }
    }

    /// Where the daily mixes come from. One answer for every caller: the playback
    /// controller used to grow a mix, and top up the shelf, from the *browsing* library,
    /// and a top-up in another library starts the day's mixes over in that library.
    pub fn mix_scope(&self) -> LibraryScope {
        self.scope_for_folder_id(self.settings.int(MIXES_KEY).unwrap_or(-1))
    }

    /// A single-library server needs no control at all.
    pub fn is_switchable(&self) -> bool {
        self.folders.lock().unwrap().len() > 1
    }

    pub fn options(&self) -> Vec<LibraryScope> {
        let folders = self.folders.lock().unwrap();
        let mut options = vec![LibraryScope::All];
        options.extend(folders.iter().map(|f| LibraryScope::Folder {
            id: f.id,
            name: f.name.clone(),
        }));
        options
    }
}

/// Last-known copies, on disk.
pub struct LibraryCache {
    directory: PathBuf,
}

impl LibraryCache {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
        }
    }

    pub fn store<T: Serialize>(&self, value: &T, key: &str) {
        if let Ok(data) = serde_json::to_vec(value) {
            let _ = std::fs::create_dir_all(&self.directory);
            // Atomic, as Swift's `.atomic` write: a reader never sees half a file.
            let url = self.url(key);
            let temporary = url.with_extension("json.new");
            if std::fs::write(&temporary, data).is_ok() {
                let _ = std::fs::rename(&temporary, &url);
            }
        }
    }

    pub fn load<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let data = std::fs::read(self.url(key)).ok()?;
        serde_json::from_slice(&data).ok()
    }

    /// Fetches, caches on success, falls back to the cache on failure. Returns the
    /// value and whether it came from disk, because a screen showing month-old data
    /// should be able to say so. `was_cancelled` is the caller's cancellation signal:
    /// a page left before it loaded had the whole app saying "Offline" (2026-11-08).
    pub async fn value<T, F, Fut>(&self, key: &str, fetch: F) -> (Option<T>, bool)
    where
        T: Serialize + DeserializeOwned,
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        match fetch().await {
            Ok(fresh) => {
                self.store(&fresh, key);
                (Some(fresh), false)
            }
            Err(_) => (self.load(key), true),
        }
    }

    pub fn clear(&self) {
        if let Ok(entries) = std::fs::read_dir(&self.directory) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Keys become filenames, so anything that could appear in an id — slashes in a
    /// path-style id, colons — has to go.
    fn url(&self, key: &str) -> PathBuf {
        let safe: String = key
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.directory.join(format!("{safe}.json"))
    }
}

/// Cache keys in one place, so a typo cannot silently create a second cache entry that
/// is never read.
pub struct CacheKey;

impl CacheKey {
    pub const PLAYLISTS: &'static str = "playlists";
    pub const MUSIC_FOLDERS: &'static str = "musicFolders";

    pub fn playlist(id: &str) -> String {
        format!("playlist-{id}")
    }
    pub fn album(id: &str) -> String {
        format!("album-{id}")
    }
    pub fn artist(id: &str) -> String {
        format!("artist-{id}")
    }
    pub fn artist_songs(id: &str) -> String {
        format!("artist-songs-{id}")
    }
    pub fn album_list(sort: &str, scope: &str) -> String {
        format!("albums-{sort}-{scope}")
    }
    pub fn artist_index(scope: &str) -> String {
        format!("artists-{scope}")
    }
    pub fn genres(scope: &str) -> String {
        format!("genres-{scope}")
    }
    pub fn starred(scope: &str) -> String {
        format!("starred-{scope}")
    }
    pub fn shelf(name: &str, scope: &str) -> String {
        format!("shelf-{name}-{scope}")
    }
    /// A song's or album's About, from the sonic service.
    pub fn about(kind: &str, id: &str) -> String {
        format!("about-{kind}-{id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_choice_survives_and_a_missing_folder_falls_back_to_all() {
        let store = crate::settings::Settings::memory();
        let scopes = LibraryScopeStore::new(store.clone());
        scopes.adopt(&[
            crate::models::MusicFolder {
                id: 1,
                name: "Music".into(),
            },
            crate::models::MusicFolder {
                id: 2,
                name: "Other".into(),
            },
        ]);
        scopes.set_scope(&LibraryScope::Folder {
            id: 2,
            name: "Other".into(),
        });
        // A new launch reads the same store back.
        let reopened = LibraryScopeStore::new(store.clone());
        assert_eq!(
            reopened.scope(),
            LibraryScope::Folder {
                id: 2,
                name: "Other".into()
            }
        );
        assert!(reopened.is_switchable());

        // An id the server no longer has means all, rather than an empty answer.
        assert_eq!(reopened.scope_for_folder_id(99), LibraryScope::All);
        // Before any folder list is known, the id is taken at its word, unnamed:
        // a store that never adopted.
        let fresh = LibraryScopeStore::new(crate::settings::Settings::memory());
        assert_eq!(
            fresh.scope_for_folder_id(7),
            LibraryScope::Folder {
                id: 7,
                name: String::new()
            }
        );
        assert_eq!(fresh.scope_for_folder_id(-1), LibraryScope::All);
        // The mixes' own library, -1 for all.
        store.set(MIXES_KEY, 1i64);
        assert!(
            matches!(store.value(SCOPE_KEY), Some(crate::settings::Value::Integer(_))),
            "an integer, as Swift stores it"
        );
        assert_eq!(
            LibraryScopeStore::new(store.clone()).mix_scope(),
            LibraryScope::Folder {
                id: 1,
                name: "Music".into()
            }
        );
    }

    #[test]
    fn keys_become_safe_filenames_and_come_back() {
        let temp = std::env::temp_dir().join(format!("library-cache-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let cache = LibraryCache::new(&temp);
        let songs = vec![crate::models::Song {
            id: "s1".into(),
            title: "T".into(),
            ..Default::default()
        }];
        cache.store(&songs, "albums/newest/all/../escape");
        assert!(temp.join("albums_newest_all_.._escape.json").exists());
        let loaded: Vec<crate::models::Song> = cache.load("albums/newest/all/../escape").unwrap();
        assert_eq!(loaded[0].id, "s1");
        cache.clear();
        assert!(
            cache
                .load::<Vec<crate::models::Song>>("albums/newest/all/../escape")
                .is_none()
        );
        std::fs::remove_dir_all(&temp).ok();
    }

    #[test]
    fn a_fetch_failure_falls_back_and_says_so() {
        let temp = std::env::temp_dir().join(format!("library-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let cache = LibraryCache::new(&temp);
        let songs = vec![crate::models::Song {
            id: "old".into(),
            title: "T".into(),
            ..Default::default()
        }];
        cache.store(&songs, "k");
        let (value, stale): (Option<Vec<crate::models::Song>>, bool) =
            tokio_test_block(cache.value("k", || std::future::ready(Err("down".to_string()))));
        assert!(value.is_some());
        assert!(stale);
        let (value, stale): (Option<Vec<crate::models::Song>>, bool) = tokio_test_block(cache.value("k", || {
            std::future::ready(Ok(vec![crate::models::Song {
                id: "old".into(),
                title: "T".into(),
                ..Default::default()
            }]))
        }));
        assert_eq!(value.unwrap()[0].id, "old");
        assert!(!stale);
        std::fs::remove_dir_all(&temp).ok();
    }

    fn tokio_test_block<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }
}
