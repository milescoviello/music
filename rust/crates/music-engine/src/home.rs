use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use music_core::models::{Album, Song};

use crate::app::App;
use crate::charts::{self, ChartMeasure, ChartPeriod, ChartSpan};

mod load;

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

#[derive(Debug, Clone, Default)]
pub struct Forgotten {
    pub songs: Vec<Song>,
    pub last_played: HashMap<String, f64>,
}

impl Forgotten {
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
}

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
