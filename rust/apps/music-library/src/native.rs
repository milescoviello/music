//! The web API the apps use beside Subsonic: songs and albums filtered and sorted, a page at a
//! time with the total in `X-Total-Count`. Signed in with `/auth/login`'s JWT.

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::catalogue::{Context, marks};
use crate::database::Record;
use crate::envelope::SubsonicError;
use crate::times;

const PAGING: &[&str] = &["_start", "_end", "_sort", "_order"];

/// A web API failure: an HTTP status and a message.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeError {
    pub status: u16,
    pub message: String,
}

impl NativeError {
    fn bad(message: impl Into<String>) -> NativeError {
        NativeError {
            status: 400,
            message: message.into(),
        }
    }
}

impl From<SubsonicError> for NativeError {
    fn from(error: SubsonicError) -> NativeError {
        let status = match error.code {
            70 => 404,
            50 => 403,
            10 => 400,
            _ => 500,
        };
        NativeError {
            status,
            message: error.message,
        }
    }
}

impl From<rusqlite::Error> for NativeError {
    fn from(error: rusqlite::Error) -> NativeError {
        SubsonicError::from(error).into()
    }
}

fn paging(context: &Context) -> (i64, i64) {
    let start = context
        .query
        .get("_start")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0i64)
        .max(0);
    let end = context
        .query
        .get("_end")
        .and_then(|v| v.parse().ok())
        .unwrap_or(start + 100);
    (start, (end - start).max(0))
}

fn order(context: &Context, sorts: &[(&str, &str)]) -> Result<String, NativeError> {
    let field = context.query.get("_sort").unwrap_or(sorts[0].0);
    let column = sorts
        .iter()
        .find(|(name, _)| *name == field)
        .map(|(_, column)| *column)
        .ok_or_else(|| NativeError::bad(format!("Cannot sort by {field}")))?;
    let direction = if context
        .query
        .get("_order")
        .is_some_and(|o| o.eq_ignore_ascii_case("DESC"))
    {
        "desc"
    } else {
        "asc"
    };
    Ok(format!("order by {column} {direction}"))
}

const SONG_SORTS: &[(&str, &str)] = &[
    ("title", "mf.order_title"),
    ("artist", "mf.order_artist_name"),
    ("album", "mf.order_album_name"),
    ("year", "mf.year"),
    ("duration", "mf.duration"),
    ("createdAt", "mf.created_at"),
    ("updatedAt", "mf.updated_at"),
    ("playDate", "an.play_date"),
    ("playCount", "coalesce(an.play_count, 0)"),
    ("rating", "coalesce(an.rating, 0)"),
    ("starredAt", "an.starred_at"),
    ("random", "random()"),
];
const SONG_FILTERS: &[(&str, &str)] = &[
    ("album_id", "mf.album_id"),
    ("artist_id", "mf.artist_id"),
    ("library_id", "mf.library_id"),
];

pub fn songs(context: &Context) -> Result<(Value, i64), NativeError> {
    let mut filters = vec![context.in_libraries("mf.library_id")];
    let mut parameters: Vec<Sql> = vec![Sql::Text(context.user_id())];
    let ids = context.query.all("id");
    if !ids.is_empty() {
        filters.push(format!("mf.id in ({})", marks(ids.len())));
        parameters.extend(ids.iter().map(|id| Sql::Text(id.clone())));
    }
    for (key, value) in context.query.pairs() {
        if PAGING.contains(&key.as_str()) || key == "id" {
            continue;
        }
        if key == "starred" {
            filters.push("coalesce(an.starred, 0) = ?".into());
            parameters.push(Sql::Integer(value.eq_ignore_ascii_case("true") as i64));
        } else if key == "title" {
            filters.push("mf.title like ?".into());
            parameters.push(Sql::Text(format!("%{value}%")));
        } else if let Some((_, column)) = SONG_FILTERS.iter().find(|(name, _)| name == key) {
            filters.push(format!("{column} = ?"));
            parameters.push(Sql::Text(value.clone()));
        } else {
            return Err(NativeError::bad(format!("Cannot filter by {key}")));
        }
    }
    let joined = format!(
        "from media_file mf left join annotation an on an.item_id = mf.id and an.item_type = 'media_file' \
         and an.user_id = ? where mf.missing = 0 and {}",
        filters.join(" and ")
    );
    let total = context
        .rows(&format!("select count(*) as n {joined}"), &parameters)?
        .first()
        .map(|r| r.int("n"))
        .unwrap_or(0);
    let (start, count) = paging(context);
    let rows = context.rows(
        &format!(
            "select mf.*, an.play_count as an_play_count, an.play_date as an_play_date, an.starred as an_starred, \
             an.starred_at as an_starred_at, an.rating as an_rating {joined} {}, mf.id limit {count} offset {start}",
            order(context, SONG_SORTS)?
        ),
        &parameters,
    )?;
    let libraries = context.rows("select id, name, path from library", &[])?;
    Ok((
        json!(rows.iter().map(|row| song(row, &libraries)).collect::<Vec<_>>()),
        total,
    ))
}

fn song(row: &Record, libraries: &[Record]) -> Value {
    let library = libraries.iter().find(|l| l.int("id") == row.int("library_id"));
    let tags: Map<String, Value> = serde_json::from_str(&row.text("tags")).unwrap_or_default();
    let flat_tags: Map<String, Value> = tags
        .iter()
        .map(|(key, entries)| {
            let values: Vec<Value> = entries
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| e["value"].clone())
                .collect();
            (key.clone(), json!(values))
        })
        .collect();
    let genres: Vec<Value> = tags
        .get("genre")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|e| json!({"id": e["id"], "name": e["value"]}))
        .collect();
    let mut body = json!({
        "id": row.text("id"), "title": row.text("title"), "album": row.text("album"), "albumId": row.text("album_id"),
        "artist": row.text("artist"), "artistId": row.text("artist_id"), "albumArtist": row.text("album_artist"),
        "albumArtistId": row.text("album_artist_id"), "hasCoverArt": row.flag("has_cover_art"),
        "trackNumber": row.int("track_number"), "discNumber": row.int("disc_number"), "year": row.int("year"),
        "date": row.text("date"), "originalYear": row.int("original_year"), "originalDate": row.text("original_date"),
        "releaseYear": row.int("release_year"), "size": row.int("size"), "suffix": row.text("suffix"),
        "duration": row.real("duration").unwrap_or(0.0), "bitRate": row.int("bit_rate"),
        "sampleRate": row.int("sample_rate"), "bitDepth": row.int("bit_depth"), "channels": row.int("channels"),
        "genre": row.text("genre"), "genres": genres, "compilation": row.flag("compilation"),
        "createdAt": times::api(&row.text("created_at")), "updatedAt": times::api(&row.text("updated_at")),
        "birthTime": times::api(&row.text("birth_time")), "path": row.text("path"),
        "libraryId": row.int("library_id"), "libraryName": library.map(|l| l.text("name")).unwrap_or_default(),
        "libraryPath": library.map(|l| l.text("path")).unwrap_or_default(), "folderId": row.text("folder_id"),
        "orderTitle": row.text("order_title"), "orderAlbumName": row.text("order_album_name"),
        "orderArtistName": row.text("order_artist_name"), "orderAlbumArtistName": row.text("order_album_artist_name"),
        "catalogNum": row.text("catalog_num"), "mbzRecordingID": row.text("mbz_recording_id"),
        "mbzReleaseTrackId": row.text("mbz_release_track_id"), "mbzAlbumId": row.text("mbz_album_id"),
        "mbzAlbumType": row.text("mbz_album_type"), "mbzReleaseGroupId": row.text("mbz_release_group_id"),
        "explicitStatus": row.text("explicit_status"), "codec": row.text("codec"), "lyrics": row.text("lyrics"),
        "missing": row.flag("missing"), "tags": flat_tags,
        "participants": serde_json::from_str::<Value>(&row.text("participants")).unwrap_or(json!({})),
        "bookmarkPosition": 0,
    });
    for (key, column) in [
        ("rgAlbumGain", "rg_album_gain"),
        ("rgAlbumPeak", "rg_album_peak"),
        ("rgTrackGain", "rg_track_gain"),
        ("rgTrackPeak", "rg_track_peak"),
    ] {
        if let Some(value) = row.real(column) {
            body[key] = json!(value);
        }
    }
    if row.int("an_play_count") > 0 {
        body["playCount"] = json!(row.int("an_play_count"));
    }
    if let Some(date) = row.opt_text("an_play_date") {
        body["playDate"] = json!(times::api(&date));
    }
    if row.flag("an_starred") {
        body["starred"] = json!(true);
        body["starredAt"] = json!(times::api(&row.text("an_starred_at")));
    }
    if row.int("an_rating") > 0 {
        body["rating"] = json!(row.int("an_rating"));
    }
    body
}

const ALBUM_SORTS: &[(&str, &str)] = &[
    ("name", "al.order_album_name"),
    ("artist", "al.order_album_artist_name"),
    ("year", "al.max_year"),
    ("createdAt", "al.created_at"),
    ("random", "random()"),
];
const ALBUM_FILTERS: &[(&str, &str)] = &[("artist_id", "al.album_artist_id"), ("library_id", "al.library_id")];

pub fn albums(context: &Context) -> Result<(Value, i64), NativeError> {
    let mut filters = vec![context.in_libraries("al.library_id")];
    let mut parameters: Vec<Sql> = Vec::new();
    let ids = context.query.all("id");
    if !ids.is_empty() {
        filters.push(format!("al.id in ({})", marks(ids.len())));
        parameters.extend(ids.iter().map(|id| Sql::Text(id.clone())));
    }
    for (key, value) in context.query.pairs() {
        if PAGING.contains(&key.as_str()) || key == "id" {
            continue;
        }
        let (_, column) = ALBUM_FILTERS
            .iter()
            .find(|(name, _)| name == key)
            .ok_or_else(|| NativeError::bad(format!("Cannot filter by {key}")))?;
        filters.push(format!("{column} = ?"));
        parameters.push(Sql::Text(value.clone()));
    }
    let joined = format!("from album al where al.missing = 0 and {}", filters.join(" and "));
    let total = context
        .rows(&format!("select count(*) as n {joined}"), &parameters)?
        .first()
        .map(|r| r.int("n"))
        .unwrap_or(0);
    let (start, count) = paging(context);
    let rows = context.rows(
        &format!(
            "select al.* {joined} {}, al.id limit {count} offset {start}",
            order(context, ALBUM_SORTS)?
        ),
        &parameters,
    )?;
    let shaped: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({"id": row.text("id"), "name": row.text("name"), "albumArtist": row.text("album_artist"),
                   "albumArtistId": row.text("album_artist_id"), "songCount": row.int("song_count"),
                   "duration": row.real("duration").unwrap_or(0.0), "minYear": row.int("min_year"),
                   "maxYear": row.int("max_year"), "genre": row.text("genre"), "compilation": row.flag("compilation"),
                   "libraryId": row.int("library_id"), "createdAt": times::api(&row.text("created_at")),
                   "updatedAt": times::api(&row.text("updated_at")), "missing": row.flag("missing")})
        })
        .collect();
    Ok((json!(shaped), total))
}
