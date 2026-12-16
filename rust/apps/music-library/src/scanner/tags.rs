//! A music file's tags, audio properties and picture: a FLAC file's from its blocks (`flac.rs`), an
//! MP4 file's from its atoms (`mp4.rs`), others with symphonia. A tag is found under
//! the keys the library's tag mapping lists for it (ID3 frames, Vorbis comments, MP4 atoms and
//! freeform names, RIFF and APE items), its values taken in that order, then split, cut to length
//! and checked as the copied rows were made. The packets are read once through, so the length is
//! the audio's and the bitrate counts the audio data alone, not the pictures and tags around it.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::Path;

use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey, StandardVisualKey, Value};
use symphonia::core::probe::Hint;

use super::checks::checked;
use super::id3::{self, Frames};
use super::mapping::{ALIASES, ID3_FRAMES, TXXX_NAMES};
use super::{flac, mp4};

pub const AUDIO: &[&str] = &[
    "mp3", "flac", "m4a", "m4b", "mp4", "aac", "ogg", "oga", "opus", "wav", "aif", "aiff", "wma", "ape", "wv", "dsf",
    "dff", "mpc", "alac",
];

/// Tags that hold several values in one, and what separates them.
const SPLIT: &[(&str, &[&str])] = &[
    ("genre", &[";", "/", ","]),
    ("mood", &[";", "/", ","]),
    ("releasetype", &[","]),
];

#[derive(Debug, Clone, Default)]
pub struct FileTags {
    /// Each tag's values, in order, under the library's names.
    pub tags: BTreeMap<String, Vec<String>>,
    /// Each performer credit: what they played or sang, title-cased, and their name.
    pub performers: Vec<(String, String)>,
    pub duration: f64,
    pub bit_rate: i64,
    pub sample_rate: i64,
    pub channels: i64,
    pub bit_depth: i64,
    pub codec: String,
    /// The front cover in the file, else its first picture.
    pub picture: Option<Vec<u8>>,
    /// Each lyrics text in the file, with its language.
    pub lyrics: Vec<(String, String)>,
}

impl FileTags {
    pub fn first(&self, name: &str) -> String {
        self.tags.get(name).and_then(|v| v.first()).cloned().unwrap_or_default()
    }

    pub fn all(&self, name: &str) -> Vec<String> {
        self.tags.get(name).cloned().unwrap_or_default()
    }
}

/// The values between any of the separators, matched whatever their case, each trimmed, without
/// empty ones or repeats.
pub fn split(values: &[String], separators: &[&str]) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut keep = |part: &str| {
        let part = part.trim();
        if !part.is_empty() && !parts.iter().any(|p| p == part) {
            parts.push(part.to_string());
        }
    };
    for value in values {
        let bytes = value.as_bytes();
        let (mut start, mut at) = (0, 0);
        while at < bytes.len() {
            let found = separators
                .iter()
                .find(|s| bytes[at..].len() >= s.len() && bytes[at..at + s.len()].eq_ignore_ascii_case(s.as_bytes()));
            match found {
                Some(separator) => {
                    keep(&value[start..at]);
                    at += separator.len();
                    start = at;
                }
                None => at += 1,
            }
        }
        keep(&value[start..]);
    }
    parts
}

/// The name of a tag an MP4 file keeps in a standard atom, which symphonia gives without a key.
fn atom(key: StandardTagKey) -> Option<&'static str> {
    use StandardTagKey as K;
    Some(match key {
        K::TrackTitle => "title",
        K::Album => "album",
        K::Artist => "artist",
        K::AlbumArtist => "albumartist",
        K::TrackNumber => "tracknumber",
        K::TrackTotal => "tracktotal",
        K::DiscNumber => "discnumber",
        K::DiscTotal => "disctotal",
        // MP4's date atom is the release's date.
        K::Date | K::ReleaseDate => "releasedate",
        K::Genre => "genre",
        K::Composer => "composer",
        K::Comment => "comment",
        K::Lyrics => "lyrics",
        K::ContentGroup => "grouping",
        K::Bpm => "bpm",
        K::Compilation => "compilation",
        K::Copyright => "copyright",
        K::Encoder | K::EncodedBy => "encodedby",
        K::SortTrackTitle => "titlesort",
        K::SortAlbum => "albumsort",
        K::SortArtist => "artistsort",
        K::SortAlbumArtist => "albumartistsort",
        K::SortComposer => "composersort",
        K::Rating => "explicit",
        _ => return None,
    })
}

/// Whether a key is an ID3 frame's: four capitals and digits.
fn id3_frame(key: &str) -> bool {
    key.len() == 4 && key.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// The keys a tag may be listed under: its own, lowercased, an ID3 frame's TagLib name, and for
/// ID3's TXXX and MP4's freeform tags also the bare name.
fn candidates(key: &str, id3: bool) -> Vec<String> {
    let lower = key.to_lowercase();
    if lower == "comm" || lower.starts_with("comm!") {
        return vec!["comm".into()];
    }
    if lower == "uslt" || lower.starts_with("uslt!") {
        return vec!["lyrics".into()];
    }
    if id3 && id3_frame(key) {
        return ID3_FRAMES
            .iter()
            .find(|(frame, _)| *frame == lower)
            .map(|(_, name)| vec![name.to_string()])
            .unwrap_or_default();
    }
    if let Some(name) = lower.strip_prefix("txxx:") {
        // TagLib does not give totals from TXXX frames; they come from TRCK and TPOS.
        let mut keys = if matches!(name, "tracktotal" | "disctotal" | "totaltracks" | "totaldiscs") {
            vec![lower.clone()]
        } else {
            vec![name.to_string(), lower.clone()]
        };
        keys.extend(
            TXXX_NAMES
                .iter()
                .filter(|(d, _)| *d == name)
                .map(|(_, n)| n.to_string()),
        );
        return keys;
    }
    if let Some(name) = lower.strip_prefix("com.apple.itunes:") {
        return vec![name.to_string(), format!("----:{lower}")];
    }
    if let Some(name) = lower.strip_prefix("----:com.apple.itunes:") {
        return vec![name.to_string(), lower.clone()];
    }
    vec![lower]
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::SignedInt(n) => Some(n.to_string()),
        Value::UnsignedInt(n) => Some(n.to_string()),
        Value::Float(f) => Some(f.to_string()),
        Value::Boolean(b) => Some(if *b { "1".into() } else { "0".into() }),
        Value::Flag => Some("1".into()),
        Value::Binary(bytes) => std::str::from_utf8(bytes)
            .ok()
            .map(|s| s.trim_end_matches('\0').to_string()),
    }
}

/// What a file's tags hold before they are named: values by key, values symphonia named from
/// MP4 atoms, and ID3's musician credits.
#[derive(Default)]
struct Gathered {
    keyed: HashMap<String, Vec<String>>,
    atoms: HashMap<&'static str, Vec<String>>,
    credits: Vec<(String, String)>,
    lists: HashMap<String, Vec<String>>,
    year: Option<String>,
    day_month: Option<String>,
}

/// One tag found under its own key.
fn keep(found: &mut Gathered, key: &str, value: &str, id3: bool) {
    let parts: Vec<String> = value.split('\0').filter(|p| !p.is_empty()).map(String::from).collect();
    let lower = key.to_lowercase();
    // ID3's people lists alternate roles and names, across as many tags as it takes.
    if matches!(lower.as_str(), "tipl" | "ipls" | "tmcl") {
        found
            .lists
            .entry(lower)
            .or_default()
            .extend(value.split('\0').map(String::from));
        return;
    }
    // ID3v2.3 keeps the day and month apart from the year.
    if id3 && lower == "tdat" {
        found.day_month = parts.first().cloned();
        return;
    }
    if id3 && lower == "tyer" {
        found.year = parts.first().cloned();
    }
    for name in candidates(key, id3) {
        found.keyed.entry(name).or_default().extend(parts.iter().cloned());
    }
}

fn gather(revision: &MetadataRevision, id3: bool, found: &mut Gathered, picture: &mut Option<Vec<u8>>) {
    for tag in revision.tags() {
        let Some(value) = text(&tag.value) else { continue };
        if tag.key.is_empty() {
            if let Some(name) = tag.std_key.and_then(atom) {
                found
                    .atoms
                    .entry(name)
                    .or_default()
                    .extend(value.split('\0').filter(|p| !p.is_empty()).map(String::from));
            }
            continue;
        }
        keep(found, &tag.key, &value, id3);
    }
    let front = revision
        .visuals()
        .iter()
        .find(|v| v.usage == Some(StandardVisualKey::FrontCover));
    if let Some(visual) = front.or_else(|| revision.visuals().first())
        && (picture.is_none() || front.is_some())
    {
        *picture = Some(visual.data.to_vec());
    }
}

/// `Name (role)` as a role and a name, as Vorbis performer credits are written.
fn credit(value: &str) -> (String, String) {
    let bytes = value.as_bytes();
    for open in (0..bytes.len()).filter(|&i| bytes[i] == b'(') {
        let mut at = open + 1;
        let plain = |at: &mut usize| {
            let start = *at;
            while *at < bytes.len() && bytes[*at] != b'(' && bytes[*at] != b')' {
                *at += 1;
            }
            *at > start
        };
        if !plain(&mut at) {
            continue;
        }
        while at < bytes.len() && bytes[at] == b'(' {
            let mut inner = at + 1;
            plain(&mut inner);
            if inner < bytes.len() && bytes[inner] == b')' {
                at = inner + 1;
                plain(&mut at);
            } else {
                break;
            }
        }
        if at < bytes.len() && bytes[at] == b')' {
            let role = &value[open + 1..at];
            let name = value.replacen(&format!("({role})"), "", 1);
            return (role.trim().to_lowercase(), name.trim().to_string());
        }
    }
    (String::new(), value.to_string())
}

/// Each word's first letter capitalised.
fn title_case(text: &str) -> String {
    let mut titled = String::with_capacity(text.len());
    let mut in_word = false;
    for c in text.chars() {
        if in_word {
            titled.extend(c.to_lowercase());
        } else {
            titled.extend(c.to_uppercase());
        }
        in_word = c.is_alphanumeric() || c == '\'' || c == '’';
    }
    titled
}

/// The tags under the library's names, from what the file holds; `comments` are ID3's comment
/// frames without a description, read apart because symphonia drops descriptions.
fn named(mut found: Gathered, id3: Option<Frames>) -> (BTreeMap<String, Vec<String>>, Vec<(String, String)>) {
    for (list, values) in std::mem::take(&mut found.lists) {
        for pair in values.chunks(2).filter(|p| p.len() == 2) {
            let role = pair[0].to_lowercase();
            if list == "tmcl" {
                found.credits.push((role, pair[1].clone()));
            } else {
                found
                    .keyed
                    .entry(format!("{list}:{role}"))
                    .or_default()
                    .push(pair[1].clone());
            }
        }
    }
    let comm = found.keyed.remove("comm").unwrap_or_default();
    // A year with its day and month, as ID3v2.3 splits them, is one date.
    if let (Some(year), Some(day_month)) = (&found.year, &found.day_month)
        && year.len() == 4
        && day_month.len() == 4
        && let Some(dates) = found.keyed.get_mut("date")
        && let Some(at) = dates.iter().position(|d| d == year)
    {
        dates[at] = format!("{year}-{}-{}", &day_month[2..], &day_month[..2]);
    }
    match &id3 {
        Some(frames) => {
            found
                .keyed
                .entry("comment".into())
                .or_default()
                .extend(frames.comments.iter().cloned());
            if let Some(id) = &frames.recording_id {
                found
                    .keyed
                    .insert("ufid:http://musicbrainz.org".into(), vec![id.clone()]);
            }
        }
        None => found.keyed.entry("comment".into()).or_default().extend(comm),
    }
    let mut tags = BTreeMap::new();
    for (name, aliases) in ALIASES {
        let mut values: Vec<String> = aliases
            .iter()
            .flat_map(|alias| found.keyed.get(*alias).cloned().unwrap_or_default())
            .collect();
        values.extend(found.atoms.get(name).cloned().unwrap_or_default());
        if let Some((_, separators)) = SPLIT.iter().find(|(n, _)| n == name) {
            values = split(&values, separators);
        }
        let mut kept: Vec<String> = Vec::new();
        for value in values {
            let value = checked(name, &value);
            if !value.is_empty() && !kept.contains(&value) {
                kept.push(value);
            }
        }
        if !kept.is_empty() {
            tags.insert(name.to_string(), kept);
        }
    }
    let mut performers: Vec<(String, String)> = found.credits;
    performers.extend(tags.remove("performer").unwrap_or_default().iter().map(|v| credit(v)));
    let performers = performers
        .into_iter()
        .map(|(role, name)| (title_case(&role), name))
        .collect();
    (tags, performers)
}

/// ID3's movement `n/N` as the movement and, when every value has one, the movement total.
fn movements(tags: &mut BTreeMap<String, Vec<String>>) {
    let values = tags.get("movement").cloned().unwrap_or_default();
    if !values.iter().any(|v| v.contains('/')) {
        return;
    }
    let cut: Vec<(String, Option<String>)> = values
        .iter()
        .map(|v| match v.split_once('/') {
            Some((n, of)) => (n.to_string(), Some(of.to_string())),
            None => (v.clone(), None),
        })
        .collect();
    tags.insert("movement".into(), cut.iter().map(|(n, _)| n.clone()).collect());
    if cut.iter().all(|(_, of)| of.is_some()) && !tags.contains_key("movementtotal") {
        tags.insert(
            "movementtotal".into(),
            cut.into_iter().filter_map(|(_, of)| of).collect(),
        );
    }
}

/// Every tag in the file as it is read: its key, the name it is kept under, its value.
pub fn raw_tags(path: &Path) -> Result<Vec<(String, Option<&'static str>, String)>, String> {
    if let Some(mp4) = mp4::read(path) {
        let name = |key: &str| {
            ALIASES
                .iter()
                .find(|(_, aliases)| aliases.contains(&key))
                .map(|(name, _)| *name)
        };
        return Ok(mp4
            .tags
            .into_iter()
            .flat_map(|(key, values)| values.into_iter().map(move |value| (key.clone(), name(&key), value)))
            .collect());
    }
    let mp3 = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    let file = File::open(path).map_err(|e| e.to_string())?;
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut probed = symphonia::default::get_probe()
        .format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| e.to_string())?;
    let mut listed = Vec::new();
    let mut add = |revision: &MetadataRevision| {
        for tag in revision.tags() {
            let name = if tag.key.is_empty() {
                tag.std_key.and_then(atom)
            } else {
                candidates(&tag.key, mp3).iter().find_map(|key| {
                    ALIASES
                        .iter()
                        .find(|(_, aliases)| aliases.contains(&key.as_str()))
                        .map(|(name, _)| *name)
                })
            };
            listed.push((
                tag.key.clone(),
                name,
                text(&tag.value).unwrap_or_else(|| "(binary)".into()),
            ));
        }
    };
    if let Some(metadata) = probed.metadata.get()
        && let Some(revision) = metadata.current()
    {
        add(revision);
    }
    if let Some(revision) = probed.format.metadata().current() {
        add(revision);
    }
    Ok(listed)
}

/// The lyrics tags, taken out of the tags, in no particular language.
fn untagged_lyrics(tags: &mut BTreeMap<String, Vec<String>>) -> Vec<(String, String)> {
    tags.remove("lyrics")
        .unwrap_or_default()
        .into_iter()
        .map(|text| ("xxx".to_string(), text))
        .collect()
}

/// A track or disc total from `n/total` when no total tag gives it.
fn totals(tags: &mut BTreeMap<String, Vec<String>>) {
    for (number, total) in [("tracknumber", "tracktotal"), ("discnumber", "disctotal")] {
        let given = tags.get(number).and_then(|v| v.first()).cloned().unwrap_or_default();
        if !tags.contains_key(total)
            && let Some((_, of)) = given.split_once('/')
            && !of.trim().is_empty()
        {
            tags.insert(total.to_string(), vec![of.trim().to_string()]);
        }
    }
    movements(tags);
}

/// A FLAC file read from its blocks.
fn from_flac(flac: flac::Flac) -> FileTags {
    let mut gathered = Gathered::default();
    for (key, value) in &flac.comments {
        keep(&mut gathered, key, value, false);
    }
    let mut found = FileTags::default();
    (found.tags, found.performers) = named(gathered, None);
    found.lyrics = untagged_lyrics(&mut found.tags);
    totals(&mut found.tags);
    found.picture = flac.picture;
    found.sample_rate = flac.sample_rate;
    found.channels = flac.channels;
    found.bit_depth = flac.bits_per_sample;
    found.codec = "FLAC".into();
    let milliseconds = (flac.samples as f64 * 1000.0 / flac.sample_rate as f64).round() as i64;
    if milliseconds > 0 {
        found.bit_rate = (flac.stream_length as f64 * 8.0 / milliseconds as f64).round() as i64;
    }
    found.duration = milliseconds as f64 / 1000.0;
    found
}

/// An MP4 file read from its atoms, its tags already named as Navidrome receives them.
fn from_mp4(mp4: mp4::Mp4) -> FileTags {
    let gathered = Gathered {
        keyed: mp4.tags.into_iter().collect(),
        ..Gathered::default()
    };
    let mut found = FileTags::default();
    (found.tags, found.performers) = named(gathered, None);
    found.lyrics = untagged_lyrics(&mut found.tags);
    totals(&mut found.tags);
    found.picture = mp4.picture;
    found.sample_rate = mp4.sample_rate;
    found.channels = mp4.channels;
    found.bit_depth = mp4.bits_per_sample;
    found.codec = mp4.codec.into();
    found.bit_rate = mp4.bitrate;
    found.duration = mp4.length as f64 / 1000.0;
    found
}

pub fn read(path: &Path) -> Result<FileTags, String> {
    if let Some(flac) = flac::read(path) {
        return Ok(from_flac(flac));
    }
    if let Some(mp4) = mp4::read(path) {
        return Ok(from_mp4(mp4));
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut probed = symphonia::default::get_probe()
        .format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| e.to_string())?;
    let mut found = FileTags::default();
    let (mut own, mut outer) = (Gathered::default(), Gathered::default());
    let mp3 = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    let (mut own_picture, mut outer_picture) = (None, None);
    if let Some(revision) = probed.format.metadata().current() {
        gather(revision, mp3, &mut own, &mut own_picture);
    }
    if let Some(metadata) = probed.metadata.get()
        && let Some(revision) = metadata.current()
    {
        gather(revision, true, &mut outer, &mut outer_picture);
    }
    // The format's own tags, else a tag in front of it (an MP3's ID3), as TagLib reads them.
    let empty = |g: &Gathered| g.keyed.is_empty() && g.atoms.is_empty() && g.lists.is_empty();
    let gathered = if empty(&own) { outer } else { own };
    found.picture = own_picture.or(outer_picture);
    let frames = if mp3 { id3::frames(path) } else { None };
    let frame_lyrics = frames.as_ref().map(|f| f.lyrics.clone());
    (found.tags, found.performers) = named(gathered, frames);
    found.lyrics = untagged_lyrics(&mut found.tags);
    // An MP3's lyrics frames are read apart: symphonia drops their line breaks and language.
    if let Some(lyrics) = frame_lyrics {
        found.lyrics = lyrics;
    }
    totals(&mut found.tags);
    let track = probed.format.default_track().ok_or("no audio track")?.clone();
    let params = &track.codec_params;
    found.sample_rate = params.sample_rate.unwrap_or(0) as i64;
    found.channels = params.channels.map(|c| c.count() as i64).unwrap_or(0);
    found.bit_depth = params.bits_per_sample.unwrap_or(0) as i64;
    found.codec = symphonia::default::get_codecs()
        .get_codec(params.codec)
        .map(|d| d.short_name.to_uppercase())
        .unwrap_or_default();
    // An MP3's length comes from its headers, without reading the audio.
    if let Some((length, kbps)) = if mp3 { id3::length(path) } else { None } {
        (found.duration, found.bit_rate) = (length as f64 / 1000.0, kbps);
        return Ok(found);
    }
    let (mut frames, mut bytes) = (0u64, 0u64);
    while let Ok(packet) = probed.format.next_packet() {
        if packet.track_id() == track.id {
            frames += packet.dur;
            bytes += packet.data.len() as u64;
        }
    }
    if let Some(counted) = params.n_frames.filter(|n| *n > 0) {
        frames = counted;
    }
    let seconds = match params.time_base {
        Some(base) => {
            let time = base.calc_time(frames);
            time.seconds as f64 + time.frac
        }
        None if found.sample_rate > 0 => frames as f64 / found.sample_rate as f64,
        None => 0.0,
    };
    // Lengths are kept to the millisecond, as TagLib gives them.
    let milliseconds = (seconds * 1000.0).round() as i64;
    if milliseconds > 0 {
        found.bit_rate = (bytes as f64 * 8.0 / milliseconds as f64).round() as i64;
    }
    found.duration = milliseconds as f64 / 1000.0;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn values_split_at_any_separator_whatever_its_case() {
        assert_eq!(
            split(&strings(&["Rock; Pop/rock , Pop"]), &[";", "/", ","]),
            ["Rock", "Pop", "rock"]
        );
        assert_eq!(
            split(&strings(&["Artist A FEAT. Artist B / Artist C"]), &[" / ", " feat. "]),
            ["Artist A", "Artist B", "Artist C"]
        );
        assert_eq!(split(&strings(&["A;B"]), &["; "]), ["A;B"]);
    }

    #[test]
    fn performer_credits_read_as_role_and_name() {
        assert_eq!(
            credit("Test Singer (lead vocals)"),
            ("lead vocals".into(), "Test Singer".into())
        );
        assert_eq!(
            credit("Test Drummer (drums (drum set))"),
            ("drums (drum set)".into(), "Test Drummer".into())
        );
        assert_eq!(credit("Test Band"), (String::new(), "Test Band".into()));
        assert_eq!(title_case("drums [drum set]"), "Drums [Drum Set]");
    }

    #[test]
    fn tags_are_named_from_their_keys_in_the_mappings_order() {
        let mut found = Gathered::default();
        for (key, values) in [
            ("discnumber", &["2"][..]),
            ("disc", &["1"][..]),
            ("txxx:album artist", &["Test Artist"][..]),
            ("comm", &["Short", "Full comment"][..]),
            ("writer", &["Composer A/Composer B"][..]),
            ("performer", &["Test Singer (vocals)"][..]),
        ] {
            for candidate in candidates(key, false) {
                found.keyed.insert(candidate, strings(values));
            }
        }
        found.atoms.insert("releasedate", strings(&["2001-02-03"]));
        found.credits.push(("guitar".into(), "Test Player".into()));
        let id3 = Frames {
            recording_id: Some("rec".into()),
            comments: strings(&["Full comment"]),
            lyrics: Vec::new(),
        };
        let (tags, performers) = named(found, Some(id3));
        assert_eq!(tags["discnumber"], ["1", "2"]);
        assert_eq!(tags["albumartist"], ["Test Artist"]);
        assert_eq!(tags["comment"], ["Full comment"]);
        assert_eq!(tags["composer"], ["Composer A/Composer B"]);
        assert_eq!(tags["releasedate"], ["2001-02-03"]);
        assert!(
            !tags.contains_key("musicbrainz_recordingid"),
            "an id that is not a UUID is dropped"
        );
        assert_eq!(
            performers,
            [
                ("Guitar".to_string(), "Test Player".to_string()),
                ("Vocals".into(), "Test Singer".into())
            ]
        );
        assert_eq!(
            candidates("com.apple.iTunes:ALBUMVERSION", false),
            ["albumversion", "----:com.apple.itunes:albumversion"]
        );
        assert_eq!(candidates("TYER", true), ["date"]);
        assert!(
            candidates("TSSE", true).is_empty(),
            "frames TagLib does not name are not read"
        );
        assert_eq!(
            candidates("TXXX:ALBUM ARTIST", true),
            ["album artist", "txxx:album artist"]
        );
    }
}
