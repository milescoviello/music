use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use super::youtube_music::Found;
use crate::names::{casefold, pattern};

/// What YouTube Music calls the artist's official music video, as against an upload of it.
const OFFICIAL_VIDEO: &str = "MUSIC_VIDEO_TYPE_OMV";

const NOT_THE_SONGS_OWN: [(&str, f64); 41] = [
    ("live", 35.0),
    ("concert", 35.0),
    ("tour", 20.0),
    ("performance", 30.0),
    ("session", 25.0),
    ("unplugged", 25.0),
    ("cover", 45.0),
    ("reaction", 60.0),
    ("karaoke", 60.0),
    ("instrumental", 40.0),
    ("remix", 35.0),
    ("slowed", 50.0),
    ("sped up", 50.0),
    ("nightcore", 60.0),
    ("8d", 50.0),
    ("tutorial", 60.0),
    ("lesson", 60.0),
    ("how to play", 60.0),
    ("full album", 60.0),
    ("hour", 40.0),
    ("loop", 30.0),
    ("extended", 20.0),
    ("teaser", 40.0),
    ("trailer", 40.0),
    ("behind the scenes", 50.0),
    ("making of", 50.0),
    ("interview", 50.0),
    ("fan made", 40.0),
    ("fanmade", 40.0),
    ("amv", 50.0),
    ("shorts", 40.0),
    ("lyrics", 18.0),
    ("lyric", 18.0),
    ("visualizer", 18.0),
    ("visualiser", 18.0),
    ("audio", 12.0),
    ("remastered", 5.0),
    ("remaster", 5.0),
    ("piano", 25.0),
    ("guitar", 25.0),
    ("drum", 25.0),
];
const ALSO_NOT: [(&str, f64); 2] = [("acoustic", 20.0), ("demo", 20.0)];

static QUOTES: LazyLock<Regex> = LazyLock::new(|| pattern("[\"'’‘`]"));
static WORDS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[\p{L}\p{N}_]+"));
static DASH: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+[-–—]\s+"));
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\([^)]*\)|\[[^\]]*\]"));
static OFFICIAL: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bofficial (music )?video\b|\bofficial mv\b|\bmv\b"));
static MUSIC_VIDEO: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bmusic video\b"));
static OF_A_CHANNEL: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(vevo|official|topic|music|tv|channel)\b"));
static UPLOAD_NOTES: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?ix)\s*[(\[【][^)\]】]*\b(official|video|audio|lyrics?|visuali[sz]er|hd|hq|4k|
        remaster(ed)?|mv|m/v|clip|explicit|uncensored)\b[^)\]】]*[)\]】]",
    )
});
static FEATURING: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\s*(?:,|&|\bfeat\.?|\bft\.?|\bfeaturing\b|\bwith\b|\bx\b)\s*"));
static ARTIST_AND_SONG: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+[-–—|]\s+"));
static CHANNEL_KIND: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\s*-\s*topic$|vevo$|\s*official$"));
static AFTER_A_BAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*\|.*$"));
static VIDEO_ID: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Za-z0-9_-]{11}$"));

pub fn is_video_id(id: &str) -> bool {
    VIDEO_ID.is_match(id)
}

pub fn norm(text: &str) -> String {
    let folded = casefold(&text.nfkc().collect::<String>()).replace('&', " and ");
    let plain = QUOTES.replace_all(&folded, "");
    WORDS
        .find_iter(&plain)
        .map(|word| word.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A title without what a version adds to it: "(Remastered 2011)", "[Live]", " - Edit".
pub fn core_title(title: &str) -> String {
    let first = DASH.split(title).next().unwrap_or("");
    let bare = BRACKETS.replace_all(first, "").trim().to_string();
    if bare.is_empty() {
        title.trim().to_string()
    } else {
        bare
    }
}

pub fn core_words(title: &str) -> String {
    norm(&core_title(title))
}

/// One key for a song in either music folder.
pub fn song_key(artist: &str, title: &str) -> String {
    format!("{}\u{1f}{}", norm(artist), core_words(title))
}

fn compact(text: &str) -> String {
    norm(text).replace(' ', "")
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub video: Video,
    pub verified: bool,
    pub views: Option<i64>,
    artist: String,
    song: String,
}

impl Item {
    pub fn is_album_track(&self) -> bool {
        norm(&self.video.channel).ends_with(" topic")
    }

    /// One of yt-dlp's search results; nothing for a stream under way or a short.
    pub fn read(entry: &Value) -> Option<Item> {
        let text = |name: &str| entry[name].as_str().filter(|text| !text.is_empty());
        let is_live = matches!(entry["live_status"].as_str(), Some("is_live" | "is_upcoming"));
        if is_live || text("url").is_some_and(|url| url.contains("/shorts/")) {
            return None;
        }
        let title = text("title").unwrap_or("");
        let channel = text("channel").or(text("uploader")).unwrap_or("");
        let (artist, song) = guess_song(title, channel);
        Some(Item {
            video: Video {
                id: text("id")?.into(),
                title: title.into(),
                channel: channel.into(),
                duration: entry["duration"].as_f64(),
            },
            verified: entry["channel_is_verified"] == true,
            views: entry["view_count"].as_i64(),
            artist,
            song,
        })
    }
}

/// The artist and song a video is of, for asking the library to get it.
fn guess_song(title: &str, channel: &str) -> (String, String) {
    let title = UPLOAD_NOTES.replace_all(title, "").trim().to_string();
    let mut parts = ARTIST_AND_SONG.splitn(&title, 2).map(str::trim);
    let (artist, song) = match (parts.next(), parts.next()) {
        (Some(artist), Some(song)) if !artist.is_empty() && !song.is_empty() => (artist.to_string(), song.to_string()),
        _ => (CHANNEL_KIND.replace_all(channel, "").trim().to_string(), title.clone()),
    };
    let bare = AFTER_A_BAR.replace(&song, "");
    let bare = bare.trim_matches([' ', '-', '–', '—']);
    let song = if bare.is_empty() {
        song.clone()
    } else {
        bare.to_string()
    };
    (artist, song)
}

fn has_all<'a>(words: &[&str], wanted: impl IntoIterator<Item = &'a str>) -> bool {
    wanted.into_iter().all(|word| words.contains(&word))
}

/// How likely a search result is the song's official video, 15 and up being likely.
pub fn score(item: &Item, artist: &str, title: &str, seconds: Option<f64>) -> f64 {
    let name = norm(&item.video.title);
    let words: Vec<&str> = name.split(' ').collect();
    let wanted = core_words(title);
    let wanted: Vec<&str> = wanted.split(' ').filter(|word| !word.is_empty()).collect();
    if wanted.is_empty() {
        return f64::NEG_INFINITY;
    }
    let song = norm(title);
    let song: Vec<&str> = song.split(' ').collect();
    let artist = norm(artist);
    let artist: Vec<&str> = artist.split(' ').filter(|word| !word.is_empty()).collect();
    let covered = wanted.iter().filter(|word| words.contains(word)).count() as f64 / wanted.len() as f64;
    let mut total = -40.0 * (1.0 - covered) - if covered < 0.5 { 25.0 } else { 0.0 };

    let channel = norm(&item.video.channel);
    let is_own = !artist.is_empty() && OF_A_CHANNEL.replace_all(&channel, " ").replace(' ', "") == artist.concat();
    let is_album_track = item.is_album_track();
    total += if is_own && !is_album_track {
        30.0
    } else if !artist.is_empty() && has_all(&words, artist.iter().copied()) {
        10.0
    } else if is_own {
        5.0
    } else {
        -30.0
    };
    let adds = [
        (item.verified, 8.0),
        (channel.replace(' ', "").contains("vevo"), 8.0),
        (OFFICIAL.is_match(&name), 20.0),
        (!OFFICIAL.is_match(&name) && MUSIC_VIDEO.is_match(&name), 8.0),
        (is_album_track, -10.0),
    ];
    total += adds
        .iter()
        .filter(|(is_so, _)| *is_so)
        .map(|(_, points)| points)
        .sum::<f64>();
    for (phrase, points) in NOT_THE_SONGS_OWN.iter().chain(&ALSO_NOT) {
        if has_all(&words, phrase.split(' ')) && !has_all(&song, phrase.split(' ')) {
            total -= points;
        }
    }
    let length = item.video.duration.unwrap_or(0.0);
    if length != 0.0 && !(60.0..=1200.0).contains(&length) {
        total -= 40.0;
    }
    if let Some(seconds) = seconds.filter(|_| length != 0.0) {
        total += match (length - seconds).abs() {
            ..=10.0 => 12.0,
            ..=45.0 => 6.0,
            ..=120.0 => 0.0,
            _ => -20.0,
        };
    }
    let views = item.views.unwrap_or(1).max(1) as f64;
    total + (views.log10() * 2.0).min(15.0)
}

fn has_latin(text: &str) -> bool {
    norm(text).bytes().any(|byte| byte.is_ascii_lowercase())
}

/// The first official video by the artist whose title is the song's, at its full length: it often
/// opens with a scene before the music starts. Failing that, one of the first two titled in another
/// script than the song, when it is at least as long.
pub fn official_pick(found: &[Found], artist: &str, title: &str, seconds: Option<f64>) -> Option<Video> {
    let names = [compact(artist), compact(FEATURING.split(artist).next().unwrap_or(""))];
    let wanted = core_words(title);
    let wanted: Vec<&str> = wanted.split(' ').filter(|word| !word.is_empty()).collect();
    if wanted.is_empty() {
        return None;
    }
    let is_theirs = |video: &&Found| {
        let by = video.artists.iter().map(|artist| compact(&artist.name));
        video.kind.as_deref() == Some(OFFICIAL_VIDEO)
            && video.video_id.as_deref().is_some_and(is_video_id)
            && by.into_iter().any(|name| !name.is_empty() && names.contains(&name))
    };
    let theirs: Vec<&Found> = found.iter().filter(is_theirs).collect();
    let is_titled_so = |video: &&&Found| {
        let words = core_words(&video.title);
        let words: Vec<&str> = words.split(' ').collect();
        let covered = wanted.iter().filter(|word| words.contains(word)).count();
        covered as f64 / wanted.len() as f64 >= 0.6
    };
    let is_in_another_script = |video: &&&Found| {
        let is_long_enough = match (seconds, video.seconds) {
            (Some(own), Some(length)) => (own - 20.0..=own + 300.0).contains(&(length as f64)),
            _ => true,
        };
        has_latin(&video.title) != has_latin(title) && is_long_enough
    };
    let titled_so = theirs.iter().find(is_titled_so);
    let video = titled_so.or_else(|| theirs.iter().take(2).find(is_in_another_script))?;
    Some(Video {
        id: video.video_id.clone()?,
        title: video.title.clone(),
        channel: video
            .artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        duration: video.seconds.map(|seconds| seconds as f64),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::youtube_music::Named;
    use super::*;

    fn item(title: &str, channel: &str, seconds: f64, views: i64) -> Item {
        let entry = json!({"id": "abcdefghijk", "title": title, "channel": channel, "duration": seconds,
            "view_count": views});
        Item::read(&entry).unwrap()
    }

    fn found(id: &str, title: &str, artist: &str, kind: &str, seconds: i64) -> Found {
        Found {
            video_id: Some(id.into()),
            title: title.into(),
            kind: Some(kind.into()),
            seconds: Some(seconds),
            artists: vec![Named {
                name: artist.into(),
                id: None,
            }],
            ..Found::default()
        }
    }

    #[test]
    fn the_official_video_beats_live_lyric_and_cover() {
        let items = [
            item(
                "Glass Harbor - Low Tide (Live at the Arena)",
                "Glass Harbor",
                300.0,
                9_000_000,
            ),
            item("Glass Harbor - Low Tide (Lyrics)", "Lyric Corner", 241.0, 20_000_000),
            item("Low Tide - Glass Harbor cover", "Someone Else", 238.0, 50_000),
            item(
                "Glass Harbor - Low Tide (Official Video)",
                "GlassHarborVEVO",
                250.0,
                5_000_000,
            ),
        ];
        let scores = items.map(|item| score(&item, "Glass Harbor", "Low Tide", Some(242.0)));
        assert!(scores[..3].iter().all(|other| *other < scores[3]), "{scores:?}");
        let live = |title: &str| {
            score(
                &item(title, "The Lanterns", 240.0, 1),
                "The Lanterns",
                "Live Wire Heart",
                None,
            )
        };
        assert!(
            live("The Lanterns - Live Wire Heart (Official Video)") > live("The Lanterns - Live Wire Heart (Live)")
        );
        let other = item(
            "Mira Vale - Paper Moons (Official Video)",
            "Mira Vale",
            240.0,
            1_000_000,
        );
        assert!(score(&other, "Mira Vale", "Silver Lines", Some(200.0)) < 15.0);
    }

    #[test]
    fn versions_of_a_song_share_a_key() {
        let key = "pale orchid\u{1f}night bus";
        assert_eq!(song_key("Pale Orchid", "Night Bus (2019 Remaster)"), key);
        assert_eq!(song_key("pale orchid", "Night Bus - Remastered"), key);
        assert_eq!(norm("ガラスの港 & It’s"), "ガラスの港 and its");
        assert_eq!(core_title("(Intro)"), "(Intro)");
    }

    #[test]
    fn the_artist_and_song_of_a_video_are_guessed() {
        for (title, channel, artist, song) in [
            (
                "Glass Harbor - Low Tide (Official Music Video) [4K]",
                "x",
                "Glass Harbor",
                "Low Tide",
            ),
            ("Low Tide", "Glass Harbor - Topic", "Glass Harbor", "Low Tide"),
            (
                "Low Tide (Official Video)",
                "GlassHarborVEVO",
                "GlassHarbor",
                "Low Tide",
            ),
        ] {
            assert_eq!(guess_song(title, channel), (artist.into(), song.into()));
        }
    }

    #[test]
    fn a_stream_under_way_and_a_short_are_left_out() {
        assert!(Item::read(&json!({"id": "a", "live_status": "is_live"})).is_none());
        assert!(Item::read(&json!({"id": "a", "url": "https://www.youtube.com/shorts/a"})).is_none());
        assert!(Item::read(&json!({"title": "no id"})).is_none());
    }

    #[test]
    fn only_the_artists_official_video_is_picked_whatever_its_length() {
        let pick = |found: &[Found], artist: &str, title: &str| official_pick(found, artist, title, Some(242.0));
        let uploads = [
            found(
                "AAAAAAAAAAA",
                "Glass Harbor - Low Tide (Lyrics)",
                "Lyric Corner",
                "MUSIC_VIDEO_TYPE_UGC",
                240,
            ),
            found("BBBBBBBBBBB", "Paper Moons", "Glass Harbor", OFFICIAL_VIDEO, 240),
            found("CCCCCCCCCCC", "Low Tide", "Glass Harbor", OFFICIAL_VIDEO, 331),
        ];
        let picked = pick(&uploads, "Glass Harbor feat. Mira Vale", "Low Tide").unwrap();
        assert_eq!((picked.id.as_str(), picked.duration), ("CCCCCCCCCCC", Some(331.0)));
        assert!(pick(&uploads[..2], "Glass Harbor", "Low Tide").is_none());
        assert!(pick(&uploads, "Someone Else", "Low Tide").is_none());
        let other_script = |seconds| {
            [found(
                "AAAAAAAAAAA",
                "ガラスの港",
                "Glass Harbor",
                OFFICIAL_VIDEO,
                seconds,
            )]
        };
        assert!(pick(&other_script(250), "Glass Harbor", "Garasu no Minato").is_some());
        assert!(pick(&other_script(90), "Glass Harbor", "Garasu no Minato").is_none());
    }
}
