//! Every play heard, for Home, Stats, Recap and the mixes. (Swift: `ListeningHistory`,
//! `PlayMerge`, `StoredDate`.)
//!
//! `history.json` beside the app's other data, an array of plays as Swift's Codable wrote it
//! (dates as seconds since 2001), so the Rust app keeps the whole history the Swift app
//! gathered -- imported years included. At most 150,000 plays; saved five seconds after the
//! last change, on a worker, never an older snapshot over a newer one.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

use chrono::{Datelike, Local, TimeZone, Timelike};
use serde::{Deserialize, Serialize};

use music_core::download_catalog::{REFERENCE_OFFSET, SwiftDate};
use music_core::models::Song;

use crate::library_filter::LibraryFilter;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Play {
    #[serde(default = "new_id")]
    pub id: String,
    #[serde(rename = "songID")]
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    pub duration: i64,
    pub at: SwiftDate,
    #[serde(rename = "albumID", default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(rename = "artistID", default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string().to_uppercase()
}

impl Play {
    pub fn unix(&self) -> f64 {
        self.at.unix()
    }

    pub fn local(&self) -> chrono::DateTime<Local> {
        Local
            .timestamp_opt(self.unix() as i64, 0)
            .single()
            .unwrap_or_else(Local::now)
    }
}

/// A date stored as seconds since 1970 where 2001 was meant lands decades ahead: put back.
pub fn repaired(date: SwiftDate, now_unix: f64) -> SwiftDate {
    let slack = 86_400.0;
    if date.unix() - now_unix <= slack {
        return date;
    }
    let as1970 = date.0; // the stored number read as seconds since 1970
    if as1970 - now_unix <= slack {
        SwiftDate(as1970 - REFERENCE_OFFSET)
    } else {
        date
    }
}

/// The same play from two devices: by id; a fresh one is not a twin of one within 90 s of
/// the same song (by id, or by title and artist).
pub const SAME_START: f64 = 90.0;

pub fn revisions(incoming: &[Play], existing: &[Play], differ: impl Fn(&Play, &Play) -> bool) -> Vec<(usize, Play)> {
    let mut held: HashMap<&str, usize> = HashMap::new();
    for (i, p) in existing.iter().enumerate() {
        held.entry(p.id.as_str()).or_insert(i);
    }
    incoming
        .iter()
        .filter_map(|p| {
            held.get(p.id.as_str())
                .filter(|&&i| differ(&existing[i], p))
                .map(|&i| (i, p.clone()))
        })
        .collect()
}

pub fn unseen(incoming: &[Play], existing: &[Play]) -> Vec<Play> {
    let mut ids: HashSet<String> = existing.iter().map(|p| p.id.clone()).collect();
    let keys = |p: &Play| {
        [
            format!("id:{}", p.song_id),
            format!("name:{}\u{1F}{}", p.title.to_lowercase(), p.artist.to_lowercase()),
        ]
    };
    let mut starts: HashMap<String, Vec<f64>> = HashMap::new();
    for p in existing {
        for k in keys(p) {
            starts.entry(k).or_default().push(p.unix());
        }
    }
    let mut fresh = Vec::new();
    for p in incoming {
        if ids.contains(&p.id) {
            continue;
        }
        let twin = keys(p).iter().any(|k| {
            starts
                .get(k)
                .is_some_and(|v| v.iter().any(|t| (t - p.unix()).abs() <= SAME_START))
        });
        if twin {
            continue;
        }
        fresh.push(p.clone());
        ids.insert(p.id.clone());
        for k in keys(p) {
            starts.entry(k).or_default().push(p.unix());
        }
    }
    fresh
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Week,
    Month,
    Year,
    All,
}

impl Window {
    pub fn title(self) -> &'static str {
        match self {
            Window::Week => "Week",
            Window::Month => "Month",
            Window::Year => "Year",
            Window::All => "All Time",
        }
    }

    pub fn start(self) -> Option<chrono::DateTime<Local>> {
        let now = Local::now();
        match self {
            Window::Week => Some(now - chrono::Duration::days(7)),
            Window::Month => now.checked_sub_months(chrono::Months::new(1)),
            Window::Year => now.checked_sub_months(chrono::Months::new(12)),
            Window::All => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    pub name: String,
    pub count: usize,
    pub seconds: i64,
    pub subtitle: Option<String>,
    pub key: String,
}

/// A link from an old song id to the song as it is now (HistoryRepair).
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
    pub cover_art: Option<String>,
}

const LIMIT: usize = 150_000;

struct Saver {
    pending: Mutex<Option<(u64, Vec<Play>)>>,
    wake: Condvar,
}

pub struct ListeningHistory {
    url: PathBuf,
    /// The whole log: what is synced, repaired and counted.
    plays: RwLock<Vec<Play>>,
    /// The chosen library (`App::follow_library`); None while every library is chosen.
    filter: RwLock<Option<Arc<LibraryFilter>>>,
    /// Bumped when `filter` changes, for what keeps figures worked out from `shown`.
    pub filter_generation: AtomicU64,
    loaded: Mutex<bool>,
    loaded_signal: Condvar,
    /// Bumped when plays were relinked or revised: Home's month chart is built again.
    pub relinked: AtomicU64,
    generation: AtomicU64,
    saver: Arc<Saver>,
}

impl ListeningHistory {
    /// Starts loading `history.json` at once, on a worker.
    pub fn new(root: &std::path::Path) -> Arc<Self> {
        let saver = Arc::new(Saver {
            pending: Mutex::new(None),
            wake: Condvar::new(),
        });
        let history = Arc::new(ListeningHistory {
            url: root.join("history.json"),
            plays: RwLock::new(Vec::new()),
            filter: RwLock::new(None),
            filter_generation: AtomicU64::new(0),
            loaded: Mutex::new(false),
            loaded_signal: Condvar::new(),
            relinked: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            saver: saver.clone(),
        });
        let h = history.clone();
        std::thread::Builder::new()
            .name("history load".into())
            .spawn(move || h.load())
            .expect("a thread");
        let url = history.url.clone();
        std::thread::Builder::new()
            .name("history save".into())
            .spawn(move || {
                let mut written = 0u64;
                loop {
                    let mut pending = saver.pending.lock().unwrap();
                    while pending.is_none() {
                        pending = saver.wake.wait(pending).unwrap();
                    }
                    // Five seconds after the last change.
                    loop {
                        let (next, timeout) = saver.wake.wait_timeout(pending, Duration::from_secs(5)).unwrap();
                        pending = next;
                        if timeout.timed_out() {
                            break;
                        }
                    }
                    let Some((generation, plays)) = pending.take() else {
                        continue;
                    };
                    drop(pending);
                    if generation <= written {
                        continue;
                    }
                    written = generation;
                    if let Ok(data) = serde_json::to_vec(&plays) {
                        let temporary = url.with_extension("json.new");
                        if std::fs::write(&temporary, data).is_ok() {
                            let _ = std::fs::rename(&temporary, &url);
                        }
                    }
                }
            })
            .expect("a thread");
        history
    }

    fn load(&self) {
        let now = SwiftDate::now().unix();
        let stored: Vec<Play> = std::fs::read(&self.url)
            .ok()
            .and_then(|d| serde_json::from_slice::<Vec<Play>>(&d).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|mut p| {
                p.at = repaired(p.at, now);
                p
            })
            .collect();
        {
            let mut plays = self.plays.write().unwrap();
            let mut all = stored;
            all.append(&mut plays);
            if all.len() > LIMIT {
                let extra = all.len() - LIMIT;
                all.drain(..extra);
            }
            *plays = all;
            crate::play_counts::set_shared(crate::play_counts::PlayCounts::of_plays(plays.iter()));
        }
        *self.loaded.lock().unwrap() = true;
        self.loaded_signal.notify_all();
    }

    /// Waits until the stored plays are in (from a worker, never the UI thread).
    pub fn wait_loaded(&self) {
        let mut loaded = self.loaded.lock().unwrap();
        while !*loaded {
            loaded = self.loaded_signal.wait(loaded).unwrap();
        }
    }

    pub fn is_loaded(&self) -> bool {
        *self.loaded.lock().unwrap()
    }

    pub fn plays(&self) -> std::sync::RwLockReadGuard<'_, Vec<Play>> {
        self.plays.read().unwrap()
    }

    pub fn set_filter(&self, filter: Option<Arc<LibraryFilter>>) {
        *self.filter.write().unwrap() = filter;
        self.filter_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn filter(&self) -> Option<Arc<LibraryFilter>> {
        self.filter.read().unwrap().clone()
    }

    /// The plays every page and answer reads: the chosen library's, with its copies of the
    /// other library's albums (`LibraryFilter`), or the whole log.
    pub fn shown(&self) -> Vec<Play> {
        let plays = self.plays.read().unwrap();
        match self.filter() {
            None => plays.clone(),
            Some(filter) => plays.iter().filter(|p| filter.holds_play(p)).cloned().collect(),
        }
    }

    pub fn count(&self) -> usize {
        self.plays.read().unwrap().len()
    }

    fn schedule_save(&self) {
        if !self.is_loaded() {
            return;
        }
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let snapshot = self.plays.read().unwrap().clone();
        *self.saver.pending.lock().unwrap() = Some((generation, snapshot));
        self.saver.wake.notify_all();
    }

    pub fn record(&self, song: &Song, at: SwiftDate) {
        {
            let mut plays = self.plays.write().unwrap();
            plays.push(Play {
                id: new_id(),
                song_id: song.id.clone(),
                title: song.title.clone(),
                artist: song.artist.clone().unwrap_or_else(|| "Unknown Artist".into()),
                album: song.album.clone().unwrap_or_else(|| "Unknown Album".into()),
                genre: music_core::genre::song_main_genre(song),
                duration: song.duration.unwrap_or(0),
                at,
                album_id: song.album_id.clone(),
                artist_id: song.primary_artist_id().map(String::from),
                cover_art: song.cover_art.clone(),
            });
            if let Some(play) = plays.last() {
                crate::play_counts::add_shared(play);
            }
            if plays.len() > LIMIT {
                let extra = plays.len() - LIMIT;
                plays.drain(..extra);
            }
        }
        self.schedule_save();
    }

    /// The all-time counts made again from every play (`play_counts`), after a change that
    /// is more than one play added.
    pub fn recount(&self) {
        let counts = crate::play_counts::PlayCounts::of_plays(self.plays.read().unwrap().iter());
        crate::play_counts::set_shared(counts);
    }

    /// Plays from another device or the server: revisions of plays already here, and fresh
    /// ones. Returns how many were new.
    pub fn merge(&self, incoming: &[Play]) -> usize {
        let mut plays = self.plays.write().unwrap();
        let revised = revisions(incoming, &plays, |mine, theirs| {
            mine.song_id != theirs.song_id
                || mine.title != theirs.title
                || mine.artist != theirs.artist
                || mine.album != theirs.album
                || mine.album_id != theirs.album_id
        });
        for (i, mut p) in revised.iter().cloned() {
            if p.song_id == plays[i].song_id {
                p.genre = plays[i].genre.clone();
            }
            plays[i] = p;
        }
        if !revised.is_empty() {
            self.relinked.fetch_add(1, Ordering::SeqCst);
        }
        let fresh = unseen(incoming, &plays);
        let count = fresh.len();
        if count > 0 {
            plays.extend(fresh);
            plays.sort_by(|a, b| a.at.0.partial_cmp(&b.at.0).unwrap_or(std::cmp::Ordering::Equal));
            if plays.len() > LIMIT {
                let extra = plays.len() - LIMIT;
                plays.drain(..extra);
            }
        }
        drop(plays);
        if count > 0 || !revised.is_empty() {
            self.schedule_save();
            self.recount();
        }
        count
    }

    pub fn relink(&self, links: &HashMap<String, Link>) -> usize {
        if links.is_empty() {
            return 0;
        }
        let mut changed = 0;
        {
            let mut plays = self.plays.write().unwrap();
            for p in plays.iter_mut() {
                let Some(link) = links.get(&p.song_id) else {
                    continue;
                };
                let before = p.clone();
                p.song_id = link.song_id.clone();
                p.title = link.title.clone();
                p.artist = link.artist.clone();
                p.album = link.album.clone();
                p.album_id = link.album_id.clone();
                if let Some(a) = &link.artist_id {
                    p.artist_id = Some(a.clone());
                }
                if let Some(c) = &link.cover_art {
                    p.cover_art = Some(c.clone());
                }
                if *p != before {
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.relinked.fetch_add(1, Ordering::SeqCst);
            self.schedule_save();
            self.recount();
        }
        changed
    }

    pub fn regenre(&self, genres: &HashMap<String, String>) -> usize {
        let mut changed = 0;
        {
            let mut plays = self.plays.write().unwrap();
            for p in plays.iter_mut() {
                if let Some(g) = genres.get(&p.song_id)
                    && p.genre.as_deref() != Some(g.as_str())
                {
                    p.genre = Some(g.clone());
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.schedule_save();
        }
        changed
    }

    // MARK: Questions

    pub fn plays_in(&self, window: Window) -> Vec<Play> {
        let plays = self.shown();
        match window.start() {
            None => plays,
            Some(start) => {
                let from = start.timestamp() as f64;
                plays.into_iter().filter(|p| p.unix() >= from).collect()
            }
        }
    }

    fn rank(
        source: &[Play],
        name: impl Fn(&Play) -> String,
        artist: Option<&dyn Fn(&Play) -> String>,
        limit: usize,
    ) -> Vec<Ranked> {
        let mut counts: HashMap<String, (String, Option<String>, usize, i64)> = HashMap::new();
        for p in source {
            let title = name(p);
            if title.is_empty() {
                continue;
            }
            let by = artist.map(|a| a(p));
            let key = match &by {
                Some(b) => format!("{title}\u{1F}{b}"),
                None => title.clone(),
            };
            let e = counts.entry(key).or_insert((title, by, 0, 0));
            e.2 += 1;
            e.3 += p.duration;
        }
        let mut ranked: Vec<Ranked> = counts
            .into_iter()
            .map(|(key, (name, subtitle, count, seconds))| Ranked {
                name,
                count,
                seconds,
                subtitle,
                key,
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.count.cmp(&a.count).then_with(|| {
                (a.name.as_str(), a.subtitle.as_deref().unwrap_or(""))
                    .cmp(&(b.name.as_str(), b.subtitle.as_deref().unwrap_or("")))
            })
        });
        ranked.truncate(limit);
        ranked
    }

    pub fn top_artists(&self, window: Window, limit: usize) -> Vec<Ranked> {
        Self::rank(&self.plays_in(window), |p| p.artist.clone(), None, limit)
    }

    pub fn top_albums(&self, window: Window, limit: usize) -> Vec<Ranked> {
        Self::rank(
            &self.plays_in(window),
            |p| p.album.clone(),
            Some(&|p: &Play| p.artist.clone()),
            limit,
        )
    }

    pub fn top_songs(&self, window: Window, limit: usize) -> Vec<Ranked> {
        Self::rank(
            &self.plays_in(window),
            |p| p.title.clone(),
            Some(&|p: &Play| p.artist.clone()),
            limit,
        )
    }

    pub fn top_genres(&self, window: Window, limit: usize) -> Vec<Ranked> {
        let scoped: Vec<Play> = self
            .plays_in(window)
            .into_iter()
            .filter(|p| p.genre.as_deref().is_some_and(|g| !g.is_empty()))
            .collect();
        Self::rank(&scoped, |p| p.genre.clone().unwrap_or_default(), None, limit)
    }

    pub fn total_seconds(&self, window: Window) -> i64 {
        self.plays_in(window).iter().map(|p| p.duration).sum()
    }

    pub fn plays_by_hour(&self, window: Window) -> [usize; 24] {
        let mut buckets = [0usize; 24];
        for p in self.plays_in(window) {
            buckets[p.local().hour() as usize] += 1;
        }
        buckets
    }

    /// Days in a row with a play, up to today (or yesterday).
    pub fn streak(&self) -> usize {
        let plays = self.shown();
        let days: HashSet<chrono::NaiveDate> = plays.iter().map(|p| p.local().date_naive()).collect();
        if days.is_empty() {
            return 0;
        }
        let mut cursor = Local::now().date_naive();
        if !days.contains(&cursor) {
            let yesterday = cursor.pred_opt().unwrap_or(cursor);
            if !days.contains(&yesterday) {
                return 0;
            }
            cursor = yesterday;
        }
        let mut count = 0;
        while days.contains(&cursor) {
            count += 1;
            cursor = match cursor.pred_opt() {
                Some(d) => d,
                None => break,
            };
        }
        count
    }

    /// Plays per month from the first to now (empty months included).
    pub fn plays_by_month(&self) -> Vec<((i32, u32), usize)> {
        let plays = self.shown();
        let Some(first) = plays.first() else {
            return Vec::new();
        };
        let mut buckets: HashMap<(i32, u32), usize> = HashMap::new();
        for p in plays.iter() {
            let d = p.local();
            *buckets.entry((d.year(), d.month())).or_insert(0) += 1;
        }
        let start = first.local().min(Local::now());
        let now = Local::now();
        let (mut y, mut m) = (start.year(), start.month());
        let mut months = Vec::new();
        while (y, m) <= (now.year(), now.month()) {
            months.push(((y, m), buckets.get(&(y, m)).copied().unwrap_or(0)));
            m += 1;
            if m > 12 {
                m = 1;
                y += 1;
            }
        }
        months
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(id: &str, song: &str, at_unix: f64) -> Play {
        Play {
            id: id.into(),
            song_id: song.into(),
            title: format!("T{song}"),
            artist: "A".into(),
            album: "B".into(),
            genre: None,
            duration: 200,
            at: SwiftDate(at_unix - REFERENCE_OFFSET),
            album_id: None,
            artist_id: None,
            cover_art: None,
        }
    }

    #[test]
    fn the_same_play_from_two_devices_counts_once() {
        let mine = vec![play("1", "s", 1_000_000.0)];
        let theirs = vec![play("2", "s", 1_000_050.0), play("3", "s", 1_000_500.0)];
        let fresh = unseen(&theirs, &mine);
        assert_eq!(fresh.len(), 1, "within 90 s is the same play");
        assert_eq!(fresh[0].id, "3");
    }

    #[test]
    fn its_questions_read_the_chosen_librarys_plays_and_the_log_keeps_every_one() {
        let root = std::env::temp_dir().join(format!("history-filter-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let history = ListeningHistory::new(&root);
        history.wait_loaded();
        let mut here = play("1", "s1", 1_000_000.0);
        here.album_id = Some("a1".into());
        let mut there = play("2", "s2", 1_000_100.0);
        there.album_id = Some("b9".into());
        there.album = "Elsewhere".into();
        history.merge(&[here, there]);

        let library = music_core::models::Album {
            id: "a1".into(),
            name: "B".into(),
            ..Default::default()
        };
        history.set_filter(Some(Arc::new(LibraryFilter::new(&[library]))));
        assert_eq!(history.shown().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["1"]);
        assert_eq!(history.plays_in(Window::All).len(), 1);
        assert_eq!(history.plays().len(), 2, "sync and repair still see every play");

        history.set_filter(None);
        assert_eq!(history.shown().len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_date_stored_from_1970_is_put_back() {
        let now = 1_765_000_000.0; // 2025
        let wrong = SwiftDate(1_700_000_000.0); // seconds since 1970, read as since 2001: 2054
        let fixed = repaired(wrong, now);
        assert!((fixed.unix() - 1_700_000_000.0).abs() < 1.0);
        let right = SwiftDate(1_700_000_000.0 - REFERENCE_OFFSET);
        assert_eq!(repaired(right, now), right);
    }

    #[test]
    fn reads_the_swift_file_shape() {
        let text = r#"[{"id":"E621E1F8-C36C-495A-93FC-0C247A3E6E5F","songID":"s1","title":"Song","artist":"Test Artist","album":"Album","duration":200,"at":800000000.5,"albumID":"al","coverArt":"c"}]"#;
        let plays: Vec<Play> = serde_json::from_str(text).unwrap();
        assert_eq!(plays[0].album_id.as_deref(), Some("al"));
        let again: serde_json::Value = serde_json::to_value(&plays).unwrap();
        assert_eq!(again[0]["songID"], "s1");
        assert_eq!(again[0]["at"], 800000000.5);
    }
}
