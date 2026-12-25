pub mod api;
pub mod beside;
pub mod checksum;
pub mod filling;
mod flac;
pub mod index;
pub mod lrclib;
pub mod saving;
mod tags;
pub mod word_timing;

use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::names::{casefold, pattern};

static STAMP: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\[(\d+):(\d{1,2})(?:[.:](\d{1,3}))?\]"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\[([a-zA-Z#]+):(.*)\]$"));

static PAGE_TOP: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*\d+\s*Contributors?"));
static PAGE_END: LazyLock<Regex> = LazyLock::new(|| pattern(r"(\d+Embed|^Embed)\s*$"));
const PAGE_BETWEEN: &str = "You might also like";
const ALBUM_PAGE: [&str; 3] = [
    "Discographies:",
    "Album History",
    "Don't hesitate and leave EP/album suggestions",
];

pub type Milliseconds = i64;

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub start: Option<Milliseconds>,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SongLyrics {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub lines: Vec<Line>,
}

pub fn normalised(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut keep = |letter: char| {
        if letter.is_alphanumeric() {
            out.push(letter);
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    };
    if text.is_ascii() {
        text.chars()
            .map(|letter| letter.to_ascii_lowercase())
            .for_each(&mut keep);
    } else {
        casefold(text)
            .nfkd()
            .filter(|letter| !is_combining_mark(*letter))
            .for_each(&mut keep);
    }
    out.truncate(out.trim_end().len());
    out
}

pub fn single_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn rows(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').flat_map(|row| row.split('\r')).map(str::trim)
}

/// A line stamped twice is a chorus sung twice and written once; timed lines go in time order. Both
/// are how the library server gives them to the apps.
pub fn lines_of(text: &str) -> Vec<Line> {
    let mut timed: Vec<Line> = Vec::new();
    let mut plain: Vec<Line> = Vec::new();
    for row in rows(text).filter(|row| !HEADER.is_match(row)) {
        let mut rest = row;
        let mut starts = Vec::new();
        while let Some(stamp) = STAMP.captures(rest) {
            starts.push(milliseconds(&stamp));
            rest = rest[stamp[0].len()..].trim_start();
        }
        let words = single_spaced(rest);
        if words.is_empty() {
            continue;
        }
        if starts.is_empty() {
            plain.push(Line { start: None, words });
        } else {
            timed.extend(starts.into_iter().map(|start| Line {
                start: Some(start),
                words: words.clone(),
            }));
        }
    }
    if timed.is_empty() {
        return plain;
    }
    timed.sort_by_key(|line| line.start);
    timed
}

fn milliseconds(stamp: &regex::Captures) -> Milliseconds {
    let number = |at: usize| stamp.get(at).map_or(0, |digits| digits.as_str().parse().unwrap_or(0));
    let fraction = stamp
        .get(3)
        .map_or(0, |digits| format!("{:0<3}", digits.as_str()).parse().unwrap_or(0));
    (number(1) * 60 + number(2)) * 1000 + fraction
}

#[derive(Deserialize)]
struct Stored {
    #[serde(default)]
    synced: Option<bool>,
    #[serde(default)]
    line: Option<Vec<Value>>,
}

/// The first lyric only: several are usually one song in two languages, or timed and untimed copies
/// of the same words. A library made by an older Navidrome has the text itself.
fn stored_lines(stored: &str) -> Vec<Line> {
    let Ok(lyrics) = serde_json::from_str::<Value>(stored) else {
        return stored
            .lines()
            .map(str::trim)
            .filter(|words| !words.is_empty())
            .map(|words| Line {
                start: None,
                words: words.into(),
            })
            .collect();
    };
    let Ok(first) = serde_json::from_value::<Stored>(lyrics[0].clone()) else {
        return Vec::new();
    };
    let is_timed = first.synced.unwrap_or(false);
    first
        .line
        .iter()
        .flatten()
        .filter_map(|line| {
            let words = line["value"].as_str()?.trim();
            (!words.is_empty()).then(|| Line {
                start: line["start"].as_f64().filter(|_| is_timed).map(|start| start as i64),
                words: words.into(),
            })
        })
        .collect()
}

pub fn in_tags(library: &Connection) -> rusqlite::Result<Vec<SongLyrics>> {
    let columns: Vec<String> = library
        .prepare("pragma table_info(media_file)")?
        .query_map([], |row| row.get(1))?
        .collect::<rusqlite::Result<_>>()?;
    let has = |name: &str| columns.iter().any(|column| column == name);
    if !has("lyrics") {
        return Ok(Vec::new());
    }
    let here = if has("missing") { "and missing = 0" } else { "" };
    let mut statement = library.prepare(&format!(
        "select id, title, artist, lyrics from media_file
         where lyrics is not null and lyrics not in ('', '[]') {here}"
    ))?;
    let songs = statement.query_map([], |row| {
        let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
        Ok(SongLyrics {
            id: text(0)?,
            title: text(1)?,
            artist: text(2)?,
            lines: stored_lines(&text(3)?),
        })
    })?;
    songs
        .filter(|song| song.as_ref().map_or(true, |song| !song.lines.is_empty()))
        .collect()
}

fn without_the_page(mut lines: Vec<Line>) -> Vec<Line> {
    if lines
        .iter()
        .any(|line| ALBUM_PAGE.iter().any(|mark| line.words.contains(mark)))
    {
        return Vec::new();
    }
    if let Some(first) = lines.first_mut()
        && let Some(top) = PAGE_TOP.find(&first.words)
    {
        let rest = &first.words[top.end()..];
        first.words = rest.split_once("Lyrics").map_or("", |(_, words)| words).to_string();
    }
    for line in &mut lines {
        if line.words.contains(PAGE_BETWEEN) || line.words.contains("Embed") {
            let words = line.words.replace(PAGE_BETWEEN, "");
            line.words = PAGE_END.replace(&words, "").into_owned();
        }
        line.words = line.words.trim().to_string();
    }
    lines.retain(|line| !line.words.is_empty());
    lines
}

#[cfg(test)]
mod tests;
