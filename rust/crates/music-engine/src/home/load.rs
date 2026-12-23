use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use tokio::task::JoinSet;

use music_core::cache::{CacheKey, LibraryScope};
use music_core::facets::LibraryFacets;
use music_core::models::{Album, Song, Starred2};
use music_core::navidrome::NativeSong;
use music_core::search::SearchRanking;

use super::{HomeModel, forgotten, last_year};
use crate::app::App;
use crate::library_filter::LibraryFilter;
use crate::library_index::Readiness;

#[derive(Default)]
struct Calendar {
    on_this_day: Vec<(Album, i64)>,
    best_of_last_year: Vec<Album>,
    not_played_lately: Vec<Album>,
}

enum Part {
    Played(Option<Vec<Album>>),
    Added(Option<Vec<Album>>),
    Frequent(Option<Vec<Album>>),
    Starred(Option<Starred2>),
    LastPlays(Option<Vec<NativeSong>>),
    Month(Vec<Album>),
    Genre(Option<(String, Vec<Album>)>),
    Library(Option<Calendar>),
}

struct Keys {
    recent: String,
    newest: String,
    frequent: String,
    starred: String,
}

struct Load {
    app: Arc<App>,
    scope: LibraryScope,
    model: HomeModel,
    keys: Keys,
    frequent_size: i64,
    frequent: Vec<Album>,
    starred: Vec<Song>,
    last_plays: Option<Vec<NativeSong>>,
    shelves_left: usize,
    filter: Option<Arc<LibraryFilter>>,
    parts: JoinSet<(&'static str, Part)>,
}

impl HomeModel {
    /// `shown` is what the page has up for this library: each shelf is replaced as its own
    /// answer arrives, and one whose request fails stays.
    pub async fn load(app: &Arc<App>, scope: &LibraryScope, shown: HomeModel, mut step: impl FnMut(&HomeModel)) {
        app.begin_load_pass();
        let began = Instant::now();
        let mut load = Load::new(app, scope, shown);
        if load.model.is_empty() {
            load.show_saved();
            if !load.model.is_empty() {
                step(&load.model);
            }
        }
        load.start();
        let mut arrived = Vec::new();
        while let Some(part) = load.parts.join_next().await {
            let Ok((name, part)) = part else { continue };
            arrived.push(format!("{name} {:.2}s", began.elapsed().as_secs_f64()));
            load.take(part);
            step(&load.model);
        }
        app.log(
            "home",
            &format!(
                "loaded in {:.2}s: {}",
                began.elapsed().as_secs_f64(),
                arrived.join(", ")
            ),
        );
    }
}

impl Load {
    fn new(app: &Arc<App>, scope: &LibraryScope, shown: HomeModel) -> Load {
        app.library_index.follow(app, scope);
        let key = scope.cache_key();
        // Forty, merged down to twelve: an album in both folders has its plays split between
        // two rows. Both libraries' with one chosen too, for the plays of its copies, and the
        // most the server gives, since its albums may be few among both libraries' top forty.
        let frequent_size = if scope.folder_id().is_none() { 40 } else { 500 };
        Load {
            app: app.clone(),
            scope: scope.clone(),
            model: shown,
            keys: Keys {
                recent: CacheKey::shelf("recent", &key),
                newest: CacheKey::shelf("newest", &key),
                frequent: CacheKey::shelf(&format!("frequent-{frequent_size}"), &LibraryScope::All.cache_key()),
                starred: CacheKey::starred(&key),
            },
            frequent_size,
            frequent: Vec::new(),
            starred: Vec::new(),
            last_plays: None,
            shelves_left: 4,
            filter: app.history.filter(),
            parts: JoinSet::new(),
        }
    }

    fn show_saved(&mut self) {
        let cache = &self.app.cache;
        let (played, added, frequent, starred) = (
            cache.load(&self.keys.recent),
            cache.load(&self.keys.newest),
            cache.load(&self.keys.frequent),
            cache.load(&self.keys.starred),
        );
        self.show_played(played);
        self.show_added(added);
        self.show_frequent(frequent);
        self.show_starred(starred);
        self.model.has_loaded = !self.model.is_empty();
    }

    fn start(&mut self) {
        self.start_shelf("played", self.keys.recent.clone(), "recent", 12, Part::Played);
        self.start_shelf("added", self.keys.newest.clone(), "newest", 12, Part::Added);
        let (app, key, size) = (self.app.clone(), self.keys.frequent.clone(), self.frequent_size);
        self.spawn("most played", async move {
            Part::Frequent(
                app.cached(&key, albums(&app, "frequent", size, LibraryScope::All))
                    .await,
            )
        });
        let (app, key, scope) = (self.app.clone(), self.keys.starred.clone(), self.scope.clone());
        self.spawn("favourites", async move {
            let client = app.tasks_client();
            let fetch = move || {
                let (client, scope) = (client.clone_for_tasks(), scope.clone());
                async move { client.starred(&scope).await.map_err(|e| e.message()) }
            };
            Part::Starred(app.cached(&key, fetch).await)
        });
        let native = self.app.native.clone();
        self.spawn("last plays", async move {
            Part::LastPlays(native.forgotten_favourites(200).await.ok())
        });
        self.start_month();
        let (app, scope) = (self.app.clone(), self.scope.clone());
        self.spawn("saved library", async move {
            app.library_index.first_copy(&scope).await;
            Part::Library(calendar(&app, &scope).await)
        });
        let (app, scope) = (self.app.clone(), self.scope.clone());
        self.spawn("all albums", async move {
            app.library_index.ensure_loaded(&app, &scope).await;
            Part::Library(calendar(&app, &scope).await)
        });
    }

    fn spawn(&mut self, name: &'static str, part: impl Future<Output = Part> + Send + 'static) {
        self.parts.spawn(async move { (name, part.await) });
    }

    fn start_shelf(
        &mut self,
        name: &'static str,
        key: String,
        sort: &'static str,
        size: i64,
        part: fn(Option<Vec<Album>>) -> Part,
    ) {
        let (app, scope) = (self.app.clone(), self.scope.clone());
        self.spawn(name, async move {
            part(app.cached(&key, albums(&app, sort, size, scope)).await)
        });
    }

    fn start_month(&mut self) {
        let app = self.app.clone();
        self.spawn("month", async move {
            let month = tokio::task::spawn_blocking(move || HomeModel::month(&app)).await;
            Part::Month(month.unwrap_or_default())
        });
    }

    fn start_genre(&mut self) {
        let Some(genre) = self
            .model
            .recently_played
            .iter()
            .filter_map(music_core::genre::album_main_genre)
            .find(|g| !g.is_empty())
        else {
            return;
        };
        let seen: HashSet<String> = self.model.recently_played.iter().map(|a| a.id.clone()).collect();
        let (client, scope) = (self.app.tasks_client(), self.scope.clone());
        self.spawn("genre", async move {
            let Ok(albums) = client.albums_in("random", 20, 0, &scope, Some(&genre)).await else {
                return Part::Genre(None);
            };
            let unseen: Vec<Album> = albums.into_iter().filter(|a| !seen.contains(&a.id)).collect();
            Part::Genre(Some((genre, SearchRanking::one_of_each_albums(&unseen))))
        });
    }

    fn take(&mut self, part: Part) {
        match part {
            Part::Played(albums) => {
                let answered = albums.is_some();
                self.show_played(albums);
                if answered {
                    self.start_genre();
                }
                self.shelf_arrived();
            }
            Part::Added(albums) => {
                self.show_added(albums);
                self.shelf_arrived();
            }
            Part::Frequent(albums) => {
                self.show_frequent(albums);
                self.shelf_arrived();
            }
            Part::Starred(starred) => {
                self.show_starred(starred);
                self.shelf_arrived();
            }
            Part::LastPlays(rows) => {
                self.last_plays = rows;
                self.show_forgotten();
            }
            Part::Month(albums) => self.model.most_played_this_month = albums,
            Part::Genre(Some((genre, albums))) => {
                self.model.more_in_genre = (!albums.is_empty()).then_some((genre, albums));
            }
            Part::Genre(None) | Part::Library(None) => {}
            Part::Library(Some(calendar)) => {
                self.model.on_this_day = calendar.on_this_day;
                self.model.best_of_last_year = calendar.best_of_last_year;
                self.model.not_played_lately = calendar.not_played_lately;
                self.cut_again_if_library_changed();
            }
        }
    }

    fn shelf_arrived(&mut self) {
        self.shelves_left = self.shelves_left.saturating_sub(1);
        self.model.has_loaded |= self.shelves_left == 0;
    }

    fn cut_again_if_library_changed(&mut self) {
        let filter = self.app.history.filter();
        let unchanged = match (&filter, &self.filter) {
            (None, None) => true,
            (Some(now), Some(before)) => Arc::ptr_eq(now, before),
            _ => false,
        };
        if unchanged {
            return;
        }
        self.filter = filter;
        self.show_most_played();
        self.start_month();
    }

    fn show_played(&mut self, albums: Option<Vec<Album>>) {
        if let Some(albums) = albums {
            self.model.recently_played = SearchRanking::one_of_each_albums(&albums);
        }
    }

    fn show_added(&mut self, albums: Option<Vec<Album>>) {
        if let Some(albums) = albums {
            self.model.recently_added = SearchRanking::one_of_each_albums(&albums);
        }
    }

    fn show_frequent(&mut self, albums: Option<Vec<Album>>) {
        if let Some(albums) = albums {
            self.frequent = albums;
            self.show_most_played();
        }
    }

    fn show_most_played(&mut self) {
        self.model.most_played = LibraryFilter::most_played(&self.frequent, self.filter.as_deref())
            .into_iter()
            .take(12)
            .collect();
    }

    fn show_starred(&mut self, starred: Option<Starred2>) {
        if let Some(starred) = starred {
            self.starred = starred.song.unwrap_or_default();
            self.model.favorite_songs = self.starred.iter().take(4).cloned().collect();
            self.show_forgotten();
        }
    }

    fn show_forgotten(&mut self) {
        if let Some(rows) = &self.last_plays {
            self.model.forgotten = forgotten(&self.starred, rows.clone(), 12);
        }
    }
}

fn albums(
    app: &Arc<App>,
    sort: &'static str,
    size: i64,
    scope: LibraryScope,
) -> impl Fn() -> std::pin::Pin<Box<dyn Future<Output = Result<Vec<Album>, String>> + Send>> + Send + Sync + 'static {
    let client = app.tasks_client();
    move || {
        let (client, scope) = (client.clone_for_tasks(), scope.clone());
        Box::pin(async move {
            client
                .albums_in(sort, size, 0, &scope, None)
                .await
                .map_err(|e| e.message())
        })
    }
}

async fn calendar(app: &Arc<App>, scope: &LibraryScope) -> Option<Calendar> {
    if app.library_index.readiness(scope) != Readiness::Ready {
        return None;
    }
    let albums = app.library_index.albums();
    let now = chrono::Utc::now();
    let six_months_ago = now.checked_sub_months(chrono::Months::new(6)).unwrap_or(now);
    tokio::task::spawn_blocking(move || Calendar {
        on_this_day: LibraryFacets::on_this_day(&albums, now),
        best_of_last_year: LibraryFacets::best_of(last_year(), &albums, 25),
        not_played_lately: LibraryFacets::not_played_since(six_months_ago, &albums, 25),
    })
    .await
    .ok()
}
