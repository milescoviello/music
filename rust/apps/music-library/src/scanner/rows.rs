//! A music file's row in `media_file`, built from its tags as the copied rows were built: the
//! display names, the participants and their ids, the album's id, the dates, the sort and
//! search columns, the lyrics in the file, and the album-level tags with their ids.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::people::{self, Person};
use super::tags::FileTags;
use super::{ids, lrc};

pub const ALBUM_PID: &str = "musicbrainz_albumid|albumartistid,album,albumversion,releasedate";
pub const TRACK_PID: &str = "musicbrainz_trackid|albumid,discnumber,tracknumber,title";
pub const ARTICLES: &str = "The El La Los Las Le Les Os As O A";
/// Tags kept in the row's `tags` column: the rest are columns of their own.
pub const KEPT_TAGS: &[&str] = &[
    "genre",
    "tracktotal",
    "disctotal",
    "releasetype",
    "media",
    "releasestatus",
    "recordlabel",
    "releasecountry",
    "script",
    "barcode",
    "isrc",
    "asin",
    "copyright",
    "language",
    "encodedby",
    "albumversion",
    "musicbrainz_workid",
    "work",
    "grouping",
    "key",
    "encodersettings",
    "website",
    "license",
    "subtitle",
    "mood",
    "movementname",
    "movement",
    "movementtotal",
    "musicbrainz_discid",
];
pub const UNKNOWN_ALBUM: &str = "[Unknown Album]";

/// Latin letters with marks as their plain forms, for sort and search text: the table the copied
/// rows were made with, which leaves other letters (`ā`, `ę`, `Ÿ`) as they are.
pub fn unaccent(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        plain.push_str(match c {
            'À'..='Å' | 'Ă' => "A",
            'à'..='å' | 'ă' => "a",
            'Æ' => "AE",
            'æ' => "ae",
            'Ç' => "C",
            'ç' => "c",
            'Ð' => "D",
            'ð' => "d",
            'È'..='Ë' => "E",
            'è'..='ë' => "e",
            'Ì'..='Ï' => "I",
            'ì'..='ï' => "i",
            'Ł' => "L",
            'ł' => "l",
            'Ñ' => "N",
            'ñ' | 'ń' => "n",
            'Ò'..='Ö' | 'Ø' => "O",
            'ò'..='ö' | 'ø' | 'ō' => "o",
            'Œ' => "OE",
            'œ' => "oe",
            'Ř' => "R",
            'ř' => "r",
            'Ś' | 'Ș' | 'Ş' | 'Š' => "S",
            'ś' | 'ș' | 'ş' | 'š' => "s",
            'ẞ' => "SS",
            'ß' => "ss",
            'Ț' => "T",
            'ț' => "t",
            'Þ' => "TH",
            'þ' => "th",
            'Ù'..='Ü' => "U",
            'ù'..='ü' | 'ū' => "u",
            'Ý' => "Y",
            'ý' | 'ÿ' => "y",
            'ż' => "z",
            other => {
                plain.push(other);
                continue;
            }
        });
    }
    plain
}

pub fn order(text: &str) -> String {
    ids::clear(&unaccent(text.trim()).to_lowercase())
}

pub fn order_without_article(text: &str) -> String {
    let text = text.trim();
    let bare = ARTICLES
        .split(' ')
        .find_map(|article| text.strip_prefix(&format!("{article} ")))
        .unwrap_or(text);
    order(bare)
}

/// The words of all the texts, lowercased and without marks, brackets, quotes or commas, each
/// once, sorted, each after a space: the row's `full_text`.
pub fn full_text(texts: &[&str]) -> String {
    let joined: String = texts.iter().map(|t| format!("{} ", t.trim())).collect();
    let plain: String = unaccent(&ids::clear(&joined).replace(['/', '\\'], " ").to_lowercase())
        .chars()
        .filter(|c| !"“”‘’'\"[({])},".contains(*c))
        .collect();
    let mut words: Vec<&str> = plain.split_whitespace().collect();
    words.sort();
    words.dedup();
    words.iter().map(|w| format!(" {w}")).collect()
}

/// Each word that a search typed without its punctuation or marks would miss, in those plain
/// forms, once each whatever the case: the row's `search_normalized`.
pub fn search_normalized(texts: &[&str]) -> String {
    let mut found: Vec<String> = Vec::new();
    for word in texts.iter().flat_map(|t| t.split_whitespace()) {
        let plain = unaccent(word);
        let bare: String = plain.chars().filter(|c| c.is_alphanumeric()).collect();
        for form in [bare, plain] {
            if !form.is_empty() && form != word && !found.iter().any(|f| f.to_lowercase() == form.to_lowercase()) {
                found.push(form);
            }
        }
    }
    found.join(" ")
}

/// The title with its subtitle after it, in brackets unless the subtitle brings its own.
pub fn full_title(title: &str, subtitle: &str) -> String {
    let subtitle = subtitle.trim();
    let bytes = subtitle.as_bytes();
    match (bytes.first(), bytes.last()) {
        (None, _) => title.to_string(),
        (Some(b'('), Some(b')')) | (Some(b'['), Some(b']')) | (Some(b'{'), Some(b'}')) | (Some(b'<'), Some(b'>'))
            if bytes.len() >= 2 =>
        {
            format!("{title} {subtitle}")
        }
        _ => format!("{title} ({subtitle})"),
    }
}

/// A checked date tag (`YYYY`, `YYYY-MM` or `YYYY-MM-DD`) and its year.
pub fn date(text: &str) -> (i64, String) {
    let year = text.get(..4).and_then(|y| y.parse::<i64>().ok()).unwrap_or(0);
    (year, text.to_string())
}

/// A length as the database keeps it: its milliseconds to the hundredth of a second, in single
/// precision.
pub fn duration(seconds: f64) -> f64 {
    let milliseconds = (seconds * 1000.0).round() as i64;
    (((milliseconds + 5) / 10) as f64 / 100.0) as f32 as f64
}

fn number(text: &str) -> i64 {
    text.split('/').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0)
}

/// The kept tags as the row stores them: each value with its tag id.
pub fn kept_tags(tags: &FileTags) -> BTreeMap<String, Vec<(String, String)>> {
    let mut kept = BTreeMap::new();
    for name in KEPT_TAGS {
        let values: Vec<(String, String)> = tags.all(name).into_iter().map(|v| (ids::tag(name, &v), v)).collect();
        if !values.is_empty() {
            kept.insert(name.to_string(), values);
        }
    }
    kept
}

/// The lyrics in the file, as the row stores them: `[]` when there are none.
pub fn lyrics_column(tags: &FileTags) -> String {
    let found: Vec<Value> = tags
        .lyrics
        .iter()
        .filter_map(|(language, text)| lrc::parse(text, language))
        .collect();
    stored_json(&Value::Array(found))
}

/// The values a persistent id is made of, for one attribute of its spec.
pub fn pid_value(
    tags: &FileTags,
    attribute: &str,
    title: &str,
    album: &str,
    album_artist: &str,
    album_id: &str,
) -> String {
    match attribute {
        "albumartistid" => ids::hash(&[&ids::clear(&album_artist.to_lowercase())]),
        "album" => ids::clear(&album.to_lowercase()),
        "title" => title.to_string(),
        "albumid" => album_id.to_string(),
        // The default track spec names the disc and track by aliases, which give no value.
        "discnumber" | "tracknumber" => String::new(),
        other => tags.first(other),
    }
}

/// Everything about a file the row holds that comes from its tags.
#[derive(Debug, Clone)]
pub struct Song {
    pub title: String,
    pub album: String,
    pub artist: String,
    pub album_artist: String,
    pub artist_id: String,
    pub album_artist_id: String,
    pub album_id: String,
    pub pid: String,
    pub participants: Map<String, Value>,
    /// The participants' names and sort names, for search.
    pub search_names: Vec<String>,
    /// Each artist the song names, with sort name and MusicBrainz id.
    pub artists: Vec<Person>,
    /// The first artist's and album artist's sort names, as the file pairs them.
    pub artist_sort: String,
    pub album_artist_sort: String,
    pub tags: BTreeMap<String, Vec<(String, String)>>,
    pub track: i64,
    pub disc: i64,
    pub year: i64,
    pub date: String,
    pub original_year: i64,
    pub original_date: String,
    pub release_year: i64,
    pub release_date: String,
    pub compilation: bool,
    pub explicit: String,
}

pub fn song(tags: &FileTags, library: i64, file_stem: &str) -> Song {
    let title = Some(tags.first("title"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| file_stem.to_string());
    let album = Some(tags.first("album"))
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| UNKNOWN_ALBUM.into());
    let cast = people::cast(tags);
    let (artist, album_artist) = people::display(tags, &cast);
    // Ids hash the album tag as written and the album artist as shown.
    let album_tag = tags.first("album");
    let album_id = ids::persistent(library, ALBUM_PID, &|a| {
        pid_value(tags, a, &title, &album_tag, &album_artist, "")
    });
    let pid = ids::persistent(library, TRACK_PID, &|a| {
        pid_value(tags, a, &title, &album_tag, &album_artist, &album_id)
    });
    let (recorded, original, released) = (
        date(&tags.first("date")),
        date(&tags.first("originaldate")),
        date(&tags.first("releasedate")),
    );
    // Taggers long wrote the release's date into the date tag and left the release date empty.
    let legacy = !original.1.is_empty() && released.1.is_empty() && recorded.1 >= original.1;
    let ((year, date_text), (original_year, original_date), (release_year, release_date)) = if legacy {
        (original.clone(), original, recorded)
    } else {
        let chosen = [&recorded, &original, &released]
            .into_iter()
            .find(|d| !d.1.is_empty())
            .cloned()
            .unwrap_or((0, String::new()));
        (chosen, original, released)
    };
    let explicit = match tags.first("explicit").as_str() {
        "1" | "4" => "e",
        "2" => "c",
        _ => "",
    }
    .to_string();
    Song {
        artist_id: cast["artist"][0].id.clone(),
        album_artist_id: cast["albumartist"][0].id.clone(),
        title,
        album,
        artist,
        album_artist,
        album_id,
        pid,
        tags: kept_tags(tags),
        search_names: people::search_names(&cast),
        artists: people::artist_rows(&cast),
        artist_sort: cast["artist"][0].sort.clone(),
        album_artist_sort: cast["albumartist"][0].sort.clone(),
        participants: people::participants(&cast),
        track: number(&tags.first("tracknumber")),
        disc: number(&tags.first("discnumber")),
        year,
        date: date_text,
        original_year,
        original_date,
        release_year,
        release_date,
        compilation: people::is_true(&tags.first("compilation")),
        explicit,
    }
}

/// JSON as the copied rows hold it: Go writes `&`, `<`, `>` and the two line separators escaped.
pub fn stored_json(value: &Value) -> String {
    let mut text = String::new();
    for c in value.to_string().chars() {
        match c {
            '&' => text.push_str("\\u0026"),
            '<' => text.push_str("\\u003c"),
            '>' => text.push_str("\\u003e"),
            '\u{2028}' => text.push_str("\\u2028"),
            '\u{2029}' => text.push_str("\\u2029"),
            other => text.push(other),
        }
    }
    text
}

/// The tags column's JSON.
pub fn tags_json(tags: &BTreeMap<String, Vec<(String, String)>>) -> String {
    let map: Map<String, Value> = tags
        .iter()
        .map(|(name, values)| {
            (
                name.clone(),
                json!(
                    values
                        .iter()
                        .map(|(id, v)| json!({"id": id, "value": v}))
                        .collect::<Vec<_>>()
                ),
            )
        })
        .collect();
    stored_json(&Value::Object(map))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(pairs: &[(&str, &[&str])]) -> FileTags {
        FileTags {
            tags: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn sort_and_search_text_are_made_as_the_copied_rows_have_them() {
        assert_eq!(order("I CAN’T Stop"), "i can't stop");
        assert_eq!(order_without_article("The Slow Song"), "slow song");
        assert_eq!(
            full_text(&["Song’s Name", "Test Album", "Test Artist & Guest"]),
            " & album artist guest name songs test"
        );
        assert_eq!(search_normalized(&["Song-A feat. B", "Album’s"]), "SongA feat Albums");
        assert_eq!(
            search_normalized(&["Café-Bar", "cafébar Œuvre Gęsi"]),
            "CafeBar Cafe-Bar OEuvre"
        );
        assert_eq!(order("TEST‐Ÿ Straße"), "test-ÿ strasse");
        assert_eq!(
            stored_json(&json!({"genre": "R&B <live>"})),
            r#"{"genre":"R\u0026B \u003clive\u003e"}"#
        );
        assert_eq!(date("1999"), (1999, "1999".into()));
    }

    #[test]
    fn a_songs_sort_names_and_title_come_from_its_tags() {
        let file = tags(&[
            ("artist", &["Artist A feat. Artist B"]),
            ("artistsort", &["A, Artist feat. B, Artist"]),
        ]);
        let song = song(&file, 1, "file");
        assert_eq!(
            (song.artist_sort.as_str(), song.album_artist_sort.as_str()),
            ("A, Artist", "A, Artist")
        );
        assert_eq!(
            (song.artist.as_str(), song.album_artist.as_str()),
            ("Artist A feat. Artist B", "Artist A")
        );
        assert_eq!(full_title("Song A", "Live"), "Song A (Live)");
        assert_eq!(duration(250.915), 250.92f32 as f64);
        assert_eq!(full_title("Song A", "[Live]"), "Song A [Live]");
    }

    #[test]
    fn a_songs_ids_come_from_its_tags() {
        let with_mbid = tags(&[
            ("title", &["Song A"]),
            ("album", &["Album A"]),
            ("artist", &["Test Artist"]),
            ("musicbrainz_albumid", &["00000000-0000-0000-0000-000000000001"]),
        ]);
        let song = song(&with_mbid, 1, "file");
        assert_eq!(song.album_id, ids::hash(&["1\\00000000-0000-0000-0000-000000000001"]));
        assert_eq!(song.artist_id, ids::artist("Test Artist"));
        assert_eq!(song.album_artist, "Test Artist");
        let without = tags(&[
            ("title", &["Song A"]),
            ("album", &["Album A"]),
            ("albumartist", &["Test Artist"]),
        ]);
        let expected = ids::hash(&[&format!("1\\{}\\album a\\\\", ids::hash(&["test artist"]))]);
        assert_eq!(super::song(&without, 1, "file").album_id, expected);
        let numbered = super::song(
            &tags(&[("title", &["Song A"]), ("album", &["Album A"]), ("tracknumber", &["3"])]),
            1,
            "file",
        );
        assert_eq!(
            numbered.pid,
            ids::hash(&[&format!("1\\{}\\\\\\Song A", numbered.album_id)])
        );
        let untitled = super::song(&tags(&[]), 2, "01 - track");
        assert_eq!(
            (untitled.title.as_str(), untitled.album.as_str()),
            ("01 - track", UNKNOWN_ALBUM)
        );
        assert_eq!(untitled.artist, people::UNKNOWN_ARTIST);
    }
}
