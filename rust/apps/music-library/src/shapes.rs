//! Songs, albums and artists as Subsonic and OpenSubsonic describe them, built from the
//! library database's rows: `media_file`, `album` and `artist`, the user's `annotation`
//! (plays, rating, star), the tags and participants each row keeps as JSON, and the hash each
//! item's cover id ends in (`item_artwork`), so the ids match what the apps already cached.
//!
//! Fields OpenSubsonic always sends are always here, empty or zero; the rest only when set.

use serde_json::{Map, Value, json};

use crate::catalogue::Context;
use crate::database::Record;
use crate::times;

/// The roles listed as contributors, in this order; artists and album artists are apart.
pub const CONTRIBUTOR_ROLES: &[&str] = &[
    "composer",
    "lyricist",
    "arranger",
    "conductor",
    "director",
    "engineer",
    "mixer",
    "producer",
    "remixer",
    "djmixer",
    "performer",
];
pub const SEPARATOR: &str = " • ";

pub fn content_type(suffix: &str) -> &'static str {
    match suffix.to_lowercase().as_str() {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" | "m4b" | "mp4" | "alac" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/x-wav",
        "aif" | "aiff" => "audio/x-aiff",
        "wma" => "audio/x-ms-wma",
        "ape" => "audio/x-monkeys-audio",
        "wv" => "audio/x-wavpack",
        "dsf" | "dff" => "audio/dsd",
        "mpc" => "audio/x-musepack",
        _ => "application/octet-stream",
    }
}

fn parsed(text: &str) -> Map<String, Value> {
    serde_json::from_str(text).unwrap_or_default()
}

/// A tag's values, in order.
pub fn values(tags: &Map<String, Value>, name: &str) -> Vec<String> {
    tags.get(name)
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.get("value").and_then(Value::as_str))
                .filter(|value| !value.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn links(participants: &Map<String, Value>, role: &str) -> Vec<Value> {
    participants
        .get(role)
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(|e| json!({"id": e["id"], "name": e["name"]}))
                .collect()
        })
        .unwrap_or_default()
}

/// A rating or a gain as Go writes it: 5.0 is 5, 4.5 stays.
fn number(value: f64) -> Value {
    if value.fract() == 0.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn date(text: &str) -> Value {
    let mut out = Map::new();
    for (key, part) in ["year", "month", "day"].iter().zip(text.split('-')) {
        if let Ok(n) = part.parse::<i64>()
            && n != 0
        {
            out.insert(key.to_string(), json!(n));
        }
    }
    Value::Object(out)
}

fn explicit(status: &str) -> &str {
    match status {
        "e" => "explicit",
        "c" => "clean",
        other => other,
    }
}

/// The title with its subtitle, as clients are told it: `Title (Subtitle)`.
pub fn full_title(row: &Record) -> String {
    let tags = parsed(&row.text("tags"));
    match values(&tags, "subtitle").first() {
        Some(subtitle) => format!("{} ({subtitle})", row.text("title")),
        None => row.text("title"),
    }
}

/// The album's name with its version: `Album (Deluxe Edition)`.
pub fn full_album(row: &Record, name_column: &str) -> String {
    let tags = parsed(&row.text("tags"));
    match values(&tags, "albumversion").first() {
        Some(version) => format!("{} ({version})", row.text(name_column)),
        None => row.text(name_column),
    }
}

fn annotated(shape: &mut Map<String, Value>, note: Option<&Record>) {
    let Some(note) = note else { return };
    if note.int("play_count") > 0 {
        shape.insert("playCount".into(), json!(note.int("play_count")));
    }
    if note.flag("starred") {
        shape.insert("starred".into(), json!(times::api(&note.text("starred_at"))));
    }
}

fn played(shape: &mut Map<String, Value>, note: Option<&Record>) {
    if let Some(note) = note
        && note.int("play_count") > 0
        && let Some(date) = note.opt_text("play_date")
    {
        shape.insert("played".into(), json!(times::api(&date)));
    }
}

/// A song's cover id: its own picture, else its disc's when it has a disc number, else the
/// album's; none when the album has no picture either.
pub fn song_cover(context: &Context, row: &Record) -> Option<String> {
    let id = row.text("id");
    let own = context.artwork_hash("mf", &id);
    let suffix = if own.is_empty() {
        String::new()
    } else {
        format!("_{own}")
    };
    if row.flag("has_cover_art") {
        return Some(format!("mf-{id}{suffix}"));
    }
    let album = row.text("album_id");
    if row.int("disc_number") > 0 {
        return Some(format!("dc-{album}:{}{suffix}", row.int("disc_number")));
    }
    let album_hash = context.artwork_hash("al", &album);
    (!album_hash.is_empty()).then(|| format!("al-{album}_{album_hash}"))
}

fn clean(name: &str) -> String {
    name.replace('/', "_")
}

/// Where Subsonic clients are told a song is: album artist, album, the disc and track, and the
/// title, as a path, so no real path is shown.
pub fn fake_path(row: &Record) -> String {
    let mut path = format!(
        "{}/{}/",
        clean(&row.text("album_artist")),
        clean(&full_album(row, "album"))
    );
    if row.int("disc_number") != 0 {
        path.push_str(&format!("{:02}-", row.int("disc_number")));
    }
    if row.int("track_number") != 0 {
        path.push_str(&format!("{:02} - ", row.int("track_number")));
    }
    path + &format!("{}.{}", clean(&full_title(row)), row.text("suffix"))
}

pub fn contributors(participants: &Map<String, Value>) -> Vec<Value> {
    let mut listed = Vec::new();
    for role in CONTRIBUTOR_ROLES {
        for entry in participants.get(*role).and_then(Value::as_array).into_iter().flatten() {
            let mut item = Map::new();
            item.insert("role".into(), json!(role));
            if let Some(sub) = entry.get("subRole").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                item.insert("subRole".into(), json!(sub));
            }
            item.insert("artist".into(), json!({"id": entry["id"], "name": entry["name"]}));
            listed.push(Value::Object(item));
        }
    }
    listed
}

fn works(tags: &Map<String, Value>) -> Vec<Value> {
    let ids = values(tags, "musicbrainz_workid");
    values(tags, "work")
        .into_iter()
        .enumerate()
        .map(|(index, name)| match ids.get(index) {
            Some(id) => json!({"name": name, "musicBrainzId": id}),
            None => json!({"name": name}),
        })
        .collect()
}

/// A `child`: one song, with the user's annotation.
pub fn song(context: &Context, row: &Record, note: Option<&Record>) -> Value {
    let tags = parsed(&row.text("tags"));
    let participants = parsed(&row.text("participants"));
    let genres = values(&tags, "genre");
    let mut shape = Map::new();
    let put = |shape: &mut Map<String, Value>, key: &str, value: Value| {
        shape.insert(key.to_string(), value);
    };
    put(&mut shape, "id", json!(row.text("id")));
    put(&mut shape, "parent", json!(row.text("album_id")));
    put(&mut shape, "isDir", json!(false));
    put(&mut shape, "title", json!(full_title(row)));
    put(&mut shape, "album", json!(full_album(row, "album")));
    put(&mut shape, "artist", json!(row.text("artist")));
    for (key, column) in [
        ("track", "track_number"),
        ("year", "year"),
        ("discNumber", "disc_number"),
    ] {
        if row.int(column) != 0 {
            put(&mut shape, key, json!(row.int(column)));
        }
    }
    if let Some(genre) = genres.first().cloned().or_else(|| row.opt_text("genre")) {
        put(&mut shape, "genre", json!(genre));
    }
    if let Some(cover) = song_cover(context, row) {
        put(&mut shape, "coverArt", json!(cover));
    }
    put(&mut shape, "size", json!(row.int("size")));
    put(&mut shape, "contentType", json!(content_type(&row.text("suffix"))));
    put(&mut shape, "suffix", json!(row.text("suffix")));
    if row.int("duration") != 0 {
        put(&mut shape, "duration", json!(row.int("duration")));
    }
    if row.int("bit_rate") != 0 {
        put(&mut shape, "bitRate", json!(row.int("bit_rate")));
    }
    put(&mut shape, "path", json!(fake_path(row)));
    put(&mut shape, "created", json!(times::api(&row.text("created_at"))));
    put(&mut shape, "albumId", json!(row.text("album_id")));
    put(&mut shape, "artistId", json!(row.text("artist_id")));
    put(&mut shape, "type", json!("music"));
    annotated(&mut shape, note);
    if let Some(note) = note
        && note.int("rating") > 0
    {
        put(&mut shape, "userRating", json!(note.int("rating")));
    }
    if let Some(average) = row.real("average_rating").filter(|a| *a != 0.0) {
        put(&mut shape, "averageRating", number(average));
    }
    played(&mut shape, note);
    let mut gain = Map::new();
    for (key, column) in [
        ("trackGain", "rg_track_gain"),
        ("albumGain", "rg_album_gain"),
        ("trackPeak", "rg_track_peak"),
        ("albumPeak", "rg_album_peak"),
    ] {
        if let Some(value) = row.real(column).filter(|v| *v != 0.0) {
            gain.insert(key.into(), number(value));
        }
    }
    let composers: Vec<String> = participants
        .get("composer")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| e["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    put(&mut shape, "bpm", json!(row.int("bpm")));
    put(&mut shape, "comment", json!(row.text("comment")));
    put(&mut shape, "sortName", json!(row.text("order_title")));
    put(&mut shape, "mediaType", json!("song"));
    put(&mut shape, "musicBrainzId", json!(row.text("mbz_recording_id")));
    put(&mut shape, "isrc", json!(values(&tags, "isrc")));
    put(
        &mut shape,
        "genres",
        json!(genres.iter().map(|g| json!({"name": g})).collect::<Vec<_>>()),
    );
    put(&mut shape, "replayGain", Value::Object(gain));
    put(&mut shape, "channelCount", json!(row.int("channels")));
    put(&mut shape, "samplingRate", json!(row.int("sample_rate")));
    put(&mut shape, "bitDepth", json!(row.int("bit_depth")));
    put(&mut shape, "moods", json!(values(&tags, "mood")));
    put(&mut shape, "artists", json!(links(&participants, "artist")));
    put(&mut shape, "displayArtist", json!(row.text("artist")));
    put(&mut shape, "albumArtists", json!(links(&participants, "albumartist")));
    put(&mut shape, "displayAlbumArtist", json!(row.text("album_artist")));
    put(&mut shape, "contributors", json!(contributors(&participants)));
    put(&mut shape, "displayComposer", json!(composers.join(SEPARATOR)));
    put(
        &mut shape,
        "explicitStatus",
        json!(explicit(&row.text("explicit_status"))),
    );
    put(&mut shape, "groupings", json!(values(&tags, "grouping")));
    put(&mut shape, "works", json!(works(&tags)));
    put(&mut shape, "movements", json!(values(&tags, "movementname")));
    Value::Object(shape)
}

/// An `albumID3`, with the user's annotation.
pub fn album(context: &Context, row: &Record, note: Option<&Record>) -> Value {
    let tags = parsed(&row.text("tags"));
    let participants = parsed(&row.text("participants"));
    let genres = values(&tags, "genre");
    let id = row.text("id");
    let mut shape = Map::new();
    shape.insert("id".into(), json!(id));
    shape.insert("name".into(), json!(full_album(row, "name")));
    if let Some(artist) = row.opt_text("album_artist") {
        shape.insert("artist".into(), json!(artist));
    }
    if let Some(artist_id) = row.opt_text("album_artist_id") {
        shape.insert("artistId".into(), json!(artist_id));
    }
    let hash = context.artwork_hash("al", &id);
    if !hash.is_empty() {
        shape.insert("coverArt".into(), json!(format!("al-{id}_{hash}")));
    }
    shape.insert("songCount".into(), json!(row.int("song_count")));
    shape.insert("duration".into(), json!(row.int("duration")));
    shape.insert("created".into(), json!(times::api(&row.text("created_at"))));
    annotated(&mut shape, note);
    let year = match row.int("max_original_year") {
        0 => row.int("max_year"),
        original => original,
    };
    if year != 0 {
        shape.insert("year".into(), json!(year));
    }
    if let Some(genre) = genres.first().cloned().or_else(|| row.opt_text("genre")) {
        shape.insert("genre".into(), json!(genre));
    }
    played(&mut shape, note);
    shape.insert("userRating".into(), json!(note.map(|n| n.int("rating")).unwrap_or(0)));
    if let Some(average) = row.real("average_rating").filter(|a| *a != 0.0) {
        shape.insert("averageRating".into(), number(average));
    }
    let discs = parsed(&row.text("discs"));
    let mut numbered: Vec<(i64, String)> = discs
        .iter()
        .filter_map(|(disc, title)| {
            disc.parse::<i64>()
                .ok()
                .map(|n| (n, title.as_str().unwrap_or("").to_string()))
        })
        .collect();
    numbered.sort();
    let listed = numbered.len() > 1 || numbered.iter().any(|(_, title)| !title.is_empty());
    let titles: Vec<Value> = if listed {
        numbered
            .iter()
            .map(|(disc, title)| json!({"disc": disc, "title": title, "coverArt": format!("dc-{id}:{disc}")}))
            .collect()
    } else {
        Vec::new()
    };
    let release = row.text("release_date");
    let types = values(&tags, "releasetype");
    shape.insert(
        "genres".into(),
        json!(genres.iter().map(|g| json!({"name": g})).collect::<Vec<_>>()),
    );
    shape.insert("musicBrainzId".into(), json!(row.text("mbz_album_id")));
    shape.insert("isCompilation".into(), json!(row.flag("compilation")));
    shape.insert("sortName".into(), json!(row.text("order_album_name")));
    shape.insert("discTitles".into(), json!(titles));
    shape.insert("originalReleaseDate".into(), date(&row.text("original_date")));
    shape.insert("releaseDate".into(), date(&release));
    shape.insert("releaseTypes".into(), json!(types));
    shape.insert(
        "recordLabels".into(),
        json!(
            values(&tags, "recordlabel")
                .iter()
                .map(|l| json!({"name": l}))
                .collect::<Vec<_>>()
        ),
    );
    shape.insert("moods".into(), json!(values(&tags, "mood")));
    shape.insert("artists".into(), json!(links(&participants, "albumartist")));
    shape.insert("displayArtist".into(), json!(row.text("album_artist")));
    shape.insert("explicitStatus".into(), json!(explicit(&row.text("explicit_status"))));
    shape.insert(
        "version".into(),
        json!(values(&tags, "albumversion").first().cloned().unwrap_or_default()),
    );
    Value::Object(shape)
}

/// An `artistID3`: its albums counted in the role it is listed for (`counting`), its roles
/// those it has songs in.
pub fn artist(
    context: &Context,
    row: &Record,
    note: Option<&Record>,
    stats: Map<String, Value>,
    counting: &str,
) -> Value {
    let id = row.text("id");
    let mut shape = Map::new();
    shape.insert("id".into(), json!(id));
    shape.insert("name".into(), json!(row.text("name")));
    let hash = context.artwork_hash("ar", &id);
    if !hash.is_empty() {
        let cover = format!("ar-{id}_{hash}");
        shape.insert("artistImageUrl".into(), json!(context.image_url(&cover, 600)));
        shape.insert("coverArt".into(), json!(cover));
    }
    let albums = stats
        .get(counting)
        .and_then(|t| t.get("a"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    shape.insert("albumCount".into(), json!(albums));
    if let Some(note) = note {
        if note.flag("starred") {
            shape.insert("starred".into(), json!(times::api(&note.text("starred_at"))));
        }
        if note.int("rating") > 0 {
            shape.insert("userRating".into(), json!(note.int("rating")));
        }
    }
    if let Some(average) = row.real("average_rating").filter(|a| *a != 0.0) {
        shape.insert("averageRating".into(), number(average));
    }
    shape.insert("musicBrainzId".into(), json!(row.text("mbz_artist_id")));
    shape.insert("sortName".into(), json!(row.text("order_artist_name")));
    shape.insert(
        "roles".into(),
        json!(
            stats
                .keys()
                .filter(|role| *role != "total")
                .cloned()
                .collect::<Vec<_>>()
        ),
    );
    Value::Object(shape)
}
