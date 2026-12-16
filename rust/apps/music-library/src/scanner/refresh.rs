//! What a scan's changes touch, counted again: a song's artist and tag links and its picture,
//! the folders, the albums (their rows built from their songs, their artists, tags and
//! picture), the artists and their counts per library, and the library's tag counts and
//! totals.

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::album;
use super::people::Person;
use super::rows::{self, Song};
use super::{FolderSeen, ids, parent};
use crate::database::{Library, Record, records};
use crate::state::State;
use crate::times;

pub const COVER_NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart"];

fn picture_hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))[..16].to_string()
}

/// The artist's row as the song names it, created when new: links to an artist need its row
/// first. Its name follows the song read last; a sort name or MusicBrainz id the song lacks is not
/// taken from the row.
fn put_artist(t: &Transaction, artist: &Person, stamp: &str) -> rusqlite::Result<()> {
    let kept: Option<String> = t
        .query_row(
            "select sort_artist_name from artist where id = ?1",
            [&artist.id],
            |row| row.get(0),
        )
        .optional()?;
    let sort = if artist.sort.is_empty() {
        kept.unwrap_or_default()
    } else {
        artist.sort.clone()
    };
    t.execute(
        "insert into artist (id, name, full_text, order_artist_name, sort_artist_name, mbz_artist_id, missing, \
         updated_at, created_at, search_normalized, similar_artists, biography, small_image_url, \
         medium_image_url, large_image_url, external_url) values (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?7, ?8, '[]', \
         '', '', '', '', '') on conflict (id) do update set name = ?2, full_text = ?3, order_artist_name = ?4, \
         sort_artist_name = ?5, mbz_artist_id = case when ?6 = '' then mbz_artist_id else ?6 end, \
         updated_at = ?7, search_normalized = ?8, missing = 0",
        params![
            artist.id,
            artist.name,
            rows::full_text(&[&artist.name, &sort]),
            rows::order_without_article(&artist.name),
            sort,
            artist.mbid,
            stamp,
            rows::search_normalized(&[&artist.name])
        ],
    )?;
    Ok(())
}

pub fn song_links(t: &Transaction, library_id: i64, id: &str, song: &Song, now: f64) -> rusqlite::Result<()> {
    let stamp = times::stored(now, 9);
    for artist in &song.artists {
        put_artist(t, artist, &stamp)?;
    }
    t.execute("delete from media_file_artists where media_file_id = ?1", [id])?;
    for (role, entries) in &song.participants {
        for entry in entries.as_array().into_iter().flatten() {
            let artist = entry["id"].as_str().unwrap_or("");
            t.execute(
                "insert or ignore into media_file_artists (media_file_id, artist_id, role, sub_role) values (?1, ?2, ?3, ?4)",
                params![id, artist, role, entry["subRole"].as_str().unwrap_or("")],
            )?;
        }
    }
    // Every kept tag has its row; songs and albums are linked to their genres only.
    t.execute("delete from media_file_tags where media_file_id = ?1", [id])?;
    for (name, values) in &song.tags {
        for (tag_id, value) in values {
            t.execute(
                "insert or ignore into tag (id, tag_name, tag_value) values (?1, ?2, ?3)",
                params![tag_id, name, value],
            )?;
            t.execute(
                "insert or ignore into library_tag (tag_id, library_id) values (?1, ?2)",
                params![tag_id, library_id],
            )?;
            if name == "genre" {
                t.execute(
                    "insert or ignore into media_file_tags (media_file_id, tag_id) values (?1, ?2)",
                    params![id, tag_id],
                )?;
            }
        }
    }
    Ok(())
}

fn put_artwork(
    t: &Transaction,
    kind: &str,
    id: &str,
    hash: &str,
    source: &str,
    path: &str,
    modified: f64,
    now: f64,
) -> rusqlite::Result<()> {
    t.execute(
        "insert into item_artwork (item_kind, item_id, image_type, hash, source, source_path, ref_mtime, attempted_at, \
         updated_at, trace, last_failure) values (?1, ?2, 'primary', ?3, ?4, ?5, ?6, ?7, ?7, '', '') \
         on conflict (item_kind, item_id, image_type) do update set hash = ?3, source = ?4, source_path = ?5, \
         ref_mtime = ?6, attempted_at = ?7, updated_at = ?7",
        params![
            kind,
            id,
            hash,
            source,
            path,
            times::stored(modified, 9),
            times::stored(now, 9)
        ],
    )?;
    Ok(())
}

fn folder_id(library_id: i64, relative: &str) -> String {
    ids::hash(&[&format!(
        "{library_id}:{}",
        if relative.is_empty() { "." } else { relative }
    )])
}

/// The folders seen, written; those no longer there marked missing.
pub fn folders(library: &Library, library_id: i64, seen: &[FolderSeen], now: f64) -> rusqlite::Result<()> {
    let stamp = times::stored(now, 9);
    library.write(|t| {
        let present: HashSet<String> = seen.iter().map(|f| folder_id(library_id, &f.relative)).collect();
        for folder in seen {
            let (path, name) = if folder.relative.is_empty() {
                (String::new(), ".".to_string())
            } else {
                let up = parent(&folder.relative);
                (if up.is_empty() { ".".into() } else { up.to_string() }, folder.relative.rsplit('/').next().unwrap_or("").into())
            };
            let parent_id = if folder.relative.is_empty() { String::new() } else { folder_id(library_id, parent(&folder.relative)) };
            let mut images = folder.images.clone();
            images.sort();
            let mut lyrics = folder.lyrics.clone();
            lyrics.sort();
            t.execute(
                "insert into folder (id, library_id, path, name, missing, parent_id, num_audio_files, num_playlists, \
                 image_files, images_updated_at, updated_at, created_at, hash, lyrics_files) \
                 values (?1, ?2, ?3, ?4, 0, ?5, ?6, 0, ?7, '0001-01-01 00:00:00+00:00', ?8, ?8, '', ?9) \
                 on conflict (id) do update set missing = 0, num_audio_files = ?6, image_files = ?7, lyrics_files = ?9, \
                 updated_at = case when num_audio_files != ?6 or image_files != ?7 or lyrics_files != ?9 or missing \
                 then ?8 else updated_at end",
                params![
                    folder_id(library_id, &folder.relative),
                    library_id,
                    path,
                    name,
                    parent_id,
                    folder.audio,
                    rows::stored_json(&json!(images)),
                    stamp,
                    rows::stored_json(&json!(lyrics))
                ],
            )?;
        }
        let known: Vec<String> = {
            let mut statement = t.prepare("select id from folder where library_id = ?1 and missing = 0")?;
            let ids = statement.query_map([library_id], |row| row.get(0))?;
            ids.collect::<rusqlite::Result<_>>()?
        };
        for id in known.iter().filter(|id| !present.contains(*id)) {
            t.execute("update folder set missing = 1, updated_at = ?1 where id = ?2", params![stamp, id])?;
        }
        Ok(())
    })
}

fn album_cover(state: &State, root: &str, folder: &str, embedded: Option<&Record>) -> Option<(String, String, String)> {
    let local_folder = state.config.local_path(&format!("{root}/{folder}"))?;
    let mut names: Vec<String> = std::fs::read_dir(&local_folder)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    for wanted in COVER_NAMES {
        if let Some(name) = names.iter().find(|n| {
            let lower = n.to_lowercase();
            let (stem, extension) = lower.rsplit_once('.').unwrap_or((&lower, ""));
            stem == *wanted && ["jpg", "jpeg", "png", "webp"].contains(&extension)
        }) && let Ok(bytes) = std::fs::read(local_folder.join(name))
        {
            return Some((picture_hash(&bytes), "folder".into(), format!("{root}/{folder}/{name}")));
        }
    }
    let song = embedded?;
    let path = format!("{root}/{}", song.text("path"));
    let local = state.config.local_path(&path)?;
    let picture = super::tags::read(&local).ok()?.picture?;
    Some((picture_hash(&picture), "embedded".into(), path))
}

/// Each album rebuilt from its songs, or marked missing when it has none.
pub fn albums(
    library: &Library,
    state: &State,
    library_id: i64,
    root: &str,
    ids: &[String],
    read_names: &HashMap<String, Vec<String>>,
    now: f64,
) -> rusqlite::Result<()> {
    let connection = library.read()?;
    for chunk in ids.chunks(super::BATCH) {
        let mut built = Vec::new();
        for album_id in chunk {
            // Every song of the album counts, missing ones too.
            let songs = records(
                &connection,
                "select * from media_file where album_id = ?1 order by path",
                [album_id],
            )?;
            let present: Vec<&Record> = songs.iter().filter(|s| !s.flag("missing")).collect();
            let cover = present.first().and_then(|first| {
                album_cover(
                    state,
                    root,
                    parent(&first.text("path")),
                    present.iter().copied().find(|s| s.flag("has_cover_art")),
                )
            });
            built.push((album_id.clone(), songs, cover));
        }
        library.write(|t| -> rusqlite::Result<()> {
            for (album_id, songs, cover) in &built {
                album::write(t, library_id, album_id, songs, read_names, now)?;
                if let Some((hash, source, path)) = cover {
                    put_artwork(t, "al", album_id, hash, source, path, now, now)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// The artists of the songs and albums touched: their rows, and their counts in this library.
pub fn artists(library: &Library, library_id: i64, songs: &[String], albums: &[String]) -> rusqlite::Result<()> {
    let connection = library.read()?;
    let mut touched: BTreeSet<String> = BTreeSet::new();
    for chunk in songs.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        for row in records(
            &connection,
            &format!("select participants from media_file where id in ({marks})"),
            rusqlite::params_from_iter(chunk.iter()),
        )? {
            let participants: Map<String, Value> = serde_json::from_str(&row.text("participants")).unwrap_or_default();
            for entry in participants
                .values()
                .flat_map(|e| e.as_array().cloned().unwrap_or_default())
            {
                if let Some(id) = entry["id"].as_str() {
                    touched.insert(id.into());
                }
            }
        }
    }
    for chunk in albums.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        for row in records(
            &connection,
            &format!("select distinct artist_id from album_artists where album_id in ({marks})"),
            rusqlite::params_from_iter(chunk.iter()),
        )? {
            touched.insert(row.text("artist_id"));
        }
    }
    let entries: Vec<String> = touched.into_iter().collect();
    for chunk in entries.chunks(super::BATCH) {
        library.write(|t| -> rusqlite::Result<()> {
            for id in chunk {
                t.execute("update artist set missing = 0 where id = ?1", [id])?;
                write_artist_stats(t, library_id, id)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// The artist's counts in the library by role: missing files count too, and a file's size once per role.
fn write_artist_stats(t: &Transaction, library_id: i64, artist: &str) -> rusqlite::Result<()> {
    let counts = |roles: &str| -> rusqlite::Result<(i64, i64, i64)> {
        t.query_row(
            &format!(
                "select count(distinct mf.album_id), count(distinct mf.id), coalesce(sum(mf.size), 0) from media_file_artists mfa \
                 join media_file mf on mf.id = mfa.media_file_id where mf.library_id = ?1 and mfa.artist_id = ?2 {roles}"
            ),
            params![library_id, artist],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
    };
    let roles: Vec<String> = {
        let mut statement = t.prepare(
            "select distinct mfa.role from media_file_artists mfa join media_file mf on mf.id = mfa.media_file_id \
             where mfa.artist_id = ?1 and mf.library_id = ?2",
        )?;
        let found = statement.query_map(params![artist, library_id], |row| row.get(0))?;
        found.collect::<rusqlite::Result<_>>()?
    };
    if roles.is_empty() {
        t.execute(
            "delete from library_artist where library_id = ?1 and artist_id = ?2",
            params![library_id, artist],
        )?;
        return Ok(());
    }
    let mut stats = Map::new();
    for role in &roles {
        let (a, m, s) = counts(&format!("and mfa.role = '{}'", role.replace('\'', "")))?;
        stats.insert(role.clone(), json!({"a": a, "m": m, "s": s}));
    }
    let (a, m, s) = counts("")?;
    stats.insert("total".into(), json!({"a": a, "m": m, "s": s}));
    if roles.iter().any(|r| r == "albumartist" || r == "artist") {
        let (a, m, s) = counts("and mfa.role in ('albumartist', 'artist')")?;
        stats.insert("maincredit".into(), json!({"a": a, "m": m, "s": s}));
    }
    t.execute(
        "insert into library_artist (library_id, artist_id, stats) values (?1, ?2, ?3) \
         on conflict (library_id, artist_id) do update set stats = ?3",
        params![library_id, artist, Value::Object(stats).to_string()],
    )?;
    Ok(())
}

/// The library's tag counts and totals, counted again.
pub fn library_counts(library: &Library, library_id: i64) -> rusqlite::Result<()> {
    library.write(|t| {
        // A tag's row stays when its songs go; only genres are counted.
        t.execute(
            "update library_tag set album_count = 0, media_file_count = 0 where library_id = ?1",
            [library_id],
        )?;
        t.execute(
            "insert into library_tag (tag_id, library_id, album_count, media_file_count) \
             select mft.tag_id, ?1, count(distinct mf.album_id), count(distinct mf.id) from media_file_tags mft \
             join media_file mf on mf.id = mft.media_file_id where mf.library_id = ?1 and mf.missing = 0 group by mft.tag_id \
             on conflict (tag_id, library_id) do update set album_count = excluded.album_count, \
             media_file_count = excluded.media_file_count",
            [library_id],
        )?;
        t.execute(
            "update library set \
             total_songs = (select count(*) from media_file where library_id = ?1 and missing = 0), \
             total_albums = (select count(*) from album where library_id = ?1 and missing = 0), \
             total_artists = (select count(*) from library_artist where library_id = ?1), \
             total_folders = (select count(*) from folder where library_id = ?1 and missing = 0 and num_audio_files > 0), \
             total_files = (select count(*) from media_file where library_id = ?1), \
             total_missing_files = (select count(*) from media_file where library_id = ?1 and missing = 1), \
             total_size = (select coalesce(sum(size), 0) from media_file where library_id = ?1 and missing = 0), \
             total_duration = (select coalesce(sum(duration), 0) from media_file where library_id = ?1 and missing = 0) \
             where id = ?1",
            [library_id],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::tags::FileTags;

    #[test]
    fn a_new_songs_artists_and_tags_get_their_rows_before_the_song_is_linked_to_them() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "pragma foreign_keys = on;
                 create table artist (id text primary key, name text, full_text text, order_artist_name text,
                   sort_artist_name text, mbz_artist_id text, missing integer, updated_at text, created_at text,
                   search_normalized text, similar_artists text, biography text, small_image_url text,
                   medium_image_url text, large_image_url text, external_url text);
                 create table media_file (id text primary key);
                 create table tag (id text primary key, tag_name text, tag_value text);
                 create table media_file_artists (media_file_id text references media_file(id),
                   artist_id text references artist(id), role text, sub_role text,
                   unique (media_file_id, artist_id, role, sub_role));
                 create table media_file_tags (media_file_id text references media_file(id),
                   tag_id text references tag(id), unique (media_file_id, tag_id));
                 create table library_tag (tag_id text references tag(id), library_id integer,
                   album_count integer default 0, media_file_count integer default 0, primary key (tag_id, library_id));
                 insert into media_file values ('song-a');",
            )
            .unwrap();
        let file = FileTags {
            tags: [
                ("title", "Song A"),
                ("artist", "New Artist"),
                ("composer", "Test Composer"),
                ("genre", "Test Genre"),
                ("isrc", "TEST00000001"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), vec![v.to_string()]))
            .collect(),
            ..Default::default()
        };
        let song = rows::song(&file, 1, "song-a");
        let t = connection.transaction().unwrap();
        song_links(&t, 1, "song-a", &song, 1_797_292_800.0).unwrap();
        t.commit().unwrap();
        let names: Vec<String> = connection
            .prepare("select a.name from media_file_artists l join artist a on a.id = l.artist_id order by a.name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(names, ["New Artist", "New Artist", "Test Composer"]);
        let count = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(count("select count(*) from tag"), 2);
        assert_eq!(count("select count(*) from library_tag where library_id = 1"), 2);
        // Only genres are linked to songs.
        assert_eq!(count("select count(*) from media_file_tags"), 1);
    }
}
