use std::collections::HashMap;
use std::sync::LazyLock;

use chrono::NaiveDateTime;
use html_escape::decode_html_entities;
use regex::Regex;
use serde_json::Value;

use super::{Counts, Failed, Heard, Library, MIN_LISTEN_SECONDS, Play, Song, UNKNOWN_ARTIST, plain};
use crate::names::pattern;
use crate::times::{seconds, when};

const MADE_BY_YOUTUBE: &str = " - Topic";

static MADE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*-\s*Topic$"));
static OF_A_VIDEO: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?ix)\s*[(\[【][^)\]】]*
          \b(official|lyrics?|audio|video|visuali[sz]er|mv|m/v|hd|4k|hq|live|performance|remaster(ed)?)\b
          [^)\]】]*[)\]】]",
    )
});
static OF_A_CHANNEL: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\s*(official|music|ch\.|channel)\s*$"));

static HEADER: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?s)mdl-typography--title">(.*?)<br"#));
static BODY: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?s)mdl-typography--body-1">(.*?)</div>"#));
static LINK: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?s)<a href="([^"]*)">(.*?)</a>"#));
static CHANNEL: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?s)^\s*<a href="[^"]*">(.*?)</a>"#));
static DETAILS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)Details:</b>(.*?)(?:<b>|</div>)"));
static BREAK: LazyLock<Regex> = LazyLock::new(|| pattern(r"<br\s*/?>"));
static TAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"<[^>]+>"));

static STAMP: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(.*\d)\s*(?:(AM|PM)\s+)?([A-Z]{1,5}|(?:GMT|UTC)[+-]\d{1,2}(?::?\d\d)?)$"));
static OFFSET: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:GMT|UTC)([+-])(\d{1,2}):?(\d\d)?$"));
const STAMP_FORMATS: [&str; 4] = [
    "%b %d, %Y, %I:%M:%S %p",
    "%d %b %Y, %H:%M:%S",
    "%b %d, %Y, %H:%M:%S",
    "%Y-%m-%d, %H:%M:%S",
];
const ZONE_HOURS: [(&str, f64); 34] = [
    ("UTC", 0.0),
    ("GMT", 0.0),
    ("Z", 0.0),
    ("EST", -5.0),
    ("EDT", -4.0),
    ("CST", -6.0),
    ("CDT", -5.0),
    ("MST", -7.0),
    ("MDT", -6.0),
    ("PST", -8.0),
    ("PDT", -7.0),
    ("AKST", -9.0),
    ("AKDT", -8.0),
    ("HST", -10.0),
    ("AST", -4.0),
    ("ADT", -3.0),
    ("NST", -3.5),
    ("NDT", -2.5),
    ("BST", 1.0),
    ("WET", 0.0),
    ("WEST", 1.0),
    ("CET", 1.0),
    ("CEST", 2.0),
    ("EET", 2.0),
    ("EEST", 3.0),
    ("MSK", 3.0),
    ("IST", 5.5),
    ("JST", 9.0),
    ("KST", 9.0),
    ("AWST", 8.0),
    ("ACST", 9.5),
    ("ACDT", 10.5),
    ("AEST", 10.0),
    ("AEDT", 11.0),
];

#[derive(Debug, Default)]
pub struct Entry {
    header: String,
    title: String,
    address: String,
    channel: String,
    details: String,
    at: Option<f64>,
}

pub fn entries(data: &[u8]) -> Result<Vec<Entry>, Failed> {
    let data = plain(data);
    if data.trim_ascii_start().starts_with(b"<") {
        return Ok(html_entries(&String::from_utf8_lossy(data)));
    }
    let text = |value: &Value| value.as_str().unwrap_or("").to_string();
    let read = |entry: Value| Entry {
        header: text(&entry["header"]),
        title: text(&entry["title"]),
        address: text(&entry["titleUrl"]),
        channel: text(&entry["subtitles"][0]["name"]),
        details: entry["details"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|detail| detail["name"].as_str())
            .collect::<Vec<_>>()
            .join(" "),
        at: when(&entry["time"]),
    };
    Ok(super::entries(data, "watch-history.json")?
        .into_iter()
        .map(read)
        .collect())
}

fn words(html: &str) -> String {
    decode_html_entities(&TAG.replace_all(html, ""))
        .replace('\u{a0}', " ")
        .trim()
        .to_string()
}

fn html_entries(text: &str) -> Vec<Entry> {
    text.split("<div class=\"outer-cell")
        .skip(1)
        .filter_map(html_entry)
        .collect()
}

fn html_entry(cell: &str) -> Option<Entry> {
    let body = BODY.captures(cell)?.get(1)?.as_str();
    let mut parts = BREAK.split(body);
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    let link = LINK.captures(first);
    let titled = link
        .as_ref()
        .and_then(|link| link.get(0))
        .map_or(first, |link| &first[..link.end()]);
    Some(Entry {
        header: HEADER.captures(cell).map_or_else(String::new, |found| words(&found[1])),
        title: words(titled),
        address: link.map_or_else(String::new, |link| decode_html_entities(&link[1]).into_owned()),
        channel: rest
            .iter()
            .find_map(|part| CHANNEL.captures(part))
            .map_or_else(String::new, |found| words(&found[1])),
        details: DETAILS
            .captures(cell)
            .map_or_else(String::new, |found| words(&found[1])),
        at: rest.iter().rev().find_map(|part| takeout_time(&words(part))),
    })
}

fn zone_seconds(zone: &str) -> Option<f64> {
    if let Some((_, hours)) = ZONE_HOURS.iter().find(|(name, _)| *name == zone) {
        return Some(hours * 3600.0);
    }
    let offset = OFFSET.captures(zone)?;
    let hours: f64 = offset[2].parse().ok()?;
    let minutes: f64 = offset.get(3).map_or(Ok(0.0), |minutes| minutes.as_str().parse()).ok()?;
    let ahead = hours * 3600.0 + minutes * 60.0;
    Some(if &offset[1] == "+" { ahead } else { -ahead })
}

fn takeout_time(text: &str) -> Option<f64> {
    let text = text.replace('\u{202f}', " ");
    let found = STAMP.captures(&text)?;
    let zone = zone_seconds(&found[3])?;
    let stamp = match found.get(2) {
        Some(half) => format!("{} {}", &found[1], half.as_str()),
        None => found[1].to_string(),
    };
    STAMP_FORMATS
        .iter()
        .find_map(|form| NaiveDateTime::parse_from_str(&stamp, form).ok())
        .map(|moment| seconds(moment) - zone)
}

/// A play ran until the next one began. The newest come first, so of two in one second the one
/// further down began first.
fn listen_lengths(entries: &[Entry]) -> HashMap<usize, f64> {
    let mut started: Vec<(f64, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(at, entry)| Some((entry.at?, at)))
        .collect();
    started.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    started
        .windows(2)
        .map(|pair| (pair[0].1, pair[1].0 - pair[0].0))
        .collect()
}

pub fn plays(entries: &[Entry], counts: &mut Counts) -> Vec<Play> {
    let lengths = listen_lengths(entries);
    let mut plays = Vec::new();
    counts.entry("notMusic").or_default();
    counts.entry("tooShort").or_default();
    *counts.entry("read").or_default() += entries.len();
    for (at, entry) in entries.iter().enumerate() {
        let ran = lengths.get(&at).copied();
        match play(entry) {
            None => *counts.entry("notMusic").or_default() += 1,
            Some(_) if ran.is_some_and(|ran| ran < MIN_LISTEN_SECONDS) => {
                *counts.entry("tooShort").or_default() += 1;
            }
            Some(play) => plays.push(Play {
                next_began_after: ran,
                ..play
            }),
        }
    }
    plays
}

fn play(entry: &Entry) -> Option<Play> {
    let channel = entry.channel.as_str();
    let is_song = channel.ends_with(MADE_BY_YOUTUBE);
    let is_music = entry.header == "YouTube Music" || entry.address.contains("music.youtube.com") || is_song;
    let mut title = entry.title.as_str();
    for verb in ["Watched ", "Listened to "] {
        title = title.strip_prefix(verb).unwrap_or(title);
    }
    let is_gone = title.is_empty() || title.starts_with("http");
    if entry.details.contains("Google Ads") || is_gone || !(is_music || !channel.is_empty()) {
        return None;
    }
    let artist = MADE.replace(channel, "");
    let artist = artist.strip_suffix("VEVO").unwrap_or(&artist).trim();
    Some(Play {
        title: title.trim().into(),
        artist: if artist.is_empty() { UNKNOWN_ARTIST } else { artist }.into(),
        album: None,
        at: entry.at?,
        seconds: None,
        next_began_after: None,
        heard: match (is_music, is_song) {
            (_, true) => Heard::Song,
            (true, false) => Heard::MusicVideo,
            (false, false) => Heard::OtherVideo,
        },
    })
}

fn readings(artist: &str, title: &str) -> Vec<(String, String)> {
    let clean = OF_A_VIDEO.replace_all(title, "");
    let clean = clean.trim();
    let channel = OF_A_CHANNEL.replace(artist, "");
    let channel = channel.trim();
    let reading = |artist: &str, title: &str| (artist.trim().to_string(), title.trim().to_string());
    let mut readings = vec![reading(channel, clean)];
    for dash in [" - ", " – ", " — "] {
        if let Some((left, right)) = clean.split_once(dash) {
            readings.extend([reading(left, right), reading(channel, right)]);
        }
    }
    if let Some((left, right)) = clean.split_once(" / ") {
        readings.extend([reading(right, left), reading(channel, left)]);
    }
    readings
}

pub fn song_of_video<'a>(library: &'a Library, play: &Play) -> Option<&'a Song> {
    readings(&play.artist, &play.title)
        .iter()
        .find_map(|(artist, title)| library.find(artist, title, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takeout_writes_times_several_ways() {
        assert_eq!(takeout_time("Aug 1, 2026, 8:23:17 PM EDT"), Some(1785630197.0));
        assert_eq!(takeout_time("Aug 1, 2026, 8:23:17\u{202f}PM EDT"), Some(1785630197.0));
        assert_eq!(takeout_time("1 Aug 2026, 20:23:17 CEST"), Some(1785608597.0));
        assert_eq!(takeout_time("Aug 1, 2026, 8:23:17 PM GMT+05:30"), Some(1785595997.0));
        assert_eq!(takeout_time("Watched at 1:23 AM"), None);
    }

    #[test]
    fn a_music_video_is_read_every_way_its_title_could_be() {
        let named = |artist: &str, title: &str| (artist.to_string(), title.to_string());
        assert_eq!(
            readings(
                "Juniper Vale Official",
                "Juniper Vale - Paper Moons [Official Video] (Live)"
            ),
            [
                named("Juniper Vale", "Juniper Vale - Paper Moons"),
                named("Juniper Vale", "Paper Moons"),
                named("Juniper Vale", "Paper Moons")
            ]
        );
        assert_eq!(
            readings("Somebody", "Paper Moons / Juniper Vale 【MV】")[1],
            named("Juniper Vale", "Paper Moons")
        );
    }
}
