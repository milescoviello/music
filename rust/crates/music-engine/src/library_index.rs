//! Every album in the library, for the screens that sort and group them all: Home's
//! calendar shelves, the album wall, labels, moods. (Swift: `LibraryIndex`.)
//!
//! Fetched 500 at a time in name order, kept as the cache's `albums-all-<scope>`, and taken
//! as fresh for six hours (the time it was fetched kept under `libraryIndex.fetchedAt.<key>`,
//! seconds since 1970, as Swift kept it).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use music_core::cache::{CacheKey, LibraryScope};
use music_core::models::Album;
use music_core::search::SearchRanking;

use crate::app::App;
use crate::library_filter::LibraryFilter;

const FRESH_FOR: f64 = 6.0 * 3600.0;
const PAGE_SIZE: i64 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    Loading,
    Unavailable,
}

#[derive(Default)]
struct State {
    albums: Arc<Vec<Album>>,
    loading: bool,
    loaded_scope: Option<String>,
    attempted_scope: Option<String>,
    loaded_at: Option<f64>,
}

#[derive(Default)]
pub struct LibraryIndex {
    state: Mutex<State>,
    done: tokio::sync::Notify,
    /// What each library holds, once its albums were read (`follow`).
    filters: Mutex<HashMap<String, Arc<LibraryFilter>>>,
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

impl LibraryIndex {
    pub fn albums(&self) -> Arc<Vec<Album>> {
        self.state.lock().unwrap().albums.clone()
    }

    pub fn readiness(&self, scope: &LibraryScope) -> Readiness {
        let key = CacheKey::album_list("all", &scope.cache_key());
        let state = self.state.lock().unwrap();
        if state.loaded_scope.as_deref() == Some(key.as_str()) {
            Readiness::Ready
        } else if state.attempted_scope.as_deref() == Some(key.as_str()) && !state.loading {
            Readiness::Unavailable
        } else {
            Readiness::Loading
        }
    }

    /// Follows the chosen library (App/Core/LibraryFollow.swift): the play log's pages and
    /// answers are cut to what it holds (`ListeningHistory::shown`) once its albums are in.
    /// Until then none of its plays show rather than both libraries'.
    pub async fn follow(&self, app: &Arc<App>, scope: &LibraryScope) {
        if scope.folder_id().is_none() {
            adopt(app, None);
            return;
        }
        let known = self.filters.lock().unwrap().get(&scope.cache_key()).cloned();
        match known {
            Some(filter) => adopt(app, Some(filter)),
            None => {
                app.history.set_filter(Some(Arc::default()));
                app.playlist_store.await_library(app);
            }
        }
        self.ensure_loaded(app, scope).await;
    }

    /// A library's albums, read or fetched: every one, copies included.
    fn indexed(&self, app: &Arc<App>, scope: &LibraryScope, albums: &[Album]) {
        if scope.folder_id().is_none() {
            return;
        }
        let filter = Arc::new(LibraryFilter::new(albums));
        self.filters.lock().unwrap().insert(scope.cache_key(), filter.clone());
        if app.library_scope().cache_key() == scope.cache_key() {
            adopt(app, Some(filter));
        }
    }

    /// Loads the albums of `scope` unless they are in and fresh. A second caller while one
    /// load runs waits for it rather than starting another.
    pub async fn ensure_loaded(&self, app: &Arc<App>, scope: &LibraryScope) {
        let key = CacheKey::album_list("all", &scope.cache_key());
        loop {
            let waiting = {
                let mut state = self.state.lock().unwrap();
                if state.loaded_scope.as_deref() == Some(key.as_str())
                    && state.loaded_at.is_some_and(|at| now() - at < FRESH_FOR)
                {
                    return;
                }
                if state.loading {
                    true
                } else {
                    state.loading = true;
                    false
                }
            };
            if !waiting {
                break;
            }
            let notified = self.done.notified();
            if !self.state.lock().unwrap().loading {
                continue;
            }
            notified.await;
        }
        self.load(app, scope, &key).await;
        let mut state = self.state.lock().unwrap();
        state.loading = false;
        state.attempted_scope = Some(key);
        drop(state);
        self.done.notify_waiters();
    }

    async fn load(&self, app: &Arc<App>, scope: &LibraryScope, key: &str) {
        let fetched_key = format!("libraryIndex.fetchedAt.{key}");
        let loaded_other = self.state.lock().unwrap().loaded_scope.as_deref() != Some(key);
        if loaded_other && let Some(stored) = app.cache.load::<Vec<Album>>(key) {
            let fetched_at = app.settings.double(&fetched_key).unwrap_or(0.0);
            let fresh = {
                let mut state = self.state.lock().unwrap();
                state.albums = Arc::new(SearchRanking::one_of_each_albums(&stored));
                state.loaded_scope = Some(key.to_string());
                let fresh = now() - fetched_at < FRESH_FOR;
                if fresh {
                    state.loaded_at = Some(fetched_at);
                }
                fresh
            };
            self.indexed(app, scope, &stored);
            if fresh {
                return;
            }
        }
        let client = app.tasks_client();
        let mut fetched: Vec<Album> = Vec::new();
        let mut offset = 0;
        loop {
            let Ok(page) = client
                .albums_in("alphabeticalByName", PAGE_SIZE, offset, scope, None)
                .await
            else {
                return;
            };
            let count = page.len() as i64;
            fetched.extend(page);
            if count != PAGE_SIZE {
                break;
            }
            offset += PAGE_SIZE;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.albums = Arc::new(SearchRanking::one_of_each_albums(&fetched));
            state.loaded_scope = Some(key.to_string());
            state.loaded_at = Some(now());
        }
        self.indexed(app, scope, &fetched);
        app.cache.store(&fetched, key);
        app.settings.set(&fetched_key, now());
    }

    pub fn compilations(&self) -> Vec<Album> {
        music_core::facets::LibraryFacets::of_kind(music_core::models::ReleaseKind::Compilation, &self.albums())
    }
}

/// The play log, then the playlists, cut to `filter`; nothing when it is the one they are
/// cut to already: Home follows the library on every load, and each cut reads every playlist.
fn adopt(app: &Arc<App>, filter: Option<Arc<LibraryFilter>>) {
    let unchanged = match (app.history.filter(), &filter) {
        (None, None) => true,
        (Some(now), Some(new)) => Arc::ptr_eq(&now, new),
        _ => false,
    };
    if unchanged {
        return;
    }
    app.history.set_filter(filter.clone());
    let app = app.clone();
    tokio::spawn(async move { app.playlist_store.cut(&app, filter, true).await });
}
