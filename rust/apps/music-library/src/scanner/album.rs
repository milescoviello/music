//! An album's row built from all its songs, missing ones too, taken in path order as the copied
//! rows were built: the names from the last song, dates and comment only when every song agrees,
//! ids and gains the most frequent, tags by how many songs carry them, the picture from the
//! lowest disc that has one.

use std::collections::{BTreeMap, HashMap};

use rusqlite::types::Value as Sql;
use rusqlite::{Transaction, params};
use serde_json::{Map, Value, json};

use super::{people, rows};
use crate::database::Record;
use crate::times;

/// The tags an album keeps from its songs.
pub const ALBUM_TAGS: &[&str] = &[
    "albumversion",
    "disctotal",
    "genre",
    "grouping",
    "media",
    "mood",
    "recordlabel",
    "releasecountry",
    "releasestatus",
    "releasetype",
    "tracktotal",
];
const VARIOUS_ARTISTS_ID: &str = "63sqASlAfjbGMuLP4JhnZU";

/// The one value every song has, else nothing.
fn agreed(songs: &[Record], column: &str) -> String {
    let mut seen: Vec<String> = Vec::new();
    for song in songs {
        let value = song.text(column);
        if !seen.contains(&value) {
            seen.push(value);
        }
    }
    if seen.len() == 1 { seen.remove(0) } else { String::new() }
}

/// The value most songs have, leaving out empty ones; the first to get there on a tie.
fn most_frequent<T: PartialEq + Clone>(values: impl Iterator<Item = Option<T>>) -> Option<T> {
    let mut counts: Vec<(T, usize)> = Vec::new();
    let mut best: Option<(T, usize)> = None;
    for value in values.flatten() {
        let count = match counts.iter_mut().find(|(v, _)| *v == value) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                counts.push((value.clone(), 1));
                1
            }
        };
        if best.as_ref().is_none_or(|(_, top)| count > *top) {
            best = Some((value, count));
        }
    }
    best.map(|(v, _)| v)
}

/// The smallest year above zero, and the largest.
fn years(songs: &[Record], column: &str) -> (i64, i64) {
    let values: Vec<i64> = songs.iter().map(|s| s.int(column)).collect();
    let positive = values.iter().copied().filter(|y| *y > 0).min().unwrap_or(0);
    (positive, values.iter().copied().max().unwrap_or(0))
}

/// Each song's participants merged, by role, each artist once per sub-role.
pub fn merge_participants(songs: &[Record]) -> Map<String, Value> {
    let mut merged: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for song in songs {
        let participants: Map<String, Value> = serde_json::from_str(&song.text("participants")).unwrap_or_default();
        for (role, entries) in participants {
            let listed = merged.entry(role).or_default();
            for entry in entries.as_array().into_iter().flatten() {
                if !listed
                    .iter()
                    .any(|e| e["id"] == entry["id"] && e["subRole"] == entry["subRole"])
                {
                    listed.push(entry.clone());
                }
            }
        }
    }
    merged
        .into_iter()
        .map(|(role, entries)| (role, Value::Array(entries)))
        .collect()
}

/// The album-level tags of the songs, each tag's values ordered by how many songs carry them,
/// then by which came first.
pub fn merge_tags(songs: &[Record]) -> Map<String, Value> {
    let mut seen: BTreeMap<String, Vec<(Value, usize)>> = BTreeMap::new();
    for song in songs {
        let tags: Map<String, Value> = serde_json::from_str(&song.text("tags")).unwrap_or_default();
        for (name, entries) in tags.into_iter().filter(|(n, _)| ALBUM_TAGS.contains(&n.as_str())) {
            let listed = seen.entry(name).or_default();
            for entry in entries.as_array().into_iter().flatten() {
                match listed.iter_mut().find(|(e, _)| e["id"] == entry["id"]) {
                    Some((_, count)) => *count += 1,
                    None => listed.push((entry.clone(), 1)),
                }
            }
        }
    }
    seen.into_iter()
        .map(|(name, mut listed)| {
            // A stable sort keeps the first seen first among equal counts.
            listed.sort_by_key(|e| std::cmp::Reverse(e.1));
            (name, Value::Array(listed.into_iter().map(|(e, _)| e).collect()))
        })
        .collect()
}

/// The song whose picture the album shows: one with a picture on the lowest disc, else the
/// last one with a picture.
fn embedded_art(songs: &[Record]) -> String {
    let (mut path, mut disc) = (String::new(), 0);
    for song in songs.iter().filter(|s| s.flag("has_cover_art")) {
        let (here, number) = (song.text("path"), song.int("disc_number"));
        if disc == 0 || (number < disc && number > 0) || (number == disc && here < path) {
            (path, disc) = (here, number);
        }
    }
    path
}

/// Writes the album's row and its artist and genre links. `read_names` holds the names and sort
/// names of the songs read in this scan: when every song of the album was, its search text has
/// the sort names too.
pub fn write(
    t: &Transaction,
    library_id: i64,
    id: &str,
    songs: &[Record],
    read_names: &HashMap<String, Vec<String>>,
    now: f64,
) -> rusqlite::Result<()> {
    let Some(last) = songs.last() else {
        return Ok(());
    };
    let participants = merge_participants(songs);
    let tags = merge_tags(songs);
    let mut discs: BTreeMap<i64, String> = BTreeMap::from([(1, String::new())]);
    for song in songs.iter().filter(|s| s.int("disc_number") > 0) {
        discs.insert(song.int("disc_number"), song.text("disc_subtitle"));
    }
    let mut folders: Vec<String> = Vec::new();
    for song in songs {
        let folder = song.text("folder_id");
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    let compilation = songs.iter().any(|s| s.flag("compilation"));
    let (mut album_artist, mut album_artist_id) = (last.text("album_artist"), last.text("album_artist_id"));
    let first_of = |role: &str| {
        participants
            .get(role)
            .and_then(|e| e.get(0))
            .cloned()
            .unwrap_or_default()
    };
    if !compilation && album_artist_id.is_empty() {
        let artist = first_of("artist");
        album_artist = artist["name"].as_str().unwrap_or("").to_string();
        album_artist_id = artist["id"].as_str().unwrap_or("").to_string();
    } else if compilation {
        let mut ids: Vec<&str> = Vec::new();
        for entry in participants
            .get("albumartist")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(artist) = entry["id"].as_str().filter(|a| !ids.contains(a)) {
                ids.push(artist);
            }
        }
        if ids.len() > 1 {
            album_artist = people::VARIOUS_ARTISTS.to_string();
            album_artist_id = VARIOUS_ARTISTS_ID.to_string();
        }
    }
    let mut names: Vec<String> = Vec::new();
    let mut keep = |name: &str| {
        if !name.is_empty() && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    };
    if songs.iter().all(|s| read_names.contains_key(&s.text("id"))) {
        songs
            .iter()
            .flat_map(|s| &read_names[&s.text("id")])
            .for_each(|n| keep(n));
    } else {
        participants
            .values()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(|e| e["name"].as_str())
            .for_each(&mut keep);
    }
    let name = last.text("album");
    let sort_name = last.text("sort_album_name");
    let versions: Vec<String> = tags
        .get("albumversion")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e["value"].as_str().map(String::from))
        .collect();
    let mut search: Vec<&str> = vec![&name, &sort_name, &album_artist];
    search.extend(names.iter().map(String::as_str));
    search.extend(discs.values().map(String::as_str));
    search.extend(versions.iter().map(String::as_str));
    let mut explicit = "";
    for song in songs {
        match song.text("explicit_status").as_str() {
            "c" if explicit != "e" => explicit = "c",
            "e" => explicit = "e",
            _ => {}
        }
    }
    let (min_year, max_year) = years(songs, "year");
    let (min_original, max_original) = years(songs, "original_year");
    let duration: f32 = songs.iter().map(|s| s.real("duration").unwrap_or(0.0) as f32).sum();
    let created = songs
        .iter()
        .map(|s| s.text("created_at"))
        .filter(|c| !c.is_empty())
        .min()
        .unwrap_or_else(|| times::stored(now, 9));
    let updated = songs.iter().map(|s| s.text("updated_at")).max().unwrap_or_default();
    let born = songs
        .iter()
        .map(|s| s.text("birth_time"))
        .filter(|b| !b.is_empty())
        .min()
        .unwrap_or_default();
    let gain = |column: &str| {
        most_frequent(songs.iter().map(|s| s.real(column).map(f64::to_bits)))
            .map(|bits| Sql::Real(f64::from_bits(bits)))
            .unwrap_or(Sql::Null)
    };
    let frequent_text = |column: &str| {
        most_frequent(songs.iter().map(|s| Some(s.text(column)).filter(|v| !v.is_empty()))).unwrap_or_default()
    };
    let discs_json: Map<String, Value> = discs.iter().map(|(n, s)| (n.to_string(), json!(s))).collect();
    let columns: Vec<(&str, Sql)> = vec![
        ("name", Sql::Text(name.clone())),
        ("embed_art_path", Sql::Text(embedded_art(songs))),
        ("album_artist", Sql::Text(album_artist.clone())),
        ("album_artist_id", Sql::Text(album_artist_id)),
        ("min_year", Sql::Integer(min_year)),
        ("max_year", Sql::Integer(max_year)),
        ("min_original_year", Sql::Integer(min_original)),
        ("max_original_year", Sql::Integer(max_original)),
        ("compilation", Sql::Integer(compilation as i64)),
        ("song_count", Sql::Integer(songs.len() as i64)),
        ("duration", Sql::Real(duration as f64)),
        ("size", Sql::Integer(songs.iter().map(|s| s.int("size")).sum())),
        ("genre", Sql::Text(String::new())),
        ("updated_at", Sql::Text(updated)),
        ("full_text", Sql::Text(rows::full_text(&search))),
        ("date", Sql::Text(agreed(songs, "date"))),
        ("original_date", Sql::Text(agreed(songs, "original_date"))),
        ("release_date", Sql::Text(agreed(songs, "release_date"))),
        ("order_album_name", Sql::Text(last.text("order_album_name"))),
        (
            "order_album_artist_name",
            Sql::Text(last.text("order_album_artist_name")),
        ),
        ("sort_album_name", Sql::Text(sort_name.clone())),
        ("sort_album_artist_name", Sql::Text(last.text("sort_album_artist_name"))),
        ("catalog_num", Sql::Text(last.text("catalog_num"))),
        ("comment", Sql::Text(agreed(songs, "comment"))),
        ("mbz_album_id", Sql::Text(frequent_text("mbz_album_id"))),
        ("mbz_album_artist_id", Sql::Text(last.text("mbz_album_artist_id"))),
        ("mbz_album_type", Sql::Text(last.text("mbz_album_type"))),
        ("mbz_album_comment", Sql::Text(last.text("mbz_album_comment"))),
        ("discs", Sql::Text(rows::stored_json(&Value::Object(discs_json)))),
        ("library_id", Sql::Integer(library_id)),
        ("imported_at", Sql::Text(times::stored(now, 9))),
        ("missing", Sql::Integer(songs.iter().all(|s| s.flag("missing")) as i64)),
        ("mbz_release_group_id", Sql::Text(frequent_text("mbz_release_group_id"))),
        ("tags", Sql::Text(rows::stored_json(&Value::Object(tags.clone())))),
        (
            "participants",
            Sql::Text(rows::stored_json(&Value::Object(participants.clone()))),
        ),
        ("folder_ids", Sql::Text(rows::stored_json(&json!(folders)))),
        ("explicit_status", Sql::Text(explicit.into())),
        ("search_participants", Sql::Text(names.join(" "))),
        (
            "search_normalized",
            Sql::Text(rows::search_normalized(&[&name, &album_artist])),
        ),
        ("rg_album_gain", gain("rg_album_gain")),
        ("rg_album_peak", gain("rg_album_peak")),
        ("birth_time", Sql::Text(born)),
    ];
    let mut names_list: Vec<&str> = vec!["id", "created_at"];
    names_list.extend(columns.iter().map(|(c, _)| *c));
    let updates: Vec<String> = columns.iter().map(|(c, _)| format!("{c} = excluded.{c}")).collect();
    let mut values = vec![Sql::Text(id.into()), Sql::Text(created)];
    values.extend(columns.into_iter().map(|(_, v)| v));
    t.execute(
        &format!(
            "insert into album ({}) values ({}) on conflict (id) do update set {}",
            names_list.join(", "),
            vec!["?"; names_list.len()].join(", "),
            updates.join(", ")
        ),
        rusqlite::params_from_iter(values.iter()),
    )?;
    t.execute("delete from album_artists where album_id = ?1", [id])?;
    for (role, entries) in &participants {
        for entry in entries.as_array().into_iter().flatten() {
            t.execute(
                "insert or ignore into album_artists (album_id, artist_id, role, sub_role) values (?1, ?2, ?3, ?4)",
                params![
                    id,
                    entry["id"].as_str().unwrap_or(""),
                    role,
                    entry["subRole"].as_str().unwrap_or("")
                ],
            )?;
        }
    }
    t.execute("delete from album_tags where album_id = ?1", [id])?;
    for entry in tags.get("genre").and_then(Value::as_array).into_iter().flatten() {
        t.execute(
            "insert or ignore into album_tags (album_id, tag_id) values (?1, ?2)",
            params![id, entry["id"].as_str().unwrap_or("")],
        )?;
    }
    Ok(())
}
