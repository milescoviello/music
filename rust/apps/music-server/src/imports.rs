mod apple;
mod matching;
mod spotify;
mod youtube;

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

pub use crate::imports::matching::Library;
use crate::imports::matching::Song;
use crate::names::pattern;

const NAMESPACE: Uuid = Uuid::from_u128(0x2b1f5d3c_8a47_4e2e_b6a1_5c0d9e7f3a21);
/// A song's length when nothing says it: about the middle of a library's.
const TYPICAL_SECONDS: f64 = 215.0;
const MIN_LISTEN_SECONDS: f64 = 30.0;
const DEEPEST_ZIP: usize = 3;
const BIGGEST_FILE: u64 = 1 << 30;
const ZIP_START: &[u8] = b"PK\x03\x04";
const UNKNOWN_ARTIST: &str = "Unknown Artist";

static YOUTUBE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)watch-history\.(json|html?)$"));
static APPLE_ACTIVITY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)Apple Music Play Activity\.csv$"));
static APPLE_DAILY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)Play History Daily Tracks\.csv$"));
static APPLE_LIBRARY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)Apple Music Library Tracks\.json$"));
static APPLE_NAMED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)(Track Play History|Recently Played Tracks)\.csv$"));
static SPOTIFY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)Streaming_?History_?(Audio|music)[^/]*\.json$"));

#[derive(Debug, PartialEq)]
pub enum Failed {
    Unknown(String),
    Broken(String),
}

fn broken(error: impl std::fmt::Display) -> Failed {
    Failed::Broken(error.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Heard {
    Song,
    MusicVideo,
    OtherVideo,
}

#[derive(Debug, Clone)]
struct Play {
    title: String,
    artist: String,
    album: Option<String>,
    at: f64,
    seconds: Option<i64>,
    next_began_after: Option<f64>,
    heard: Heard,
}

type Counts = BTreeMap<&'static str, usize>;

pub struct Upload {
    pub source: &'static str,
    pub counts: Counts,
    plays: Vec<Play>,
}

#[derive(Debug, Serialize)]
pub struct Event {
    id: String,
    kind: &'static str,
    pub at: f64,
    #[serde(rename = "songID")]
    song_id: String,
    title: String,
    artist: String,
    album: String,
    genre: Option<String>,
    duration: i64,
    #[serde(rename = "albumID")]
    album_id: Option<String>,
    #[serde(rename = "artistID")]
    artist_id: Option<String>,
    #[serde(rename = "coverArt")]
    cover: Option<String>,
    source: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    AppleLibrary,
    AppleNamed,
    Spotify,
    YouTube,
    AppleActivity,
    AppleDaily,
}

fn kind_by_name(name: &str) -> Option<Kind> {
    [
        (&APPLE_LIBRARY, Kind::AppleLibrary),
        (&APPLE_NAMED, Kind::AppleNamed),
        (&SPOTIFY, Kind::Spotify),
        (&YOUTUBE, Kind::YouTube),
        (&APPLE_ACTIVITY, Kind::AppleActivity),
        (&APPLE_DAILY, Kind::AppleDaily),
    ]
    .into_iter()
    .find(|(pattern, _)| pattern.is_match(name))
    .map(|(_, kind)| kind)
}

fn has(data: &[u8], within: usize, words: &[&str]) -> bool {
    let head = String::from_utf8_lossy(&data[..data.len().min(within)]);
    words.iter().all(|word| head.contains(word))
}

fn kind(name: &str, data: &[u8]) -> Option<Kind> {
    let lower = name.to_lowercase();
    kind_by_name(name).or_else(|| {
        if lower.ends_with(".json") {
            if has(data, 4096, &["\"ms_played\""]) || has(data, 4096, &["\"msPlayed\""]) {
                Some(Kind::Spotify)
            } else {
                data.trim_ascii_start().starts_with(b"[").then_some(Kind::YouTube)
            }
        } else if lower.ends_with(".html") || lower.ends_with(".htm") {
            has(data, 200_000, &["outer-cell"]).then_some(Kind::YouTube)
        } else if !lower.ends_with(".csv") {
            None
        } else if has(data, 4096, &["Play Duration Milliseconds", "Event Start Timestamp"]) {
            Some(Kind::AppleActivity)
        } else {
            has(data, 4096, &["Track Description", "Play Count"]).then_some(Kind::AppleDaily)
        }
    })
}

fn collect_files(name: String, data: Vec<u8>, depth: usize, files: &mut Vec<(String, Vec<u8>)>) -> Result<(), Failed> {
    if depth == DEEPEST_ZIP || !data.starts_with(ZIP_START) {
        files.push((name, data));
        return Ok(());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(broken)?;
    for at in 0..archive.len() {
        let mut file = archive.by_index(at).map_err(broken)?;
        let name = file.name().to_string();
        let is_wanted = name.to_lowercase().ends_with(".zip") || kind_by_name(&name).is_some();
        if file.is_dir() || file.size() > BIGGEST_FILE || !is_wanted {
            continue;
        }
        let mut inside = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut inside).map_err(broken)?;
        collect_files(name, inside, depth + 1, files)?;
    }
    Ok(())
}

fn plain(data: &[u8]) -> &[u8] {
    data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data)
}

fn entries(data: &[u8], what: &str) -> Result<Vec<Value>, Failed> {
    match serde_json::from_slice(plain(data)).map_err(broken)? {
        Value::Array(entries) => Ok(entries.into_iter().filter(Value::is_object).collect()),
        _ => Err(Failed::Unknown(format!("{what} is not a list"))),
    }
}

pub fn read(name: &str, data: Vec<u8>) -> Result<Upload, Failed> {
    let mut files = Vec::new();
    collect_files(name.to_string(), data, 0, &mut files)?;
    let files: Vec<(Kind, Vec<u8>)> = files
        .into_iter()
        .filter_map(|(name, data)| Some((kind(&name, &data)?, data)))
        .collect();
    let of = |wanted: Kind| {
        files
            .iter()
            .filter(move |(kind, _)| *kind == wanted)
            .map(|(_, data)| data.as_slice())
    };
    let has = |wanted: Kind| of(wanted).next().is_some();
    let (mut plays, mut counts) = (Vec::new(), Counts::new());
    let source = if has(Kind::Spotify) {
        for data in of(Kind::Spotify) {
            plays.extend(spotify::plays(&entries(data, "the Spotify history")?, &mut counts));
        }
        "spotify"
    } else if has(Kind::YouTube) {
        for data in of(Kind::YouTube) {
            plays.extend(youtube::plays(&youtube::entries(data)?, &mut counts));
        }
        "youtube"
    } else if has(Kind::AppleActivity) {
        let mut names = apple::Names::default();
        of(Kind::AppleDaily).for_each(|data| names.add_daily(data));
        of(Kind::AppleNamed).for_each(|data| names.add_named(data));
        of(Kind::AppleLibrary).for_each(|data| names.add_library(data));
        for data in of(Kind::AppleActivity) {
            plays.extend(apple::activity(data, &names, &mut counts));
        }
        "apple"
    } else if has(Kind::AppleDaily) {
        for data in of(Kind::AppleDaily) {
            plays.extend(apple::daily(data, &mut counts));
        }
        "apple"
    } else {
        return Err(Failed::Unknown(
            "no YouTube watch history and no Apple Music play activity in the upload".into(),
        ));
    };
    Ok(Upload { source, counts, plays })
}

impl Upload {
    pub fn events(&self, library: &Library) -> (Vec<Event>, usize) {
        let mut events = Vec::with_capacity(self.plays.len());
        let mut matched = 0;
        for play in &self.plays {
            let song = match play.heard {
                Heard::OtherVideo => youtube::song_of_video(library, play),
                Heard::Song => library.find(&play.artist, &play.title, play.album.as_deref()),
                Heard::MusicVideo => library
                    .find(&play.artist, &play.title, None)
                    .or_else(|| youtube::song_of_video(library, play)),
            };
            if song.is_none() && play.heard == Heard::OtherVideo {
                continue;
            }
            matched += usize::from(song.is_some());
            events.push(self.event(play, song));
        }
        (events, matched)
    }

    /// The id comes from the source, the time and the name, so importing one file twice adds nothing.
    fn event(&self, play: &Play, song: Option<&Song>) -> Event {
        let named = format!(
            "{}|{}|{}|{}",
            self.source,
            play.at.round_ties_even() as i64,
            play.artist,
            play.title
        );
        let whole = play
            .seconds
            .or(song.map(|song| song.duration))
            .filter(|seconds| *seconds != 0)
            .map_or(TYPICAL_SECONDS, |seconds| seconds as f64);
        let ran = play.next_began_after.map_or(whole, |next| whole.min(next));
        let song = song.cloned();
        Event {
            id: Uuid::new_v5(&NAMESPACE, named.as_bytes()).to_string().to_uppercase(),
            kind: "play",
            at: play.at,
            duration: ran as i64,
            source: self.source,
            title: song
                .as_ref()
                .map_or_else(|| play.title.clone(), |song| song.title.clone()),
            artist: song
                .as_ref()
                .map_or_else(|| play.artist.clone(), |song| song.artist.clone()),
            album: song
                .as_ref()
                .and_then(|song| song.album.clone())
                .or_else(|| play.album.clone())
                .unwrap_or_else(|| "Unknown Album".into()),
            genre: song.as_ref().and_then(|song| song.genre.clone()),
            album_id: song.as_ref().and_then(|song| song.album_id.clone()),
            artist_id: song.as_ref().and_then(|song| song.artist_id.clone()),
            cover: song
                .as_ref()
                .and_then(|song| song.album_id.as_ref())
                .map(|id| format!("al-{id}")),
            song_id: song.map_or_else(String::new, |song| song.id),
        }
    }
}

#[cfg(test)]
mod tests;
