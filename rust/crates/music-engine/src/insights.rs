//! What the listening history says: one artist's, album's or song's story, who is rising
//! and cooling, what is on repeat, new artists, a day, decades, how much of the library has
//! been heard, the year-by-year shape, the big numbers, the calendar of days.
//! (Swift: `ListeningInsights`, `ListeningNumbers`, `ListeningShape`, `ListeningCalendar`.)
//!
//! Days, weeks and hours are local; weeks start on Sunday, as Foundation's calendar does in
//! an American locale.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone, Timelike};

use music_core::models::Album;
use music_core::search::SearchRanking;
use serde::{Deserialize, Serialize};

use crate::charts::{self, ChartMeasure, ChartPeriod, ChartRow, ChartSpan, UNKNOWN_ALBUM};
use crate::history::Play;

fn now_unix() -> f64 {
    Local::now().timestamp() as f64
}

fn day_of(unix: f64) -> NaiveDate {
    Local
        .timestamp_opt(unix as i64, 0)
        .single()
        .map(|d| d.date_naive())
        .unwrap_or(NaiveDate::MIN)
}

fn midnight(date: NaiveDate) -> f64 {
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .map(|d| d.timestamp() as f64)
        .unwrap_or(0.0)
}

fn month_start(date: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(date.year(), date.month(), 1).unwrap_or(date)
}

fn next_month(date: NaiveDate) -> NaiveDate {
    let (y, m) = if date.month() == 12 {
        (date.year() + 1, 1)
    } else {
        (date.year(), date.month() + 1)
    };
    NaiveDate::from_ymd_opt(y, m, 1).unwrap_or(date)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubjectKind {
    Artist,
    Album,
    Song,
}

impl SubjectKind {
    pub fn title(self) -> &'static str {
        match self {
            SubjectKind::Artist => "Artist",
            SubjectKind::Album => "Album",
            SubjectKind::Song => "Song",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            SubjectKind::Artist => "artists",
            SubjectKind::Album => "albums",
            SubjectKind::Song => "songs",
        }
    }
}

/// Whose listening a page is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningSubject {
    pub kind: SubjectKind,
    pub title: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default, rename = "songID")]
    pub song_id: Option<String>,
    #[serde(default, rename = "albumID")]
    pub album_id: Option<String>,
    #[serde(default, rename = "artistID")]
    pub artist_id: Option<String>,
    #[serde(default)]
    pub cover_art: Option<String>,
}

impl ListeningSubject {
    pub fn artist(name: &str, id: Option<&str>, cover: Option<&str>) -> Self {
        ListeningSubject {
            kind: SubjectKind::Artist,
            title: name.into(),
            artist: None,
            song_id: None,
            album_id: None,
            artist_id: id.map(String::from),
            cover_art: cover.map(String::from),
        }
    }

    pub fn album(
        name: &str,
        artist: Option<&str>,
        id: Option<&str>,
        artist_id: Option<&str>,
        cover: Option<&str>,
    ) -> Self {
        ListeningSubject {
            kind: SubjectKind::Album,
            title: name.into(),
            artist: artist.map(String::from),
            song_id: None,
            album_id: id.map(String::from),
            artist_id: artist_id.map(String::from),
            cover_art: cover.map(String::from),
        }
    }

    pub fn song(
        title: &str,
        artist: &str,
        id: Option<&str>,
        album_id: Option<&str>,
        artist_id: Option<&str>,
        cover: Option<&str>,
    ) -> Self {
        ListeningSubject {
            kind: SubjectKind::Song,
            title: title.into(),
            artist: Some(artist.into()),
            song_id: id.map(String::from),
            album_id: album_id.map(String::from),
            artist_id: artist_id.map(String::from),
            cover_art: cover.map(String::from),
        }
    }

    pub fn matches(&self, play: &Play) -> bool {
        let title = SearchRanking::normalised(&self.title);
        let artist = SearchRanking::normalised(self.artist.as_deref().unwrap_or(""));
        match self.kind {
            SubjectKind::Artist => {
                if self.artist_id.is_some() && play.artist_id == self.artist_id {
                    return true;
                }
                SearchRanking::normalised(&play.artist) == title
            }
            SubjectKind::Album => {
                if self.album_id.is_some() && play.album_id == self.album_id {
                    return true;
                }
                if play.album == UNKNOWN_ALBUM || SearchRanking::normalised(&play.album) != title {
                    return false;
                }
                if self.artist_id.is_some() && play.artist_id == self.artist_id {
                    return true;
                }
                SearchRanking::normalised(&play.artist) == artist
            }
            SubjectKind::Song => {
                SearchRanking::normalised(&play.title) == title && SearchRanking::normalised(&play.artist) == artist
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthPlays {
    /// The month's first day.
    pub month: NaiveDate,
    pub plays: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Focus {
    pub plays: usize,
    pub seconds: i64,
    pub first: Option<f64>,
    pub first_song: Option<String>,
    pub last: Option<f64>,
    pub days: usize,
    pub rank: Option<usize>,
    pub of_kind: usize,
    pub share: f64,
    pub by_month: Vec<MonthPlays>,
    pub biggest_day: Option<(NaiveDate, usize)>,
    pub top_songs: Vec<ChartRow>,
    pub top_albums: Vec<ChartRow>,
    pub album: Option<String>,
    #[serde(rename = "albumID")]
    pub album_id: Option<String>,
}

pub fn focus(subject: &ListeningSubject, plays: &[Play]) -> Focus {
    let mut out = Focus::default();
    let mut mine: Vec<Play> = plays.iter().filter(|p| subject.matches(p)).cloned().collect();
    if mine.is_empty() || plays.is_empty() {
        return out;
    }
    mine.sort_by(|a, b| a.at.0.partial_cmp(&b.at.0).unwrap_or(std::cmp::Ordering::Equal));
    out.plays = mine.len();
    out.seconds = mine.iter().map(|p| p.duration.max(0)).sum();
    out.first = mine.first().map(|p| p.unix());
    out.first_song = mine.first().map(|p| p.title.clone());
    out.last = mine.last().map(|p| p.unix());
    if let Some(latest) = mine.last().filter(|p| p.album != UNKNOWN_ALBUM) {
        out.album = Some(latest.album.clone());
        out.album_id = latest.album_id.clone();
    }
    out.share = mine.len() as f64 / plays.len() as f64;
    let mut per_day: HashMap<NaiveDate, usize> = HashMap::new();
    for p in &mine {
        *per_day.entry(day_of(p.unix())).or_insert(0) += 1;
    }
    out.days = per_day.len();
    out.biggest_day = per_day
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map(|(d, n)| (*d, *n));
    let key: fn(&Play) -> String = match subject.kind {
        SubjectKind::Artist => charts::artist_key,
        SubjectKind::Album => charts::album_key,
        SubjectKind::Song => charts::track_key,
    };
    let mut counts: HashMap<String, usize> = HashMap::new();
    for p in plays {
        let name = key(p);
        if !name.is_empty() {
            *counts.entry(name).or_insert(0) += 1;
        }
    }
    let own: HashSet<String> = mine.iter().map(key).collect();
    out.of_kind = counts.len();
    out.rank = Some(
        1 + counts
            .iter()
            .filter(|(k, v)| !own.contains(*k) && **v > out.plays)
            .count(),
    );
    out.by_month = months(&mine);
    let all = ChartPeriod {
        span: ChartSpan::All,
        start: f64::NEG_INFINITY,
        end: f64::INFINITY,
    };
    if subject.kind != SubjectKind::Song {
        out.top_songs = charts::top_tracks(&mine, &all, 10, ChartMeasure::Plays);
    }
    if subject.kind == SubjectKind::Artist {
        out.top_albums = charts::top_albums(&mine, &all, 10, ChartMeasure::Plays);
    }
    out
}

/// Plays a month, from the first's month to now, empty months included.
pub fn months(plays: &[Play]) -> Vec<MonthPlays> {
    let Some(first) = plays.iter().map(|p| p.unix()).reduce(f64::min) else {
        return Vec::new();
    };
    let mut buckets: HashMap<NaiveDate, usize> = HashMap::new();
    for p in plays {
        *buckets.entry(month_start(day_of(p.unix()))).or_insert(0) += 1;
    }
    let now = now_unix();
    let mut cursor = month_start(day_of(first.min(now)));
    let last = month_start(day_of(now.max(first)));
    let mut out = Vec::new();
    while cursor <= last {
        out.push(MonthPlays {
            month: cursor,
            plays: buckets.get(&cursor).copied().unwrap_or(0),
        });
        cursor = next_month(cursor);
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mover {
    pub artist: ChartRow,
    pub recent: usize,
    pub before: usize,
}

impl Mover {
    pub fn change(&self) -> i64 {
        self.recent as i64 - self.before as i64
    }
}

/// Artists played more the last thirty days than the thirty before, and less.
pub fn movers(plays: &[Play], days: i64, minimum: usize, limit: usize) -> (Vec<Mover>, Vec<Mover>) {
    let now = now_unix();
    let span = days as f64 * 86_400.0;
    let middle = now - span;
    let start = middle - span;
    let mut tally: HashMap<String, (usize, usize, &Play)> = HashMap::new();
    for p in plays.iter().filter(|p| p.unix() >= start && p.unix() <= now) {
        let name = charts::artist_key(p);
        let e = tally.entry(name).or_insert((0, 0, p));
        if p.unix() >= middle {
            e.0 += 1;
        } else {
            e.1 += 1;
        }
        if p.unix() > e.2.unix() {
            e.2 = p;
        }
    }
    let movers: Vec<Mover> = tally
        .into_iter()
        .map(|(name, (recent, before, latest))| Mover {
            artist: ChartRow {
                id: name,
                title: latest.artist.clone(),
                subtitle: None,
                plays: recent,
                song_id: None,
                album_id: None,
                artist_id: latest.artist_id.clone(),
                cover_art: latest.cover_art.clone(),
                seconds: 0,
            },
            recent,
            before,
        })
        .collect();
    let mut rising: Vec<Mover> = movers
        .iter()
        .filter(|m| m.recent > m.before && m.recent >= minimum)
        .cloned()
        .collect();
    rising.sort_by(|a, b| {
        b.change()
            .cmp(&a.change())
            .then((b.recent, &b.artist.title).cmp(&(a.recent, &a.artist.title)))
    });
    let mut cooling: Vec<Mover> = movers
        .into_iter()
        .filter(|m| m.before > m.recent && m.before >= minimum)
        .collect();
    cooling.sort_by(|a, b| {
        a.change()
            .cmp(&b.change())
            .then((b.before, &b.artist.title).cmp(&(a.before, &a.artist.title)))
    });
    rising.truncate(limit);
    cooling.truncate(limit);
    (rising, cooling)
}

pub fn on_repeat(plays: &[Play], days: i64, minimum: usize, limit: usize) -> Vec<ChartRow> {
    let now = now_unix();
    let period = ChartPeriod {
        span: ChartSpan::Week,
        start: now - days as f64 * 86_400.0,
        end: now + 1.0,
    };
    charts::top_tracks(plays, &period, limit, ChartMeasure::Plays)
        .into_iter()
        .filter(|r| r.plays >= minimum)
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    pub artist: String,
    #[serde(rename = "artistID")]
    pub artist_id: Option<String>,
    pub cover_art: Option<String>,
    pub first_heard: f64,
    pub first_song: String,
    pub plays: usize,
}

/// Artists first heard in the last `days`, most played first; and how many there were.
pub fn new_artists(plays: &[Play], days: i64, limit: usize) -> (Vec<Discovery>, usize) {
    let now = now_unix();
    let since = now - days as f64 * 86_400.0;
    let mut first: HashMap<String, &Play> = HashMap::new();
    let mut latest: HashMap<String, &Play> = HashMap::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for p in plays {
        let name = SearchRanking::normalised(&p.artist);
        if name.is_empty() {
            continue;
        }
        *counts.entry(name.clone()).or_insert(0) += 1;
        if first.get(&name).is_none_or(|f| p.unix() < f.unix()) {
            first.insert(name.clone(), p);
        }
        if latest.get(&name).is_none_or(|l| p.unix() > l.unix()) {
            latest.insert(name, p);
        }
    }
    let mut found: Vec<Discovery> = first
        .iter()
        .filter(|(_, p)| p.unix() >= since && p.unix() <= now)
        .map(|(name, p)| Discovery {
            artist: p.artist.clone(),
            artist_id: latest
                .get(name)
                .and_then(|l| l.artist_id.clone())
                .or_else(|| p.artist_id.clone()),
            cover_art: latest
                .get(name)
                .and_then(|l| l.cover_art.clone())
                .or_else(|| p.cover_art.clone()),
            first_heard: p.unix(),
            first_song: p.title.clone(),
            plays: counts.get(name).copied().unwrap_or(1),
        })
        .collect();
    found.sort_by(|a, b| {
        b.plays.cmp(&a.plays).then(
            b.first_heard
                .partial_cmp(&a.first_heard)
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    let total = found.len();
    found.truncate(limit);
    (found, total)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub date: NaiveDate,
    pub plays: Vec<Play>,
    pub seconds: i64,
    pub artists: Vec<ChartRow>,
}

pub fn day(date: NaiveDate, plays: &[Play]) -> Day {
    let (start, end) = (midnight(date), midnight(date + Duration::days(1)));
    let mut these: Vec<Play> = plays
        .iter()
        .filter(|p| p.unix() >= start && p.unix() < end)
        .cloned()
        .collect();
    these.sort_by(|a, b| a.at.0.partial_cmp(&b.at.0).unwrap_or(std::cmp::Ordering::Equal));
    let period = ChartPeriod {
        span: ChartSpan::Week,
        start,
        end,
    };
    let artists = charts::top_artists(&these, &period, 5, ChartMeasure::Plays);
    Day {
        date,
        seconds: these.iter().map(|p| p.duration.max(0)).sum(),
        plays: these,
        artists,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decade {
    pub start: i64,
    pub plays: usize,
    pub seconds: i64,
}

impl Decade {
    pub fn title(&self) -> String {
        format!("{}s", self.start)
    }
}

/// Each album's year, by id, by name and artist, by name and artist id.
pub struct AlbumYears {
    by_id: HashMap<String, i64>,
    by_name: HashMap<String, i64>,
}

impl AlbumYears {
    pub fn new(albums: &[Album]) -> AlbumYears {
        let mut years = AlbumYears {
            by_id: HashMap::new(),
            by_name: HashMap::new(),
        };
        for album in albums {
            let Some(year) = album
                .original_release_date
                .as_ref()
                .and_then(|d| d.year)
                .or(album.year)
                .filter(|y| *y > 0)
            else {
                continue;
            };
            years.by_id.insert(album.id.clone(), year);
            years
                .by_name
                .insert(Self::key(&album.name, album.artist.as_deref().unwrap_or("")), year);
            if let Some(id) = &album.artist_id {
                years.by_name.insert(Self::key_id(&album.name, id), year);
            }
        }
        years
    }

    pub fn year_of(&self, play: &Play) -> Option<i64> {
        if let Some(y) = play.album_id.as_ref().and_then(|id| self.by_id.get(id)) {
            return Some(*y);
        }
        if play.album == UNKNOWN_ALBUM {
            return None;
        }
        if let Some(y) = play
            .artist_id
            .as_ref()
            .and_then(|id| self.by_name.get(&Self::key_id(&play.album, id)))
        {
            return Some(*y);
        }
        self.by_name.get(&Self::key(&play.album, &play.artist)).copied()
    }

    fn key(album: &str, artist: &str) -> String {
        format!(
            "{}\u{1F}{}",
            SearchRanking::normalised(album),
            SearchRanking::normalised(artist)
        )
    }

    fn key_id(album: &str, artist_id: &str) -> String {
        format!("{}\u{1F}id:{artist_id}", SearchRanking::normalised(album))
    }
}

/// The biggest day of the play log, by ISO date (Swift: the Listening day page).
pub fn biggest_day(plays: &[Play], date: &str) -> Option<Day> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok().map(|d| day(d, plays))
}

pub fn decades(plays: &[Play], albums: &[Album]) -> (Vec<Decade>, usize) {
    let years = AlbumYears::new(albums);
    let mut tally: HashMap<i64, (usize, i64)> = HashMap::new();
    let mut unknown = 0;
    for p in plays {
        let Some(year) = years.year_of(p) else {
            unknown += 1;
            continue;
        };
        let e = tally.entry(year - year % 10).or_insert((0, 0));
        e.0 += 1;
        e.1 += p.duration.max(0);
    }
    let mut keys: Vec<i64> = tally.keys().copied().collect();
    keys.sort_unstable();
    (
        keys.into_iter()
            .map(|k| Decade {
                start: k,
                plays: tally[&k].0,
                seconds: tally[&k].1,
            })
            .collect(),
        unknown,
    )
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Explored {
    pub songs_heard: i64,
    pub songs: i64,
    pub albums_heard: usize,
    pub albums: usize,
    pub artists_heard: usize,
    pub artists: usize,
    pub unplayed: Vec<Album>,
}

impl Explored {
    pub fn song_share(&self) -> f64 {
        if self.songs > 0 {
            (self.songs_heard as f64 / self.songs as f64).min(1.0)
        } else {
            0.0
        }
    }
    pub fn album_share(&self) -> f64 {
        if self.albums > 0 {
            (self.albums_heard as f64 / self.albums as f64).min(1.0)
        } else {
            0.0
        }
    }
    pub fn artist_share(&self) -> f64 {
        if self.artists > 0 {
            (self.artists_heard as f64 / self.artists as f64).min(1.0)
        } else {
            0.0
        }
    }
}

pub fn explored(plays: &[Play], albums: &[Album], favourites: usize, limit: usize) -> Explored {
    let mut out = Explored::default();
    if albums.is_empty() {
        return out;
    }
    let mut songs = HashSet::new();
    let mut album_ids = HashSet::new();
    let mut album_artists: HashMap<String, HashSet<String>> = HashMap::new();
    let mut artist_plays: HashMap<String, usize> = HashMap::new();
    let mut artist_ids: HashMap<String, HashSet<String>> = HashMap::new();
    for p in plays {
        songs.insert(charts::track_key(p));
        if let Some(id) = &p.album_id {
            album_ids.insert(id.clone());
        }
        if p.album != UNKNOWN_ALBUM {
            let names = album_artists.entry(SearchRanking::normalised(&p.album)).or_default();
            names.insert(SearchRanking::normalised(&p.artist));
            if let Some(id) = &p.artist_id {
                names.insert(format!("id:{id}"));
            }
        }
        let artist = SearchRanking::normalised(&p.artist);
        *artist_plays.entry(artist.clone()).or_insert(0) += 1;
        if let Some(id) = &p.artist_id {
            artist_ids.entry(artist).or_default().insert(id.clone());
        }
    }
    let played = |album: &Album| -> bool {
        if album_ids.contains(&album.id) {
            return true;
        }
        let Some(names) = album_artists.get(&SearchRanking::normalised(&album.name)) else {
            return false;
        };
        if album
            .artist_id
            .as_ref()
            .is_some_and(|id| names.contains(&format!("id:{id}")))
        {
            return true;
        }
        names.contains(&SearchRanking::normalised(album.artist.as_deref().unwrap_or("")))
    };
    let mut library_artists = HashSet::new();
    for album in albums {
        out.songs += album.song_count.unwrap_or(0);
        if played(album) {
            out.albums_heard += 1;
        }
        library_artists.insert(SearchRanking::normalised(album.artist.as_deref().unwrap_or("")));
    }
    library_artists.remove("");
    out.albums = albums.len();
    out.artists = library_artists.len();
    out.artists_heard = library_artists
        .iter()
        .filter(|a| artist_plays.get(*a).copied().unwrap_or(0) > 0)
        .count();
    out.songs_heard = (songs.len() as i64).min(out.songs);
    let mut ranked: Vec<(&String, &usize)> = artist_plays.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let mut picked = Vec::new();
    let mut seen = HashSet::new();
    for (artist, _) in ranked.into_iter().take(favourites) {
        let ids = artist_ids.get(artist).cloned().unwrap_or_default();
        let mut theirs: Vec<&Album> = albums
            .iter()
            .filter(|a| {
                a.is_compilation != Some(true)
                    && (SearchRanking::normalised(a.artist.as_deref().unwrap_or("")) == *artist
                        || a.artist_id.as_ref().is_some_and(|id| ids.contains(id)))
                    && !played(a)
            })
            .collect();
        theirs.sort_by_key(|a| {
            std::cmp::Reverse(
                a.original_release_date
                    .as_ref()
                    .and_then(|d| d.year)
                    .or(a.year)
                    .unwrap_or(0),
            )
        });
        for album in theirs {
            if seen.insert(album.id.clone()) {
                picked.push(album.clone());
            }
        }
    }
    picked.truncate(limit);
    out.unplayed = picked;
    out
}

// MARK: Numbers (Swift: `ListeningNumbers`)

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Numbers {
    pub days: i64,
    pub days_listened: usize,
    pub longest_streak: usize,
    pub biggest_day: Option<(NaiveDate, i64)>,
    /// 1 Sunday ... 7 Saturday, as Foundation counts.
    pub favourite_weekday: Option<u32>,
    pub weekday_share: f64,
    pub songs: usize,
    pub artists: usize,
    pub albums: usize,
    pub top_artist: Option<String>,
    pub top_artist_share: f64,
    pub top_ten_share: f64,
    pub night_share: f64,
    pub repeat_share: f64,
    pub new_artists_this_year: usize,
    pub first: Option<f64>,
    pub plays: usize,
    pub seconds: i64,
}

impl Numbers {
    pub fn minutes_per_day(&self) -> i64 {
        if self.days > 0 {
            self.seconds / 60 / self.days
        } else {
            0
        }
    }

    pub fn listened_share(&self) -> f64 {
        if self.days > 0 {
            self.days_listened as f64 / self.days as f64
        } else {
            0.0
        }
    }

    pub fn of(log: &[Play]) -> Numbers {
        let mut out = Numbers::default();
        if log.is_empty() {
            return out;
        }
        out.plays = log.len();
        let mut per_day: HashMap<NaiveDate, i64> = HashMap::new();
        let mut weekdays = [0usize; 8];
        let mut night = 0usize;
        let mut per_song: HashMap<String, usize> = HashMap::new();
        let mut per_artist: HashMap<String, usize> = HashMap::new();
        let mut names: HashMap<String, String> = HashMap::new();
        let mut first_heard: HashMap<String, f64> = HashMap::new();
        let mut albums = HashSet::new();
        let mut first = log[0].unix();
        for p in log {
            let seconds = p.duration.max(0);
            out.seconds += seconds;
            first = first.min(p.unix());
            let local = p.local();
            *per_day.entry(local.date_naive()).or_insert(0) += seconds;
            weekdays[local.weekday().num_days_from_sunday() as usize + 1] += 1;
            let hour = local.hour();
            if hour >= 22 || hour < 5 {
                night += 1;
            }
            let artist = p.artist.to_lowercase();
            let song = if p.song_id.is_empty() {
                format!("{artist}\u{1F}{}", p.title.to_lowercase())
            } else {
                p.song_id.clone()
            };
            *per_song.entry(song).or_insert(0) += 1;
            *per_artist.entry(artist.clone()).or_insert(0) += 1;
            names.entry(artist.clone()).or_insert_with(|| p.artist.clone());
            let e = first_heard.entry(artist.clone()).or_insert(p.unix());
            if p.unix() < *e {
                *e = p.unix();
            }
            albums.insert(format!("{artist}\u{1F}{}", p.album.to_lowercase()));
        }
        out.first = Some(first);
        let today = Local::now().date_naive();
        out.days = (today - day_of(first)).num_days() + 1;
        out.days_listened = per_day.len();
        out.biggest_day = per_day.iter().max_by_key(|(_, s)| **s).map(|(d, s)| (*d, *s));
        let mut days: Vec<NaiveDate> = per_day.keys().copied().collect();
        days.sort_unstable();
        let (mut longest, mut run) = (0, 0);
        let mut previous: Option<NaiveDate> = None;
        for d in days {
            run = if previous.is_some_and(|p| p + Duration::days(1) == d) {
                run + 1
            } else {
                1
            };
            longest = longest.max(run);
            previous = Some(d);
        }
        out.longest_streak = longest;
        let total = log.len() as f64;
        // The most played weekday; a tie takes the first, as Swift's max does.
        let most = (1..8).map(|i| weekdays[i]).max().unwrap_or(0);
        if most > 0 {
            if let Some(top) = (1..8).find(|i| weekdays[*i] == most) {
                out.favourite_weekday = Some(top as u32);
                out.weekday_share = weekdays[top] as f64 / total;
            }
        }
        out.night_share = night as f64 / total;
        out.songs = per_song.len();
        out.artists = per_artist.len();
        out.albums = albums.len();
        out.repeat_share = per_song.values().filter(|c| **c >= 10).sum::<usize>() as f64 / total;
        let mut ranked: Vec<(&String, &usize)> = per_artist.iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(a.1));
        if let Some((name, count)) = ranked.first() {
            out.top_artist = names.get(*name).cloned();
            out.top_artist_share = **count as f64 / total;
        }
        out.top_ten_share = ranked.iter().take(10).map(|(_, c)| **c).sum::<usize>() as f64 / total;
        let year = Local::now().year();
        out.new_artists_this_year = first_heard
            .values()
            .filter(|t| {
                Local
                    .timestamp_opt(**t as i64, 0)
                    .single()
                    .is_some_and(|d| d.year() == year)
            })
            .count();
        out
    }
}

// MARK: Shape (Swift: `ListeningShape`)

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Year {
    pub year: i32,
    pub plays: usize,
    pub seconds: i64,
    pub top_artist: Option<String>,
}

pub fn years(plays: &[Play]) -> Vec<Year> {
    if plays.is_empty() {
        return Vec::new();
    }
    let mut tally: HashMap<i32, (usize, i64, HashMap<String, usize>)> = HashMap::new();
    for p in plays {
        let e = tally.entry(p.local().year()).or_insert((0, 0, HashMap::new()));
        e.0 += 1;
        e.1 += p.duration;
        *e.2.entry(p.artist.clone()).or_insert(0) += 1;
    }
    let first = *tally.keys().min().unwrap();
    let last = (*tally.keys().max().unwrap()).max(Local::now().year());
    (first..=last)
        .map(|year| {
            let e = tally.get(&year);
            let top = e.and_then(|e| {
                e.2.iter()
                    .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                    .map(|(k, _)| k.clone())
            });
            Year {
                year,
                plays: e.map(|e| e.0).unwrap_or(0),
                seconds: e.map(|e| e.1).unwrap_or(0),
                top_artist: top,
            }
        })
        .collect()
}

/// Plays per weekday, Sunday first.
pub fn by_weekday(plays: &[Play]) -> [usize; 7] {
    let mut buckets = [0usize; 7];
    for p in plays {
        buckets[p.local().weekday().num_days_from_sunday() as usize] += 1;
    }
    buckets
}

pub fn seconds_by_day(plays: &[Play]) -> HashMap<NaiveDate, i64> {
    let mut days = HashMap::new();
    for p in plays {
        *days.entry(p.local().date_naive()).or_insert(0) += p.duration;
    }
    days
}

// MARK: Calendar (Swift: `ListeningCalendar`)

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub date: NaiveDate,
    pub column: usize,
    pub row: usize,
    pub seconds: i64,
}

impl Cell {
    pub fn shade(&self) -> usize {
        shade(self.seconds)
    }
}

pub fn shade(seconds: i64) -> usize {
    match seconds {
        s if s < 1 => 0,
        s if s < 1800 => 1,
        s if s < 3600 => 2,
        s if s < 7200 => 3,
        _ => 4,
    }
}

pub struct CalendarYear {
    pub year: i32,
    pub columns: usize,
    pub cells: Vec<Cell>,
}

/// A year as weeks of days, Sunday at the top, up to today.
pub fn calendar_year(year: i32, seconds: &HashMap<NaiveDate, i64>) -> Option<CalendarYear> {
    let january = NaiveDate::from_ymd_opt(year, 1, 1)?;
    let start = january - Duration::days(january.weekday().num_days_from_sunday() as i64);
    let december = NaiveDate::from_ymd_opt(year, 12, 31)?;
    let last = december.min(Local::now().date_naive());
    let mut cells = Vec::new();
    let mut d = start;
    while d <= last {
        if d.year() == year {
            let offset = (d - start).num_days() as usize;
            cells.push(Cell {
                date: d,
                column: offset / 7,
                row: offset % 7,
                seconds: seconds.get(&d).copied().unwrap_or(0),
            });
        }
        d += Duration::days(1);
    }
    let columns = cells.last().map(|c| c.column + 1).unwrap_or(0);
    Some(CalendarYear { year, columns, cells })
}
