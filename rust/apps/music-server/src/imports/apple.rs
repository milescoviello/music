use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use chrono::{DateTime, NaiveDate, Timelike};
use regex::Regex;
use serde_json::Value;

use super::{Counts, Heard, MIN_LISTEN_SECONDS, Play, UNKNOWN_ARTIST, entries, plain};
use crate::names::{fold, pattern};
use crate::times::{iso, seconds};

const RESUMED_AT_SECONDS: f64 = 5.0;
const RESUMED_WITHIN_SECONDS: f64 = 6.0 * 3600.0;
const DRAGGED_WITHIN_SECONDS: f64 = 60.0;
const OVERLAP_SECONDS: f64 = -60.0;
const DRAGGED: &str = "SCRUB_BEGIN";
const NOON: u32 = 12;
const BETWEEN_PLAYS_SECONDS: f64 = 240.0;

static NUMBERS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\d+"));

type Artists = BTreeSet<String>;
type ByTitle = HashMap<String, Artists>;

struct Table<'a> {
    reader: csv::Reader<&'a [u8]>,
    columns: HashMap<String, usize>,
}

struct Row<'a> {
    columns: &'a HashMap<String, usize>,
    fields: csv::ByteRecord,
}

impl Table<'_> {
    fn new(data: &[u8]) -> Table<'_> {
        let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(plain(data));
        let columns = reader.byte_headers().map_or_else(
            |_| HashMap::new(),
            |headers| {
                let name = |(at, name): (usize, &[u8])| (String::from_utf8_lossy(name).into_owned(), at);
                headers.iter().enumerate().map(name).collect()
            },
        );
        Table { reader, columns }
    }

    fn each(mut self, mut take: impl FnMut(Row)) {
        let mut fields = csv::ByteRecord::new();
        while self.reader.read_byte_record(&mut fields).unwrap_or(false) {
            take(Row {
                columns: &self.columns,
                fields: fields.clone(),
            });
        }
    }
}

impl Row<'_> {
    fn first(&self, names: &[&str]) -> String {
        names
            .iter()
            .filter_map(|name| self.fields.get(*self.columns.get(*name)?))
            .find(|field| !field.is_empty())
            .map_or_else(String::new, |field| String::from_utf8_lossy(field).into_owned())
    }

    fn number(&self, name: &str) -> Option<f64> {
        let text = self.first(&[name]);
        if text.is_empty() {
            return Some(0.0);
        }
        text.trim().parse().ok().filter(|number: &f64| number.is_finite())
    }

    fn hours(&self) -> Vec<u32> {
        let text = self.first(&["Hours"]);
        NUMBERS
            .find_iter(&text)
            .filter_map(|hour| hour.as_str().parse().ok())
            .collect()
    }
}

fn readings(described: &str) -> Vec<(String, String)> {
    described
        .match_indices(" - ")
        .map(|(at, dash)| (described[..at].trim(), described[at + dash.len()..].trim()))
        .filter(|(artist, title)| !artist.is_empty() && !title.is_empty() && *artist != "N/A")
        .map(|(artist, title)| (fold(title), artist.to_string()))
        .collect()
}

/// Apple's play activity names a song and its album but not its artist, who is looked for in the
/// rest of the export.
#[derive(Default)]
pub struct Names {
    of_hour: HashMap<(String, u32), ByTitle>,
    of_day: HashMap<String, ByTitle>,
    anywhere: ByTitle,
    on_album: HashMap<(String, String), Artists>,
    album: HashMap<String, Artists>,
}

fn field(song: &Value, name: &str) -> String {
    song[name].as_str().unwrap_or("").trim().to_string()
}

impl Names {
    pub fn add_daily(&mut self, data: &[u8]) {
        Table::new(data).each(|row| {
            let day = row.first(&["Date Played"]);
            let hours = row.hours();
            for (title, artist) in readings(&row.first(&["Track Description"])) {
                let add = |titles: &mut ByTitle| {
                    titles.entry(title.clone()).or_default().insert(artist.clone());
                };
                add(&mut self.anywhere);
                add(self.of_day.entry(day.clone()).or_default());
                for hour in &hours {
                    add(self.of_hour.entry((day.clone(), *hour)).or_default());
                }
            }
        });
    }

    pub fn add_named(&mut self, data: &[u8]) {
        Table::new(data).each(|row| {
            for (title, artist) in readings(&row.first(&["Track Description", "Track Name"])) {
                self.anywhere.entry(title).or_default().insert(artist);
            }
        });
    }

    pub fn add_library(&mut self, data: &[u8]) {
        for song in entries(data, "the Apple Music library").unwrap_or_default() {
            let (title, album) = (fold(&field(&song, "Title")), fold(&field(&song, "Album")));
            let artist = field(&song, "Artist");
            let album_artist = Some(field(&song, "Album Artist"))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| artist.clone());
            if !title.is_empty() && !artist.is_empty() {
                let slot = (title, album.clone());
                self.on_album.entry(slot).or_default().insert(artist);
            }
            if !album.is_empty() && !album_artist.is_empty() {
                self.album.entry(album).or_default().insert(album_artist);
            }
        }
    }

    fn artist(&self, title: &str, album: Option<&str>, at: f64, end: f64) -> Option<String> {
        let title = fold(title).trim().to_string();
        let album = fold(album.unwrap_or("")).trim().to_string();
        let (mut that_hour, mut that_day) = (Artists::new(), Artists::new());
        for moment in [at, end] {
            let moment = DateTime::from_timestamp(moment.floor() as i64, 0)?;
            let day = moment.format("%Y%m%d").to_string();
            let of_day = self.of_day.get(&day).and_then(|titles| titles.get(&title));
            that_day.extend(of_day.into_iter().flatten().cloned());
            let of_hour = self
                .of_hour
                .get(&(day, moment.hour()))
                .and_then(|titles| titles.get(&title));
            that_hour.extend(of_hour.into_iter().flatten().cloned());
        }
        let nobody = Artists::new();
        let album_artists = self.album.get(&album).unwrap_or(&nobody);
        let on_album: BTreeSet<String> = album_artists.iter().map(|name| fold(name)).collect();
        [
            &that_hour,
            self.on_album.get(&(title.clone(), album)).unwrap_or(&nobody),
            &that_day,
            self.anywhere.get(&title).unwrap_or(&nobody),
            album_artists,
        ]
        .into_iter()
        .find_map(|found| {
            let names: BTreeMap<String, &String> = found.iter().map(|name| (fold(name), name)).collect();
            let mut named = if names.len() > 1 {
                names.into_iter().filter(|(name, _)| on_album.contains(name)).collect()
            } else {
                names
            };
            match named.len() {
                1 => named.pop_first().map(|(_, name)| name.clone()),
                _ => None,
            }
        })
    }
}

struct Listen {
    title: String,
    album: Option<String>,
    artist: String,
    album_artist: String,
    at: f64,
    end: f64,
    listened: f64,
    length: f64,
    from: f64,
    to: f64,
    why: String,
}

fn listen(row: &Row) -> Option<Listen> {
    let title = row.first(&["Song Name", "Content Name", "Track Name"]);
    if title.is_empty() {
        return None;
    }
    let listened = row.number("Play Duration Milliseconds")?.trunc() / 1000.0;
    let end = iso(&row.first(&["Event End Timestamp"]));
    let at =
        iso(&row.first(&["Event Start Timestamp", "Event Received Timestamp"])).or(end.map(|end| end - listened))?;
    Some(Listen {
        title,
        album: Some(row.first(&["Album Name", "Container Album Name"])).filter(|album| !album.is_empty()),
        artist: row.first(&["Artist Name"]),
        album_artist: row.first(&["Container Artist Name"]),
        at,
        end: end.unwrap_or(at + listened),
        listened,
        length: row.number("Media Duration In Milliseconds")?.trunc() / 1000.0,
        from: row.number("Start Position In Milliseconds")? / 1000.0,
        to: row.number("End Position In Milliseconds")? / 1000.0,
        why: row.first(&["End Reason Type"]),
    })
}

fn goes_on(before: &Listen, next: &Listen) -> bool {
    let gap = next.at - before.end;
    let is_resumed = next.from > RESUMED_AT_SECONDS
        && (next.from - before.to).abs() <= RESUMED_AT_SECONDS
        && (OVERLAP_SECONDS..=RESUMED_WITHIN_SECONDS).contains(&gap);
    is_resumed || (before.why == DRAGGED && (OVERLAP_SECONDS..=DRAGGED_WITHIN_SECONDS).contains(&gap))
}

fn joined(rows: Vec<Listen>) -> Vec<Listen> {
    let mut listens: Vec<Listen> = Vec::with_capacity(rows.len());
    let mut last: HashMap<(String, Option<String>), usize> = HashMap::new();
    for row in rows {
        let song = (row.title.clone(), row.album.clone());
        let before = last.get(&song).map(|at| &mut listens[*at]);
        if let Some(before) = before.filter(|before| goes_on(before, &row)) {
            before.listened += row.listened;
            (before.end, before.to, before.why) = (row.end, row.to, row.why);
        } else {
            last.insert(song, listens.len());
            listens.push(row);
        }
    }
    listens
}

/// A phone left paused overnight can count the night, so a listen is never longer than its song.
fn seconds_heard(listen: &Listen) -> Option<i64> {
    let has_length = listen.length != 0.0;
    let heard = if has_length {
        listen.listened.min(listen.length)
    } else {
        listen.listened
    };
    (heard >= MIN_LISTEN_SECONDS || (has_length && heard >= listen.length / 2.0)).then_some(heard as i64)
}

/// Only a PLAY_END is a listen: a PLAY_START has run no time yet, and a LYRIC_DISPLAY is the words
/// shown during a play with a row of its own.
pub fn activity(data: &[u8], names: &Names, counts: &mut Counts) -> Vec<Play> {
    let [mut read, mut not_plays, mut too_short, mut no_artist] = [0; 4];
    let mut rows = Vec::new();
    Table::new(data).each(|row| {
        read += 1;
        let event = row.first(&["Event Type"]);
        if event.is_empty() || event == "PLAY_END" {
            rows.extend(listen(&row));
        } else {
            not_plays += 1;
        }
    });
    rows.sort_by(|a, b| a.at.total_cmp(&b.at));
    let pieces = rows.len();
    let listens = joined(rows);
    let joined = pieces - listens.len();
    let mut plays = Vec::with_capacity(listens.len());
    for listen in listens {
        let Some(seconds) = seconds_heard(&listen) else {
            too_short += 1;
            continue;
        };
        let named = |name: &str| Some(name.to_string()).filter(|name| !name.is_empty());
        let artist = named(&listen.artist)
            .or_else(|| names.artist(&listen.title, listen.album.as_deref(), listen.at, listen.end))
            .or_else(|| named(&listen.album_artist));
        no_artist += usize::from(artist.is_none());
        plays.push(Play {
            title: listen.title,
            artist: artist.unwrap_or_else(|| UNKNOWN_ARTIST.into()),
            album: listen.album,
            at: listen.at,
            seconds: Some(seconds),
            next_began_after: None,
            heard: Heard::Song,
        });
    }
    for (name, count) in [
        ("read", read),
        ("notPlays", not_plays),
        ("joined", joined),
        ("tooShort", too_short),
        ("noArtist", no_artist),
    ] {
        *counts.entry(name).or_default() += count;
    }
    plays
}

pub fn daily(data: &[u8], counts: &mut Counts) -> Vec<Play> {
    let mut plays = Vec::new();
    let mut read = 0;
    Table::new(data).each(|row| {
        read += 1;
        plays.extend(day_of_a_track(&row).unwrap_or_default());
    });
    *counts.entry("read").or_default() += read;
    plays
}

fn day_of_a_track(row: &Row) -> Option<Vec<Play>> {
    let described = row.first(&["Track Description"]);
    let (artist, title) = described
        .split_once(" - ")
        .filter(|(_, title)| !title.is_empty())
        .unwrap_or(("", &described));
    let artist = Some(artist.trim())
        .filter(|artist| !artist.is_empty())
        .unwrap_or(UNKNOWN_ARTIST);
    let day = NaiveDate::parse_from_str(&row.first(&["Date Played"]), "%Y%m%d").ok()?;
    let midnight = seconds(day.and_hms_opt(0, 0, 0)?);
    let count = (row.number("Play Count")? as i64).max(1);
    let together = row.number("Play Duration Milliseconds")?.trunc() / 1000.0;
    let hours = Some(row.hours())
        .filter(|hours| !hours.is_empty())
        .unwrap_or_else(|| vec![NOON]);
    let play = |(at, hour): (i64, &u32)| Play {
        title: title.trim().into(),
        artist: artist.into(),
        album: None,
        at: midnight + *hour as f64 * 3600.0 + at as f64 * BETWEEN_PLAYS_SECONDS,
        seconds: (together != 0.0).then_some((together / count as f64) as i64),
        next_began_after: None,
        heard: Heard::Song,
    };
    Some((0..count).zip(hours.iter().cycle()).map(play).collect())
}
