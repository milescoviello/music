use std::collections::HashMap;

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::catalogue::{Context, marks};
use crate::database::Record;
use crate::envelope::SubsonicError;
use crate::{artist_info, times};

pub type Answer = Result<Map<String, Value>, SubsonicError>;

pub const IGNORED_ARTICLES: &str = "The El La Los Las Le Les Os As O A";
pub const ALBUMS_BY_DATE: &str = "order by coalesce(nullif(al.original_date, ''), cast(al.max_year as text)), al.release_date, al.name collate nocase";
pub const SONGS_IN_ALBUM: &str =
    "order by mf.disc_number, mf.track_number, mf.order_artist_name, mf.title collate nocase";

pub fn lists(entries: Vec<(&str, Vec<Value>)>) -> Value {
    Value::Object(
        entries
            .into_iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(key, items)| (key.to_string(), Value::Array(items)))
            .collect(),
    )
}

pub fn one(key: &str, value: Value) -> Answer {
    let mut map = Map::new();
    map.insert(key.into(), value);
    Ok(map)
}

pub fn ping(_: &Context) -> Answer {
    Ok(Map::new())
}

pub fn license(_: &Context) -> Answer {
    one("license", json!({"valid": true}))
}

pub fn extensions(_: &Context) -> Answer {
    one(
        "openSubsonicExtensions",
        json!([
            {"name": "transcodeOffset", "versions": [1]},
            {"name": "formPost", "versions": [1]},
            {"name": "songLyrics", "versions": [1]},
        ]),
    )
}

pub fn music_folders(context: &Context) -> Answer {
    let rows = context.rows(
        "select l.id, l.name from library l join user_library u on u.library_id = l.id where u.user_id = ? order by l.id",
        &[Sql::Text(context.user_id())],
    )?;
    let folders: Vec<Value> = rows
        .iter()
        .map(|r| json!({"id": r.int("id"), "name": r.text("name")}))
        .collect();
    one("musicFolders", json!({"musicFolder": folders}))
}

pub fn index_group(sort_name: &str) -> String {
    let name = sort_name.to_lowercase();
    match name.chars().next() {
        Some('x'..='z') => "X-Z".into(),
        Some('[') => "[Unknown]".into(),
        Some(letter) if letter.is_ascii_lowercase() => letter.to_ascii_uppercase().to_string(),
        _ => "#".into(),
    }
}

fn album_artists(context: &Context) -> Result<Vec<Record>, SubsonicError> {
    context.rows(
        &format!(
            "select distinct ar.* from artist ar join library_artist la on la.artist_id = ar.id \
             where ar.missing = 0 and {} and json_extract(la.stats, '$.albumartist.m') is not null \
             order by ar.order_artist_name",
            context.in_libraries("la.library_id")
        ),
        &[],
    )
}

fn last_modified(context: &Context) -> i64 {
    context
        .rows("select value from property where id = 'LastScanStartTime'", &[])
        .ok()
        .and_then(|rows| rows.first().map(|r| r.text("value")))
        .and_then(|at| crate::times::seconds(&at.replace('T', " ")))
        .map(|seconds| (seconds * 1000.0) as i64)
        .unwrap_or(0)
}

fn grouped(rows: &[Record], shaped: Vec<Value>) -> Vec<Value> {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for (row, item) in rows.iter().zip(shaped) {
        let name = index_group(&row.text("order_artist_name"));
        match groups.iter_mut().find(|(group, _)| *group == name) {
            Some((_, items)) => items.push(item),
            None => groups.push((name, vec![item])),
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    groups
        .into_iter()
        .map(|(name, artists)| json!({"name": name, "artist": artists}))
        .collect()
}

pub fn artists(context: &Context) -> Answer {
    let rows = album_artists(context)?;
    let shaped = context.artists_counting(&rows, "albumartist", Some("albumartist"))?;
    one(
        "artists",
        json!({"index": grouped(&rows, shaped), "lastModified": last_modified(context), "ignoredArticles": IGNORED_ARTICLES}),
    )
}

pub fn indexes(context: &Context) -> Answer {
    let rows = album_artists(context)?;
    let shaped = context
        .artists_counting(&rows, "albumartist", Some("albumartist"))?
        .into_iter()
        .map(|artist| {
            let keep = [
                "id",
                "name",
                "starred",
                "userRating",
                "averageRating",
                "coverArt",
                "artistImageUrl",
            ];
            Value::Object(
                artist
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| keep.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            )
        })
        .collect();
    one(
        "indexes",
        json!({"index": grouped(&rows, shaped), "lastModified": last_modified(context), "ignoredArticles": IGNORED_ARTICLES}),
    )
}

pub fn artist_albums(context: &Context, artist_id: &str) -> Result<Vec<Record>, SubsonicError> {
    context.album_rows(
        "al.id in (select album_id from album_artists where artist_id = ? and role = 'albumartist')",
        &[Sql::Text(artist_id.into())],
        ALBUMS_BY_DATE,
        "",
    )
}

pub fn artist(context: &Context) -> Answer {
    let row = context.artist_row(&context.query.required("id")?)?;
    let albums = artist_albums(context, &row.text("id"))?;
    let mut shaped = context.artists(std::slice::from_ref(&row))?.remove(0);
    shaped["albumCount"] = json!(albums.len());
    shaped["album"] = json!(context.albums(&albums)?);
    one("artist", shaped)
}

pub fn album_songs(context: &Context, album_id: &str) -> Result<Vec<Record>, SubsonicError> {
    context.song_rows("mf.album_id = ?", &[Sql::Text(album_id.into())], SONGS_IN_ALBUM, "")
}

pub fn album(context: &Context) -> Answer {
    let row = context.album_row(&context.query.required("id")?)?;
    let mut shaped = context.albums(std::slice::from_ref(&row))?.remove(0);
    shaped["song"] = json!(context.songs(&album_songs(context, &row.text("id"))?)?);
    one("album", shaped)
}

pub fn song(context: &Context) -> Answer {
    let row = context.song_row(&context.query.required("id")?)?;
    one("song", context.songs(&[row])?.remove(0))
}

pub fn songs(context: &Context) -> Answer {
    let ids = context.query.all("id");
    if ids.is_empty() {
        return Err(SubsonicError::missing("id"));
    }
    let rows = context.song_rows_of(&ids)?;
    let shaped: HashMap<String, Value> = rows
        .iter()
        .map(|row| row.text("id"))
        .zip(context.songs(&rows)?)
        .collect();
    let found: Vec<&Value> = ids.iter().filter_map(|id| shaped.get(id)).collect();
    one("songs", json!({"song": found}))
}

pub fn genres(context: &Context) -> Answer {
    let rows = context.rows(
        &format!(
            "select t.tag_value as value, sum(lt.media_file_count) as songs, sum(lt.album_count) as albums \
             from tag t join library_tag lt on lt.tag_id = t.id where t.tag_name = 'genre' and {} \
             group by t.tag_value having sum(lt.media_file_count) > 0 order by songs desc, albums desc, t.tag_value",
            context.in_libraries("lt.library_id")
        ),
        &[],
    )?;
    let listed: Vec<Value> = rows
        .iter()
        .map(|r| json!({"value": r.text("value"), "songCount": r.int("songs"), "albumCount": r.int("albums")}))
        .collect();
    one("genres", json!({"genre": listed}))
}

pub fn directory(context: &Context) -> Answer {
    let item = context.query.required("id")?;
    let is_artist = !context
        .rows("select 1 from artist where id = ?", &[Sql::Text(item.clone())])?
        .is_empty();
    if is_artist {
        let row = context.artist_row(&item)?;
        let children: Vec<Value> = context
            .albums(&artist_albums(context, &item)?)?
            .into_iter()
            .map(|album| album_as_child(album, &item))
            .collect();
        return one(
            "directory",
            json!({"id": row.text("id"), "name": row.text("name"), "child": children}),
        );
    }
    let row = context
        .album_row(&item)
        .map_err(|_| SubsonicError::not_found("Directory"))?;
    one(
        "directory",
        json!({"id": row.text("id"), "name": row.text("name"), "parent": row.text("album_artist_id"),
               "child": context.songs(&album_songs(context, &item)?)?}),
    )
}

fn album_as_child(album: Value, parent: &str) -> Value {
    let mut child = json!({"id": album["id"], "parent": parent, "isDir": true, "title": album["name"],
                           "name": album["name"], "album": album["name"], "artist": album["artist"],
                           "mediaType": "album"});
    for key in [
        "year",
        "genre",
        "coverArt",
        "duration",
        "playCount",
        "created",
        "starred",
        "artistId",
        "userRating",
        "averageRating",
        "songCount",
        "played",
    ] {
        if let Some(value) = album.get(key) {
            child[key] = value.clone();
        }
    }
    child
}

fn images(context: &Context, shape: &mut Map<String, Value>, kind: &str, id: &str) {
    let hash = context.artwork_hash(kind, id);
    if hash.is_empty() {
        return;
    }
    let cover = format!("{kind}-{id}_{hash}");
    for (key, size) in [("smallImageUrl", 300), ("mediumImageUrl", 600), ("largeImageUrl", 1200)] {
        shape.insert(key.into(), json!(context.image_url(&cover, size)));
    }
}

pub fn artist_info(context: &Context) -> Answer {
    let mut row = context.artist_row(&context.query.required("id")?)?;
    let artist = row.text("id");
    match row
        .opt_text("external_info_updated_at")
        .and_then(|t| times::nanoseconds(&t))
    {
        None => {
            let info = &context.state.info;
            if let Err(why) =
                artist_info::refresh(context.library, info, &artist, &context.state.config.deezer_language)
            {
                eprintln!("music-library: artist info for {artist}: {why}");
            }
            row = context.artist_row(&artist)?;
        }
        Some(at) if context.now - at as f64 / 1e9 > artist_info::KEPT => context.state.info.ask(&artist),
        Some(_) => {}
    }
    let count = context.query.number("count", 20, 0, 100)? as usize;
    let similar_ids: Vec<String> = serde_json::from_str::<Vec<Value>>(&row.text("similar_artists"))
        .unwrap_or_default()
        .iter()
        .filter_map(|e| e["id"].as_str().filter(|id| !id.is_empty()).map(String::from))
        .collect();
    let mut similar = Vec::new();
    if !similar_ids.is_empty() {
        let stats = context.artist_stats(&similar_ids)?;
        let rows = context.rows(
            &format!(
                "select * from artist where missing = 0 and id in ({})",
                marks(similar_ids.len())
            ),
            &similar_ids.iter().map(|id| Sql::Text(id.clone())).collect::<Vec<_>>(),
        )?;
        let listed: Vec<Record> = similar_ids
            .iter()
            .filter_map(|id| {
                rows.iter()
                    .find(|r| r.text("id") == *id && stats.contains_key(id))
                    .cloned()
            })
            .take(count)
            .collect();
        similar = context.artists(&listed)?;
    }
    let mut shape = Map::new();
    for (key, column) in [
        ("biography", "biography"),
        ("musicBrainzId", "mbz_artist_id"),
        ("lastFmUrl", "external_url"),
    ] {
        if let Some(value) = row.opt_text(column) {
            shape.insert(key.into(), json!(value));
        }
    }
    images(context, &mut shape, "ar", &row.text("id"));
    if !similar.is_empty() {
        shape.insert("similarArtist".into(), json!(similar));
    }
    one("artistInfo2", Value::Object(shape))
}

pub fn album_info(context: &Context) -> Answer {
    let row = context.album_row(&context.query.required("id")?)?;
    let mut shape = Map::new();
    if let Some(id) = row.opt_text("mbz_album_id") {
        shape.insert("musicBrainzId".into(), json!(id));
    }
    if let Some(notes) = row.opt_text("description") {
        shape.insert("notes".into(), json!(notes));
    }
    if let Some(url) = row.opt_text("external_url") {
        shape.insert("lastFmUrl".into(), json!(url));
    }
    images(context, &mut shape, "al", &row.text("id"));
    one("albumInfo", Value::Object(shape))
}

pub fn user(context: &Context) -> Answer {
    let asked = context
        .query
        .get("username")
        .map(String::from)
        .unwrap_or_else(|| context.user.text("user_name"));
    if !asked.eq_ignore_ascii_case(&context.user.text("user_name")) && !context.is_admin() {
        return Err(SubsonicError::new(50, "Not authorized"));
    }
    let row = context
        .rows(
            "select * from user where user_name = ? collate nocase",
            &[Sql::Text(asked)],
        )?
        .into_iter()
        .next()
        .ok_or_else(|| SubsonicError::not_found("User"))?;
    let folders: Vec<i64> = context
        .rows(
            "select library_id from user_library where user_id = ? order by library_id",
            &[Sql::Text(row.text("id"))],
        )?
        .iter()
        .map(|r| r.int("library_id"))
        .collect();
    let admin = row.flag("is_admin");
    one(
        "user",
        json!({"username": row.text("user_name"), "scrobblingEnabled": true, "adminRole": admin,
               "settingsRole": false, "downloadRole": true, "uploadRole": false, "playlistRole": false,
               "coverArtRole": true, "commentRole": false, "podcastRole": false, "streamRole": true,
               "jukeboxRole": false, "shareRole": true, "videoConversionRole": false, "folder": folders}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::Query;
    use crate::database::{Library, records};
    use crate::state::{Config, State};

    #[test]
    fn artists_are_grouped_as_the_index_lists_them() {
        assert_eq!(index_group("abba"), "A");
        assert_eq!(index_group("Zebra"), "X-Z");
        assert_eq!(index_group("[unknown artist]"), "[Unknown]");
        assert_eq!(index_group("(g)i-dle"), "#");
        assert_eq!(index_group("кино"), "#");
    }

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("library.db")).unwrap();
        library
            .write(|t| {
                t.execute_batch(
                    "create table user_library (user_id text, library_id integer);
                     create table media_file (id text, title text, suffix text, library_id integer, missing integer);
                     create table annotation (user_id text, item_id text, item_type text, play_count integer,
                                              play_date text, rating integer, starred integer, starred_at text);
                     insert into user_library values ('u1', 1);
                     insert into media_file values ('song-a', 'Song A', 'flac', 1, 0), ('song-b', 'Song B', 'flac', 1, 0),
                         ('song-gone', 'Gone', 'flac', 1, 1), ('song-hidden', 'Hidden', 'flac', 2, 0);
                     insert into annotation values ('u1', 'song-a', 'media_file', 3, null, 4, 0, null);",
                )
            })
            .unwrap();
        (dir, library)
    }

    fn ask(library: &Library, ids: &[&str]) -> Answer {
        let state = State::new(Config::from_env());
        let user = records(&library.read().unwrap(), "select 'u1' as id", [])
            .unwrap()
            .remove(0);
        let query = Query::new(ids.iter().map(|id| ("id".to_string(), id.to_string())).collect());
        songs(&Context::new(library, &state, user, query, String::new(), 0.0)?)
    }

    #[test]
    fn many_songs_come_in_the_order_asked_without_the_ones_that_are_gone() {
        let (_dir, library) = library();
        let answer = ask(
            &library,
            &["song-b", "song-gone", "song-hidden", "song-a", "song-unknown"],
        )
        .unwrap();
        let found = answer["songs"]["song"].as_array().unwrap();
        let titles: Vec<_> = found.iter().map(|song| song["title"].as_str().unwrap()).collect();
        assert_eq!(titles, ["Song B", "Song A"]);
        assert_eq!(found[1]["userRating"], 4);
        assert_eq!(found[1]["suffix"], "flac");
    }

    #[test]
    fn many_songs_without_an_id_are_refused() {
        let (_dir, library) = library();
        assert_eq!(ask(&library, &[]).unwrap_err().code, 10);
    }
}
