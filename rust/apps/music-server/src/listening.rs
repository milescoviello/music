use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::Tz;
use regex::Regex;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::library::live;
use crate::names::{Aliases, pattern};
use crate::numbers::rounded;
use crate::reply::Refused;
use crate::times::ZONE;

const KEPT: Duration = Duration::from_secs(60);
const SAME_START: f64 = 90.0;
/// More starts than this in a minute are a log played back into the server, not listening.
const BURST: usize = 20;
const PERIODS: &str = "today, yesterday, week, month, year, last-year, all";

static NOT_LETTERS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^\p{L}\p{N}_]+"));

#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub at: f64,
    pub song_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
    pub duration: i64,
    pub source: String,
}

#[derive(Deserialize)]
struct DevicePlay {
    at: f64,
    #[serde(rename = "songID")]
    song_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    #[serde(rename = "albumID")]
    album_id: Option<String>,
    #[serde(rename = "artistID")]
    artist_id: Option<String>,
    duration: Option<f64>,
}

pub fn plain(text: &str) -> String {
    NOT_LETTERS.replace_all(&text.to_lowercase(), "").into_owned()
}

impl Play {
    fn key(&self) -> String {
        let named = || plain(&format!("{}|{}", self.artist, self.title));
        self.song_id.clone().filter(|id| !id.is_empty()).unwrap_or_else(named)
    }

    pub fn json(&self) -> Value {
        json!({
            "at": self.at,
            "song": {"id": self.song_id, "title": self.title, "artist": self.artist, "album": self.album,
                     "albumId": self.album_id, "artistId": self.artist_id, "duration": self.duration},
            "source": self.source,
        })
    }
}

fn device_plays(path: &std::path::Path) -> rusqlite::Result<Vec<Play>> {
    let log = live(path)?;
    let mut statement = log.prepare("select device, body from events where kind = 'play'")?;
    let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let mut plays = Vec::new();
    for row in rows {
        let (source, body) = row?;
        let Ok(play) = serde_json::from_str::<DevicePlay>(&body) else {
            continue;
        };
        plays.push(Play {
            at: play.at,
            song_id: play.song_id,
            title: play.title.unwrap_or_default(),
            artist: play.artist.unwrap_or_default(),
            album: play.album.unwrap_or_default(),
            album_id: play.album_id,
            artist_id: play.artist_id,
            duration: play.duration.unwrap_or(0.0) as i64,
            source,
        });
    }
    Ok(plays)
}

fn server_plays(library: &Connection) -> rusqlite::Result<Vec<Play>> {
    let query = "select s.submission_time, m.id, m.title, m.artist, m.album, m.album_id, m.artist_id, m.duration
         from scrobbles s join media_file m on m.id = s.media_file_id";
    library
        .prepare(query)?
        .query_map([], |row| {
            let text = |at: usize| row.get::<_, Option<String>>(at);
            Ok(Play {
                at: row.get(0)?,
                song_id: text(1)?,
                title: text(2)?.unwrap_or_default(),
                artist: text(3)?.unwrap_or_default(),
                album: text(4)?.unwrap_or_default(),
                album_id: text(5)?,
                artist_id: text(6)?,
                duration: row.get::<_, Option<f64>>(7)?.unwrap_or(0.0) as i64,
                source: "server".into(),
            })
        })?
        .collect()
}

pub fn merged(mut devices: Vec<Play>, mut server: Vec<Play>) -> Vec<Play> {
    let by_time = |a: &Play, b: &Play| a.at.total_cmp(&b.at);
    server.sort_by(by_time);
    devices.sort_by(by_time);
    let mut starts: HashMap<String, Vec<f64>> = HashMap::new();
    let mut kept: Vec<Play> = Vec::new();
    for play in server.into_iter().chain(devices) {
        let starts = starts.entry(play.key()).or_default();
        if starts.iter().all(|start| (play.at - start).abs() > SAME_START) {
            starts.push(play.at);
            kept.push(play);
        }
    }
    kept.sort_by(by_time);
    let minute = |play: &Play| (play.at / 60.0).floor() as i64;
    let mut in_minute: HashMap<i64, usize> = HashMap::new();
    for play in &kept {
        *in_minute.entry(minute(play)).or_default() += 1;
    }
    kept.retain(|play| in_minute[&minute(play)] <= BURST);
    kept
}

pub type Plays = Arc<Vec<Play>>;

pub struct Listening {
    log: PathBuf,
    library: PathBuf,
    kept: Mutex<Option<(Instant, Plays)>>,
}

impl Listening {
    pub fn new(log: PathBuf, library: PathBuf) -> Listening {
        Listening {
            log,
            library,
            kept: Mutex::default(),
        }
    }

    pub fn plays(&self) -> Result<Plays, Refused> {
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, plays)) = &*kept
            && at.elapsed() < KEPT
        {
            return Ok(plays.clone());
        }
        let plays = Arc::new(merged(device_plays(&self.log)?, server_plays(&live(&self.library)?)?));
        *kept = Some((Instant::now(), plays.clone()));
        Ok(plays)
    }
}

#[derive(Debug, PartialEq)]
pub struct Period {
    pub from: f64,
    pub to: f64,
    pub label: String,
}

fn seconds(moment: NaiveDateTime) -> f64 {
    let an_hour_on = moment + chrono::TimeDelta::hours(1);
    let moment = ZONE
        .from_local_datetime(&moment)
        .earliest()
        .or_else(|| ZONE.from_local_datetime(&an_hour_on).earliest())
        .unwrap_or_else(|| ZONE.from_utc_datetime(&moment));
    moment.timestamp_micros() as f64 / 1e6
}

fn day(text: &str) -> Result<NaiveDateTime, Refused> {
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").map(|date| date.and_time(NaiveTime::MIN));
    let moment = date.or_else(|_| text.parse::<NaiveDateTime>());
    moment.map_err(|_| Refused::new(400, format!("not a date: {text:?}; dates are YYYY-MM-DD")))
}

/// Days are counted on the wall clock, so a week with a clock change in it is still seven days.
pub fn period(name: &str, start: Option<&str>, end: Option<&str>, now: DateTime<Tz>) -> Result<Period, Refused> {
    let now = now.naive_local();
    let midnight = now.date().and_time(NaiveTime::MIN);
    let new_year =
        |year: i32| NaiveDate::from_ymd_opt(year, 1, 1).map_or(midnight, |date| date.and_time(NaiveTime::MIN));
    let beginning = new_year(2000);
    let before = |moment: NaiveDateTime, days: u64| moment.checked_sub_days(Days::new(days)).unwrap_or(beginning);
    let (from, to, label) = if start.is_some() || end.is_some() {
        let to = end
            .map(day)
            .transpose()?
            .and_then(|end| end.checked_add_days(Days::new(1)));
        (
            start.map(day).transpose()?.unwrap_or(beginning),
            to.unwrap_or(now),
            format!("{} to {}", start.unwrap_or("the start"), end.unwrap_or("now")),
        )
    } else {
        let (from, to) = match name {
            "today" => (midnight, now),
            "yesterday" => (before(midnight, 1), midnight),
            "week" => (before(now, 7), now),
            "month" => (before(now, 30), now),
            "year" => (new_year(now.year()), now),
            "last-year" => (new_year(now.year() - 1), new_year(now.year())),
            "all" => (beginning, now),
            _ => {
                let why = format!("period is one of {PERIODS}, or start/end dates");
                return Err(Refused::new(400, why));
            }
        };
        (from, to, name.to_string())
    };
    Ok(Period {
        from: seconds(from),
        to: seconds(to),
        label,
    })
}

struct Tally<K> {
    places: HashMap<K, usize>,
    counts: Vec<(K, i64)>,
}

impl<K: Clone + Eq + Hash> Tally<K> {
    fn of(items: impl IntoIterator<Item = K>) -> Tally<K> {
        let mut tally = Tally {
            places: HashMap::new(),
            counts: Vec::new(),
        };
        for item in items {
            let place = *tally.places.entry(item.clone()).or_insert_with(|| {
                tally.counts.push((item, 0));
                tally.counts.len() - 1
            });
            tally.counts[place].1 += 1;
        }
        tally
    }

    fn get(&self, item: &K) -> i64 {
        self.places.get(item).map_or(0, |place| self.counts[*place].1)
    }

    fn len(&self) -> usize {
        self.counts.len()
    }

    fn most(&self, count: usize) -> Vec<(K, i64)> {
        let mut counts = self.counts.clone();
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        counts.truncate(count);
        counts
    }
}

struct Artists<'a>(HashMap<&'a str, String>);

impl<'a> Artists<'a> {
    fn of(aliases: &Aliases, plays: impl IntoIterator<Item = &'a Play>) -> Artists<'a> {
        let mut artists = HashMap::new();
        for play in plays {
            artists
                .entry(play.artist.as_str())
                .or_insert_with(|| who(aliases, &play.artist));
        }
        Artists(artists)
    }

    fn who(&self, play: &Play) -> &str {
        &self.0[play.artist.as_str()]
    }

    fn names(&self, plays: &[&'a Play]) -> HashMap<&str, &'a str> {
        let mut seen: HashMap<&str, Vec<&str>> = HashMap::new();
        for play in plays {
            seen.entry(self.who(play)).or_default().push(&play.artist);
        }
        seen.into_iter()
            .map(|(who, names)| (who, Tally::of(names).most(1).first().map_or("", |(name, _)| *name)))
            .collect()
    }
}

fn who(aliases: &Aliases, artist: &str) -> String {
    aliases.other_name(plain(artist))
}

fn minutes(seconds: i64) -> i64 {
    (seconds as f64 / 60.0).round_ties_even() as i64
}

fn local_date(at: f64) -> Option<NaiveDate> {
    Some(ZONE.timestamp_opt(at.floor() as i64, 0).earliest()?.date_naive())
}

pub fn stats(aliases: &Aliases, plays: &[Play], from: f64, to: f64, top: usize) -> Value {
    let chosen: Vec<&Play> = plays.iter().filter(|play| from <= play.at && play.at < to).collect();
    let known = Artists::of(aliases, chosen.iter().copied());
    let names = known.names(&chosen);
    let artists = Tally::of(chosen.iter().map(|play| known.who(play)));
    let albums = Tally::of(chosen.iter().map(|play| (play.album.as_str(), names[known.who(play)])));
    let songs = Tally::of(chosen.iter().map(|play| play.key()));
    let days: HashSet<NaiveDate> = chosen.iter().filter_map(|play| local_date(play.at)).collect();
    let seconds: i64 = chosen.iter().map(|play| play.duration).sum();
    let time_with = |artist: &str| {
        let theirs = chosen.iter().filter(|play| known.who(play) == artist);
        minutes(theirs.map(|play| play.duration).sum())
    };
    let first_of = |key: &str| chosen.iter().find(|play| play.key() == key);
    let top_songs = songs.most(top).into_iter().filter_map(|(key, plays)| {
        let play = first_of(&key)?;
        Some(json!({"id": play.song_id, "title": play.title, "artist": play.artist, "album": play.album, "plays": plays}))
    });
    json!({
        "from": from, "to": to, "plays": chosen.len(), "minutes": minutes(seconds),
        "hours": rounded(seconds as f64 / 3600.0, 1), "days": days.len(), "artists": artists.len(),
        "songs": songs.len(),
        "topArtists": artists.most(top).into_iter()
            .map(|(artist, plays)| json!({"name": names[artist], "plays": plays, "minutes": time_with(artist)}))
            .collect::<Vec<_>>(),
        "topAlbums": albums.most(top).into_iter()
            .map(|((album, artist), plays)| json!({"name": album, "artist": artist, "plays": plays}))
            .collect::<Vec<_>>(),
        "topSongs": top_songs.collect::<Vec<_>>(),
    })
}

pub enum About<'a> {
    Artist(&'a str),
    Album(&'a str),
    Song(&'a str),
}

pub fn about(aliases: &Aliases, plays: &[Play], wanted: &About) -> Result<Value, Refused> {
    let (About::Artist(name) | About::Album(name) | About::Song(name)) = wanted;
    let named = plain(name);
    if named.is_empty() {
        return Err(Refused::new(400, "name an artist, album or song"));
    }
    let is_id = |id: &Option<String>| id.as_deref() == Some(*name);
    let (artist, artists) = (who(aliases, name), Artists::of(aliases, plays));
    let chosen: Vec<&Play> = plays
        .iter()
        .filter(|play| match wanted {
            About::Artist(_) => artists.who(play) == artist || is_id(&play.artist_id),
            About::Album(_) => plain(&play.album) == named || is_id(&play.album_id),
            About::Song(_) => plain(&play.title) == named || is_id(&play.song_id),
        })
        .collect();
    let (Some(first), Some(last)) = (chosen.first(), chosen.last()) else {
        return Ok(json!({"plays": 0}));
    };
    let mut by_year: BTreeMap<String, i64> = BTreeMap::new();
    for date in chosen.iter().filter_map(|play| local_date(play.at)) {
        *by_year.entry(date.year().to_string()).or_default() += 1;
    }
    let rank = matches!(wanted, About::Artist(_)).then(|| {
        let counted = Tally::of(plays.iter().map(|play| artists.who(play)));
        let ahead = counted.counts.iter().filter(|(_, plays)| *plays > chosen.len() as i64);
        ahead.count() + 1
    });
    let top_songs = (!matches!(wanted, About::Song(_))).then(|| {
        let titles = Tally::of(chosen.iter().map(|play| play.title.as_str())).most(10);
        let titles = titles
            .into_iter()
            .map(|(title, plays)| json!({"title": title, "plays": plays}));
        titles.collect::<Vec<_>>()
    });
    Ok(json!({
        "plays": chosen.len(), "minutes": minutes(chosen.iter().map(|play| play.duration).sum()),
        "first": first.json(), "last": last.json(), "byYear": by_year, "rank": rank, "topSongs": top_songs,
    }))
}

const ARTIST_MARKS: [i64; 10] = [100, 250, 500, 1000, 1500, 2000, 2500, 3000, 4000, 5000];
const SONG_MARKS: [i64; 6] = [50, 100, 200, 300, 400, 500];
const HOURS_MARK: i64 = 250;

fn crossed(marks: &[i64], was: i64, is: i64) -> impl Iterator<Item = i64> {
    marks.iter().copied().filter(move |mark| was < *mark && *mark <= is)
}

pub fn milestones(aliases: &Aliases, before: &[Play], after: &[Play]) -> Vec<Value> {
    let known = Artists::of(aliases, before.iter().chain(after));
    let songs = |plays: &[Play]| Tally::of(plays.iter().map(|play| (play.title.clone(), play.artist.clone())));
    let hours = |plays: &[Play]| plays.iter().map(|play| play.duration).sum::<i64>() / 3600;
    let mut found = Vec::new();
    let was = Tally::of(before.iter().map(|play| known.who(play)));
    for (artist, plays) in Tally::of(after.iter().map(|play| known.who(play))).counts {
        for mark in crossed(&ARTIST_MARKS, was.get(&artist), plays) {
            let theirs: Vec<&Play> = after.iter().filter(|play| known.who(play) == artist).collect();
            found.push(json!({"kind": "artist", "name": known.names(&theirs)[artist], "plays": mark}));
        }
    }
    let was = songs(before);
    for (song, plays) in &songs(after).counts {
        for mark in crossed(&SONG_MARKS, was.get(song), *plays) {
            found.push(json!({"kind": "song", "title": song.0, "artist": song.1, "plays": mark}));
        }
    }
    let next = (hours(before) / HOURS_MARK + 1) * HOURS_MARK;
    found.extend(
        (next..=hours(after))
            .step_by(HOURS_MARK as usize)
            .map(|hours| json!({"kind": "hours", "hours": hours})),
    );
    found
}

#[cfg(test)]
mod tests;
