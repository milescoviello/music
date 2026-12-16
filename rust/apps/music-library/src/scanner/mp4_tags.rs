//! An MP4 file's `ilst` items read as TagLib reads them, and named as Navidrome's TagLib binding
//! hands them on: under TagLib's property names, then each raw, under its own name when that is
//! not taken.

use std::collections::BTreeMap;

use super::mapping::ID3V1_GENRES;
use super::mp4::{at, number, short};

const ITUNES: &str = "----:com.apple.iTunes:";
const UTF8: u32 = 1;

/// TagLib's property names for the atoms that have one.
const PROPERTIES: &[(&str, &str)] = &[
    ("\u{a9}nam", "TITLE"),
    ("\u{a9}ART", "ARTIST"),
    ("\u{a9}alb", "ALBUM"),
    ("\u{a9}cmt", "COMMENT"),
    ("\u{a9}gen", "GENRE"),
    ("\u{a9}day", "DATE"),
    ("\u{a9}wrt", "COMPOSER"),
    ("\u{a9}grp", "GROUPING"),
    ("aART", "ALBUMARTIST"),
    ("trkn", "TRACKNUMBER"),
    ("disk", "DISCNUMBER"),
    ("cpil", "COMPILATION"),
    ("tmpo", "BPM"),
    ("cprt", "COPYRIGHT"),
    ("\u{a9}lyr", "LYRICS"),
    ("\u{a9}too", "ENCODING"),
    ("\u{a9}enc", "ENCODEDBY"),
    ("soal", "ALBUMSORT"),
    ("soaa", "ALBUMARTISTSORT"),
    ("soar", "ARTISTSORT"),
    ("sonm", "TITLESORT"),
    ("soco", "COMPOSERSORT"),
    ("sosn", "SHOWSORT"),
    ("shwm", "SHOWWORKMOVEMENT"),
    ("pgap", "GAPLESSPLAYBACK"),
    ("pcst", "PODCAST"),
    ("catg", "PODCASTCATEGORY"),
    ("desc", "PODCASTDESC"),
    ("egid", "PODCASTID"),
    ("purl", "PODCASTURL"),
    ("tves", "TVEPISODE"),
    ("tven", "TVEPISODEID"),
    ("tvnn", "TVNETWORK"),
    ("tvsn", "TVSEASON"),
    ("tvsh", "TVSHOW"),
    ("\u{a9}wrk", "WORK"),
    ("\u{a9}mvn", "MOVEMENTNAME"),
    ("\u{a9}mvi", "MOVEMENTNUMBER"),
    ("\u{a9}mvc", "MOVEMENTCOUNT"),
    ("ownr", "OWNER"),
    ("----:com.apple.iTunes:MusicBrainz Track Id", "MUSICBRAINZ_TRACKID"),
    ("----:com.apple.iTunes:MusicBrainz Artist Id", "MUSICBRAINZ_ARTISTID"),
    ("----:com.apple.iTunes:MusicBrainz Album Id", "MUSICBRAINZ_ALBUMID"),
    (
        "----:com.apple.iTunes:MusicBrainz Album Artist Id",
        "MUSICBRAINZ_ALBUMARTISTID",
    ),
    (
        "----:com.apple.iTunes:MusicBrainz Release Group Id",
        "MUSICBRAINZ_RELEASEGROUPID",
    ),
    (
        "----:com.apple.iTunes:MusicBrainz Release Track Id",
        "MUSICBRAINZ_RELEASETRACKID",
    ),
    ("----:com.apple.iTunes:MusicBrainz Work Id", "MUSICBRAINZ_WORKID"),
    (
        "----:com.apple.iTunes:MusicBrainz Album Release Country",
        "RELEASECOUNTRY",
    ),
    ("----:com.apple.iTunes:MusicBrainz Album Status", "RELEASESTATUS"),
    ("----:com.apple.iTunes:MusicBrainz Album Type", "RELEASETYPE"),
];

/// The tags of an `ilst`'s children (each its name and the bytes after its header) as Navidrome
/// receives them, and the first cover. Of two items of a name the first is kept.
pub fn tags(children: Vec<(String, Vec<u8>)>) -> (BTreeMap<String, Vec<String>>, Option<Vec<u8>>) {
    let mut items = BTreeMap::new();
    for (name, data) in children {
        if let Some((name, item)) = item(&name, &data) {
            items.entry(name).or_insert(item);
        }
    }
    let picture = items.values().find_map(|item| match item {
        Item::Covers(covers) => covers.first().cloned(),
        _ => None,
    });
    (named(&items), picture)
}

#[derive(Debug, Clone, PartialEq)]
enum Item {
    Strings(Vec<String>),
    Bool(bool),
    Int(i64),
    Pair(i64, i64),
    Number(i64),
    Covers(Vec<Vec<u8>>),
    Bytes,
}

enum Kind {
    FreeForm,
    Pair,
    Bool,
    Int,
    TextOrInt,
    UInt,
    Long,
    Byte,
    Genre,
    Covers,
    AnyText,
    Text,
    /// A stem manifest: neither a property nor handed on raw.
    Stem,
}

fn kind(name: &str) -> Kind {
    match name {
        "----" => Kind::FreeForm,
        "trkn" | "disk" => Kind::Pair,
        "cpil" | "pgap" | "pcst" | "shwm" => Kind::Bool,
        "tmpo" | "\u{a9}mvi" | "\u{a9}mvc" | "hdvd" => Kind::Int,
        "rate" => Kind::TextOrInt,
        "tvsn" | "tves" | "sfID" | "atID" | "geID" | "cmID" => Kind::UInt,
        "plID" | "cnID" => Kind::Long,
        "stik" | "rtng" | "akID" => Kind::Byte,
        "gnre" => Kind::Genre,
        "covr" => Kind::Covers,
        "stem" => Kind::Stem,
        "purl" | "egid" => Kind::AnyText,
        _ => Kind::Text,
    }
}

/// The values in an item's data atoms (after a freeform item's `mean` and `name`), with their
/// types: those of `wanted` type only, when given.
fn values(data: &[u8], wanted: Option<u32>, freeform: bool) -> Vec<(u32, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pos = 0;
    let mut index = 0;
    while pos < data.len() {
        let length = number(data, pos, 4) as u32 as i32;
        if length < 12 {
            break;
        }
        let length = length as usize;
        let name = data.get(pos + 4..pos + 8).unwrap_or(&[]);
        let flags = number(data, pos + 8, 4) as u32;
        let piece = |skip: usize| {
            data.get((pos + skip).min(data.len())..(pos + length).max(pos + skip).min(data.len()))
                .unwrap_or(&[])
                .to_vec()
        };
        if freeform && index < 2 {
            if name != if index == 0 { b"mean" } else { b"name" } {
                break;
            }
            found.push((flags, piece(12)));
        } else {
            if name != b"data" {
                break;
            }
            if wanted.is_none_or(|w| w == flags) {
                found.push((flags, piece(16)));
            }
        }
        pos += length;
        index += 1;
    }
    found
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// An `ilst` child's name and item, as TagLib makes them; None for one it cannot read.
fn item(name: &str, data: &[u8]) -> Option<(String, Item)> {
    let first = || values(data, None, false).into_iter().next().map(|(_, v)| v);
    let item = match kind(name) {
        Kind::FreeForm => {
            let found = values(data, None, true);
            if found.len() <= 2 {
                return None;
            }
            let name = format!("----:{}:{}", text(&found[0].1), text(&found[1].1));
            let item = if found[2].0 == UTF8 {
                Item::Strings(found[2..].iter().map(|(_, v)| text(v)).collect())
            } else {
                Item::Bytes
            };
            return Some((name, item));
        }
        Kind::Pair => first().map(|v| Item::Pair(short(&v, 2), short(&v, 4)))?,
        Kind::Bool => first().map(|v| Item::Bool(v.first().is_some_and(|b| *b != 0)))?,
        Kind::Int => first().map(|v| Item::Int(short(&v, 0)))?,
        Kind::TextOrInt => match values(data, None, false).into_iter().next()? {
            (UTF8, v) => Item::Strings(vec![text(&v)]),
            (_, v) => Item::Int(short(&v, 0)),
        },
        Kind::UInt => first().map(|v| Item::Number(number(&v, 0, 4) as i64))?,
        Kind::Long => first().map(|v| Item::Number(number(&v, 0, 8) as i64))?,
        Kind::Byte => first().map(|v| Item::Number(at(&v, 0) as i64))?,
        Kind::Genre => {
            let index = short(&first()?, 0);
            let genre = ID3V1_GENRES.get(usize::try_from(index - 1).ok()?)?;
            return Some(("\u{a9}gen".into(), Item::Strings(vec![genre.to_string()])));
        }
        Kind::Covers => {
            // Every value: one with unexpected flags is still a picture, as TagLib keeps it.
            let covers: Vec<Vec<u8>> = values(data, None, false).into_iter().map(|(_, v)| v).collect();
            if covers.is_empty() {
                return None;
            }
            Item::Covers(covers)
        }
        Kind::Stem => return None,
        Kind::AnyText | Kind::Text => {
            let wanted = if matches!(kind(name), Kind::Text) {
                Some(UTF8)
            } else {
                None
            };
            let found: Vec<String> = values(data, wanted, false).iter().map(|(_, v)| text(v)).collect();
            if found.is_empty() {
                return None;
            }
            Item::Strings(found)
        }
    };
    Some((name.to_string(), item))
}

/// The property TagLib gives an item: its name and values.
fn property(name: &str, item: &Item) -> Option<(String, Vec<String>)> {
    let key = match PROPERTIES.iter().find(|(atom, _)| *atom == name) {
        Some((_, key)) => key.to_string(),
        None => name.strip_prefix(ITUNES)?.to_string(),
    };
    let values = match item {
        Item::Pair(number, 0) => vec![number.to_string()],
        Item::Pair(number, total) => vec![format!("{number}/{total}")],
        Item::Int(n) | Item::Number(n) => vec![n.to_string()],
        Item::Bool(b) => vec![(*b as u8).to_string()],
        Item::Strings(values) => values.clone(),
        Item::Covers(_) => return None,
        Item::Bytes => Vec::new(),
    };
    Some((key.to_uppercase(), values))
}

/// An item as the binding hands it on raw: each value under the item's name, a pair's two
/// numbers under `name:num` and `name:total`.
fn raw(name: &str, item: &Item) -> Vec<(String, Vec<String>)> {
    match item {
        Item::Pair(number, total) => vec![
            (format!("{name}:num"), vec![number.to_string()]),
            (format!("{name}:total"), vec![total.to_string()]),
        ],
        Item::Int(n) | Item::Number(n) => vec![(name.into(), vec![n.to_string()])],
        Item::Bool(b) => vec![(name.into(), vec![(*b as u8).to_string()])],
        Item::Strings(values) if values.is_empty() => Vec::new(),
        Item::Strings(values) => vec![(name.into(), values.clone())],
        Item::Covers(_) | Item::Bytes => vec![(name.into(), vec![String::new()])],
    }
}

/// The tags as Navidrome receives them: the properties, lowercased; then each raw item, the
/// iTunes prefix taken off and lowercased, when its name is not taken; then a number's `/total`
/// as the total.
fn named(items: &BTreeMap<String, Item>) -> BTreeMap<String, Vec<String>> {
    let mut properties = BTreeMap::new();
    for (name, item) in items {
        if let Some((key, values)) = property(name, item) {
            properties.insert(key, values);
        }
    }
    let mut tags: BTreeMap<String, Vec<String>> = properties
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.to_lowercase(), v))
        .collect();
    for (name, item) in items {
        for (key, values) in raw(name, item) {
            let key = key.strip_prefix(ITUNES).unwrap_or(&key).to_lowercase();
            tags.entry(key).or_insert(values);
        }
    }
    for (number, total) in [("tracknumber", "tracktotal"), ("discnumber", "disctotal")] {
        let Some(given) = tags.get(number).and_then(|v| v.first()).cloned() else {
            continue;
        };
        let parts: Vec<&str> = given.split('/').collect();
        tags.insert(number.into(), vec![parts[0].to_string()]);
        if parts.len() == 2 {
            tags.insert(total.into(), vec![parts[1].to_string()]);
        }
    }
    tags
}
