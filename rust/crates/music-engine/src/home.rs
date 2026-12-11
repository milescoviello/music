//! What Home shows, loaded in steps so the first shelves appear before the slow ones.
//! (Swift: `HomeModel`, `HomeLayout`, `Rediscovery.forgottenFavourites`.)

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use music_core::cache::{CacheKey, LibraryScope};
use music_core::facets::LibraryFacets;
use music_core::models::{Album, Song, Starred2};
use music_core::search::SearchRanking;

use crate::app::App;
use crate::charts::{self, ChartMeasure, ChartPeriod, ChartSpan};
use crate::library_filter::LibraryFilter;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HomeHub {
    MadeForYou,
    RecentPlays,
    Stations,
    RecentlyPlayed,
    OnThisDay,
    RecentlyAdded,
    NewReleases,
    Shows,
    Favourites,
    MostPlayed,
    MoreInGenre,
    BestOfLastYear,
    ForgottenFavourites,
}

impl HomeHub {
    pub const ALL: [HomeHub; 13] = [
        HomeHub::MadeForYou,
        HomeHub::RecentPlays,
        HomeHub::Stations,
        HomeHub::RecentlyPlayed,
        HomeHub::OnThisDay,
        HomeHub::RecentlyAdded,
        HomeHub::NewReleases,
        HomeHub::Shows,
        HomeHub::Favourites,
        HomeHub::MostPlayed,
        HomeHub::MoreInGenre,
        HomeHub::BestOfLastYear,
        HomeHub::ForgottenFavourites,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            HomeHub::MadeForYou => "madeForYou",
            HomeHub::RecentPlays => "recentPlays",
            HomeHub::Stations => "stations",
            HomeHub::RecentlyPlayed => "recentlyPlayed",
            HomeHub::OnThisDay => "onThisDay",
            HomeHub::RecentlyAdded => "recentlyAdded",
            HomeHub::NewReleases => "newReleases",
            HomeHub::Shows => "shows",
            HomeHub::Favourites => "favourites",
            HomeHub::MostPlayed => "mostPlayed",
            HomeHub::MoreInGenre => "moreInGenre",
            HomeHub::BestOfLastYear => "bestOfLastYear",
            HomeHub::ForgottenFavourites => "forgottenFavourites",
        }
    }

    pub fn from_raw(raw: &str) -> Option<HomeHub> {
        HomeHub::ALL.iter().copied().find(|h| h.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            HomeHub::MadeForYou => "Made for You",
            HomeHub::RecentPlays => "Recent Plays",
            HomeHub::Stations => "Stations",
            HomeHub::RecentlyPlayed => "Recently Played",
            HomeHub::OnThisDay => "On This Day",
            HomeHub::RecentlyAdded => "Recently Added",
            HomeHub::NewReleases => "New Releases",
            HomeHub::Shows => "Shows Near You",
            HomeHub::Favourites => "Favourites",
            HomeHub::MostPlayed => "Most Played",
            HomeHub::MoreInGenre => "More in a Genre",
            HomeHub::BestOfLastYear => "Best of Last Year",
            HomeHub::ForgottenFavourites => "Forgotten Favourites",
        }
    }
}

/// Which shelves Home shows, in which order. Kept under `home.layout` as Swift's
/// `ItemLayout` wrote it: `{"order":[raw...],"hidden":[raw...]}`, unknown names dropped and
/// shelves added since put back at their place.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeLayout {
    pub order: Vec<HomeHub>,
    pub hidden: HashSet<HomeHub>,
}

#[derive(Serialize, Deserialize)]
struct StoredLayout {
    order: Vec<String>,
    hidden: Vec<String>,
}

pub const LAYOUT_KEY: &str = "home.layout";

impl Default for HomeLayout {
    fn default() -> Self {
        HomeLayout {
            order: HomeHub::ALL.to_vec(),
            hidden: HashSet::new(),
        }
    }
}

impl HomeLayout {
    pub fn visible(&self) -> Vec<HomeHub> {
        self.order
            .iter()
            .copied()
            .filter(|h| !self.hidden.contains(h))
            .collect()
    }

    pub fn is_visible(&self, hub: HomeHub) -> bool {
        !self.hidden.contains(&hub)
    }

    pub fn set_visible(&mut self, visible: bool, hub: HomeHub) {
        if visible {
            self.hidden.remove(&hub);
        } else {
            self.hidden.insert(hub);
        }
    }

    /// Moves the item at `from` to before `to` (SwiftUI's `move(fromOffsets:toOffset:)`).
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.order.len() {
            return;
        }
        let item = self.order.remove(from);
        let at = if to > from { to - 1 } else { to };
        self.order.insert(at.min(self.order.len()), item);
    }

    pub fn restored(data: Option<&[u8]>) -> HomeLayout {
        let Some(stored) = data.and_then(|d| serde_json::from_slice::<StoredLayout>(d).ok()) else {
            return HomeLayout::default();
        };
        let mut seen = HashSet::new();
        let mut order: Vec<HomeHub> = stored
            .order
            .iter()
            .filter_map(|r| HomeHub::from_raw(r))
            .filter(|h| seen.insert(*h))
            .collect();
        let hidden: HashSet<HomeHub> = stored.hidden.iter().filter_map(|r| HomeHub::from_raw(r)).collect();
        for (index, hub) in HomeHub::ALL.iter().enumerate() {
            if !seen.contains(hub) {
                order.insert(index.min(order.len()), *hub);
            }
        }
        HomeLayout { order, hidden }
    }

    pub fn encoded(&self) -> Vec<u8> {
        let mut hidden: Vec<String> = self.hidden.iter().map(|h| h.raw().to_string()).collect();
        hidden.sort();
        serde_json::to_vec(&StoredLayout {
            order: self.order.iter().map(|h| h.raw().to_string()).collect(),
            hidden,
        })
        .unwrap_or_default()
    }

    pub fn load(app: &App) -> HomeLayout {
        HomeLayout::restored(app.settings.data(LAYOUT_KEY).as_deref())
    }

    pub fn save(&self, app: &App) {
        app.settings
            .set(LAYOUT_KEY, music_core::settings::Value::Data(self.encoded()));
    }
}

/// Starred songs, least recently played first, with when each was last played.
#[derive(Debug, Clone, Default)]
pub struct Forgotten {
    pub songs: Vec<Song>,
    /// Unix seconds.
    pub last_played: HashMap<String, f64>,
}

impl Forgotten {
    /// The ones not heard in the last 30 days, at most `limit`.
    pub fn remaining(&self, app: &App, limit: usize) -> Vec<Song> {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
            - 30.0 * 86_400.0;
        let mut played = HashSet::new();
        for p in app.history.plays().iter().rev() {
            if p.unix() < since {
                break;
            }
            played.insert(crate::mix::identity(&p.title, Some(&p.artist)));
        }
        self.songs
            .iter()
            .filter(|s| !played.contains(&crate::mix::identity(&s.title, s.artist.as_deref())))
            .take(limit)
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct HomeModel {
    pub recently_played: Vec<Album>,
    pub recently_added: Vec<Album>,
    pub most_played: Vec<Album>,
    pub favorite_songs: Vec<Song>,
    pub forgotten: Forgotten,
    pub on_this_day: Vec<(Album, i64)>,
    pub best_of_last_year: Vec<Album>,
    pub not_played_lately: Vec<Album>,
    pub more_in_genre: Option<(String, Vec<Album>)>,
    pub most_played_this_month: Vec<Album>,
    pub has_loaded: bool,
}

pub fn last_year() -> i64 {
    use chrono::Datelike;
    chrono::Local::now().year() as i64 - 1
}

pub fn month_title() -> String {
    format!(
        "Most Played in {}",
        ChartPeriod::now(ChartSpan::Month).start_date().format("%B")
    )
}

impl HomeModel {
    pub fn is_empty(&self) -> bool {
        self.recently_played.is_empty()
            && self.recently_added.is_empty()
            && self.most_played.is_empty()
            && self.favorite_songs.is_empty()
            && self.forgotten.songs.is_empty()
            && self.on_this_day.is_empty()
            && self.best_of_last_year.is_empty()
            && self.not_played_lately.is_empty()
            && self.most_played_this_month.is_empty()
    }

    /// This month's most played albums, from the listening history.
    pub fn month(app: &App) -> Vec<Album> {
        app.history.wait_loaded();
        let plays = app.history.shown();
        charts::top_albums(&plays, &ChartPeriod::now(ChartSpan::Month), 12, ChartMeasure::Plays)
            .into_iter()
            .filter_map(|row| {
                let id = row.album_id?;
                Some(Album {
                    id,
                    name: row.title,
                    artist: row.subtitle,
                    cover_art: row.cover_art,
                    ..Default::default()
                })
            })
            .collect()
    }

    /// Loads Home for `scope`, handing over the model after each step: the shelves, the
    /// month, the genre, the calendar. Run on the hub's runtime.
    pub async fn load(app: &Arc<App>, scope: &LibraryScope, mut step: impl FnMut(&HomeModel)) {
        app.begin_load_pass();
        let began = std::time::Instant::now();
        let mut mark = began;
        let mut steps: Vec<String> = Vec::new();
        let mut note = |name: &str, mark: &mut std::time::Instant| {
            steps.push(format!("{name} {:.2}s", mark.elapsed().as_secs_f64()));
            *mark = std::time::Instant::now();
        };
        let key = scope.cache_key();
        let client = app.tasks_client();
        let shelf = |sort: &'static str, size: i64| {
            let client = client.clone_for_tasks();
            let scope = scope.clone();
            move || {
                let client = client.clone_for_tasks();
                let scope = scope.clone();
                async move {
                    client
                        .albums_in(sort, size, 0, &scope, None)
                        .await
                        .map_err(|e| e.message())
                }
            }
        };
        let starred_fetch = {
            let client = client.clone_for_tasks();
            let scope = scope.clone();
            move || {
                let client = client.clone_for_tasks();
                let scope = scope.clone();
                async move { client.starred(&scope).await.map_err(|e| e.message()) }
            }
        };
        // Forty, merged down to twelve: an album in both folders has its plays split between
        // two rows. Both libraries' with one chosen too, for the plays of its copies, and the
        // most the server gives, since its albums may be few among both libraries' top forty.
        let frequent_size = if scope.folder_id().is_none() { 40 } else { 500 };
        let frequent_fetch = {
            let client = client.clone_for_tasks();
            move || {
                let client = client.clone_for_tasks();
                async move {
                    client
                        .albums_in("frequent", frequent_size, 0, &LibraryScope::All, None)
                        .await
                        .map_err(|e| e.message())
                }
            }
        };
        let native = app.native.clone();
        let (recent_key, newest_key, frequent_key, starred_key) = (
            CacheKey::shelf("recent", &key),
            CacheKey::shelf("newest", &key),
            CacheKey::shelf(&format!("frequent-{frequent_size}"), &LibraryScope::All.cache_key()),
            CacheKey::starred(&key),
        );
        let (played, added, frequent, starred, ordering, ()) = tokio::join!(
            app.cached::<Vec<Album>, _, _>(&recent_key, shelf("recent", 12)),
            app.cached::<Vec<Album>, _, _>(&newest_key, shelf("newest", 12)),
            app.cached::<Vec<Album>, _, _>(&frequent_key, frequent_fetch),
            app.cached::<Starred2, _, _>(&starred_key, starred_fetch),
            async move { native.forgotten_favourites(200).await.ok() },
            // The play log and Most Played cut to the chosen library.
            app.library_index.follow(app, scope),
        );
        note("shelves", &mut mark);
        let mut model = HomeModel {
            recently_played: SearchRanking::one_of_each_albums(&played.unwrap_or_default()),
            recently_added: SearchRanking::one_of_each_albums(&added.unwrap_or_default()),
            most_played: LibraryFilter::most_played(&frequent.unwrap_or_default(), app.history.filter().as_deref())
                .into_iter()
                .take(12)
                .collect(),
            ..Default::default()
        };
        let starred_songs = starred.and_then(|s| s.song).unwrap_or_default();
        model.favorite_songs = starred_songs.iter().take(4).cloned().collect();
        model.forgotten = forgotten(&starred_songs, ordering.unwrap_or_default(), 12);
        model.has_loaded = true;
        step(&model);

        let app2 = app.clone();
        model.most_played_this_month = tokio::task::spawn_blocking(move || HomeModel::month(&app2))
            .await
            .unwrap_or_default();
        note("month", &mut mark);
        step(&model);

        if let Some(genre) = model
            .recently_played
            .iter()
            .filter_map(music_core::genre::album_main_genre)
            .find(|g| !g.is_empty())
        {
            let seen: HashSet<String> = model.recently_played.iter().map(|a| a.id.clone()).collect();
            let albums = client
                .albums_in("random", 20, 0, scope, Some(&genre))
                .await
                .unwrap_or_default();
            let fresh = SearchRanking::one_of_each_albums(
                &albums.into_iter().filter(|a| !seen.contains(&a.id)).collect::<Vec<_>>(),
            );
            model.more_in_genre = if fresh.is_empty() { None } else { Some((genre, fresh)) };
            note("genre", &mut mark);
            step(&model);
        }

        app.library_index.ensure_loaded(app, scope).await;
        note("all albums", &mut mark);
        let albums = app.library_index.albums();
        let year = last_year();
        let six_months_ago = chrono::Utc::now()
            .checked_sub_months(chrono::Months::new(6))
            .unwrap_or_else(chrono::Utc::now);
        let (on_this_day, best_of, not_played) = tokio::task::spawn_blocking(move || {
            (
                LibraryFacets::on_this_day(&albums, chrono::Utc::now()),
                LibraryFacets::best_of(year, &albums, 25),
                LibraryFacets::not_played_since(six_months_ago, &albums, 25),
            )
        })
        .await
        .unwrap_or_default();
        model.on_this_day = on_this_day;
        model.best_of_last_year = best_of;
        model.not_played_lately = not_played;
        note("calendar", &mut mark);
        step(&model);
        app.log(
            "home",
            &format!("loaded in {:.2}s: {}", began.elapsed().as_secs_f64(), steps.join(", ")),
        );
    }
}

/// Starred songs in the order Navidrome gives them by last play (oldest first); any it did
/// not cover -- another library, more than 200 -- at the end.
pub fn forgotten(starred: &[Song], ordering: Vec<music_core::navidrome::NativeSong>, limit: usize) -> Forgotten {
    if starred.is_empty() {
        return Forgotten::default();
    }
    let mut last_played = HashMap::new();
    for row in &ordering {
        if let Some(played) = row.play_date {
            last_played.insert(row.id.clone(), played.timestamp() as f64);
        }
    }
    let by_id: HashMap<&str, &Song> = starred.iter().rev().map(|s| (s.id.as_str(), s)).collect();
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for row in &ordering {
        if let Some(song) = by_id.get(row.id.as_str())
            && seen.insert(song.id.clone())
        {
            result.push((*song).clone());
        }
    }
    result.extend(starred.iter().filter(|s| !seen.contains(&s.id)).cloned());
    result.truncate(limit);
    Forgotten {
        songs: result,
        last_played,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_layout_keeps_its_order_and_gains_new_shelves() {
        let stored = br#"{"order":["favourites","madeForYou","gone"],"hidden":["madeForYou"]}"#;
        let layout = HomeLayout::restored(Some(stored));
        assert_eq!(layout.order[0], HomeHub::Favourites);
        assert_eq!(layout.order.len(), HomeHub::ALL.len());
        assert!(!layout.is_visible(HomeHub::MadeForYou));
        let again = HomeLayout::restored(Some(&layout.encoded()));
        assert_eq!(again, layout);
    }

    #[test]
    fn moving_matches_swiftui() {
        let mut layout = HomeLayout::default();
        layout.move_item(0, 2); // down one
        assert_eq!(&layout.order[..2], &[HomeHub::RecentPlays, HomeHub::MadeForYou]);
        layout.move_item(1, 0); // up one
        assert_eq!(&layout.order[..2], &[HomeHub::MadeForYou, HomeHub::RecentPlays]);
    }
}
