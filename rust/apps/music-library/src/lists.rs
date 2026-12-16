//! Lists: albums by kind, random songs, songs of a genre, what is starred, search, an artist's
//! top and similar songs, and lyrics.

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::artist_info;
use crate::browse::{Answer, lists, one};
use crate::catalogue::{Context, marks, page};
use crate::database::Record;
use crate::envelope::SubsonicError;
use crate::lyrics;

const GENRE_SONGS: &str = "select mft.media_file_id from media_file_tags mft join tag t on t.id = mft.tag_id \
                           where t.tag_name = 'genre' and t.tag_value = ?";
const BY_NAME: &str = "order by al.order_album_name, al.order_album_artist_name";
fn album_list_rows(
    context: &Context,
    filter: &str,
    parameters: Vec<Sql>,
    order: &str,
    limit: &str,
) -> Result<Vec<Record>, SubsonicError> {
    let mut all = vec![Sql::Text(context.user_id())];
    all.extend(parameters);
    context.rows(
        &format!(
            "select al.* from album al left join annotation an on an.item_id = al.id and an.item_type = 'album' \
             and an.user_id = ? where al.missing = 0 and {} and ({filter}) {order} {limit}",
            context.in_libraries("al.library_id")
        ),
        &all,
    )
}

pub fn album_list(context: &Context) -> Answer {
    let query = &context.query;
    let kind = query.required("type")?;
    let limit = page(query, "size", "offset", 10, 500)?;
    let (filter, parameters, order): (&str, Vec<Sql>, String) = match kind.as_str() {
        "newest" => ("1 = 1", vec![], "order by al.created_at desc, al.id desc".into()),
        "random" => ("1 = 1", vec![], "order by random()".into()),
        "alphabeticalByName" => ("1 = 1", vec![], BY_NAME.into()),
        "alphabeticalByArtist" => (
            "1 = 1",
            vec![],
            "order by al.compilation, al.order_album_artist_name, al.order_album_name".into(),
        ),
        "recent" => (
            "an.play_date is not null and an.play_date != ''",
            vec![],
            "order by an.play_date desc".into(),
        ),
        "frequent" => ("an.play_count > 0", vec![], "order by an.play_count desc".into()),
        "starred" => (
            "an.starred",
            vec![],
            "order by an.starred desc, an.starred_at desc".into(),
        ),
        "highest" => ("an.rating > 0", vec![], "order by an.rating desc".into()),
        "byGenre" => (
            "al.id in (select album_id from media_file where id in (select mft.media_file_id from media_file_tags mft \
             join tag t on t.id = mft.tag_id where t.tag_name = 'genre' and t.tag_value = ?))",
            vec![Sql::Text(query.required("genre")?)],
            BY_NAME.into(),
        ),
        "byYear" => {
            let (from, to) = (
                query.number("fromYear", 0, 0, 9999)?,
                query.number("toYear", 9999, 0, 9999)?,
            );
            let direction = if from > to { "desc" } else { "asc" };
            let (low, high) = (from.min(to), from.max(to));
            (
                "(al.min_year between ? and ?) or (al.max_year between ? and ?)",
                vec![
                    Sql::Integer(low),
                    Sql::Integer(high),
                    Sql::Integer(low),
                    Sql::Integer(high),
                ],
                format!(
                    "order by coalesce(nullif(al.original_date, ''), cast(al.max_year as text)) {direction}, \
                     al.release_date {direction}, al.name collate nocase {direction}"
                ),
            )
        }
        other => return Err(SubsonicError::new(0, format!("type '{other}' not implemented"))),
    };
    let rows = album_list_rows(context, filter, parameters, &order, &limit)?;
    one("albumList2", lists(vec![("album", context.albums(&rows)?)]))
}

pub fn random_songs(context: &Context) -> Answer {
    let query = &context.query;
    let mut filters = vec!["1 = 1".to_string()];
    let mut parameters = Vec::new();
    if let Some(genre) = query.get("genre").filter(|g| !g.is_empty()) {
        filters.push(format!("mf.id in ({GENRE_SONGS})"));
        parameters.push(Sql::Text(genre.into()));
    }
    if query.get("fromYear").is_some() {
        filters.push("mf.year >= ?".into());
        parameters.push(Sql::Integer(query.number("fromYear", 0, 0, 9999)?));
    }
    if query.get("toYear").is_some() {
        filters.push("mf.year <= ?".into());
        parameters.push(Sql::Integer(query.number("toYear", 9999, 0, 9999)?));
    }
    let limit = format!("limit {}", query.number("size", 10, 0, 500)?);
    let rows = context.song_rows(&filters.join(" and "), &parameters, "order by random()", &limit)?;
    one("randomSongs", lists(vec![("song", context.songs(&rows)?)]))
}

pub fn songs_by_genre(context: &Context) -> Answer {
    let genre = context.query.required("genre")?;
    let rows = context.song_rows(
        &format!("mf.id in ({GENRE_SONGS})"),
        &[Sql::Text(genre)],
        "order by mf.title collate nocase",
        &page(&context.query, "count", "offset", 10, 500)?,
    )?;
    one("songsByGenre", lists(vec![("song", context.songs(&rows)?)]))
}

/// What the user starred of one table, latest first; ties in the table's own order.
fn starred_rows(
    context: &Context,
    table: &str,
    alias: &str,
    kind: &str,
    libraries: &str,
) -> Result<Vec<Record>, SubsonicError> {
    context.rows(
        &format!(
            "select {alias}.* from {table} {alias} join annotation an on an.item_id = {alias}.id and an.item_type = ? \
             and an.user_id = ? where {alias}.missing = 0 and an.starred and {libraries} \
             order by an.starred desc, an.starred_at desc, an.rowid"
        ),
        &[Sql::Text(kind.into()), Sql::Text(context.user_id())],
    )
}

pub fn starred(context: &Context) -> Answer {
    let artists = starred_rows(
        context,
        "artist",
        "ar",
        "artist",
        &format!(
            "ar.id in (select artist_id from library_artist where {})",
            context.in_libraries("library_id")
        ),
    )?;
    let albums = starred_rows(context, "album", "al", "album", &context.in_libraries("al.library_id"))?;
    let songs = starred_rows(
        context,
        "media_file",
        "mf",
        "media_file",
        &context.in_libraries("mf.library_id"),
    )?;
    one(
        "starred2",
        lists(vec![
            ("artist", context.artists(&artists)?),
            ("album", context.albums(&albums)?),
            ("song", context.songs(&songs)?),
        ]),
    )
}

fn text_values(ids: &[String]) -> Vec<Sql> {
    ids.iter().map(|id| Sql::Text(id.clone())).collect()
}

/// Letters and digits only, each run a word.
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn is_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF66..=0xFF9F)
    })
}

fn is_uuid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&parts)
            .all(|(n, p)| p.len() == *n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// How a search narrows one table: every word as itself or a word's start in the full-text
/// index (ranked by bm25), by substring for Chinese, Japanese and Korean, by MusicBrainz id
/// for a UUID, or everything in the table's own order for an empty query.
struct Search {
    join: String,
    join_parameters: Vec<Sql>,
    filter: String,
    parameters: Vec<Sql>,
    order: String,
}

/// Each table's search columns as the full-text index lists them, and their weights in bm25.
const WEIGHTS: &[(&str, &str)] = &[
    (
        "media_file_fts",
        "10.0, 5.0, 3.0, 3.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 1.0",
    ),
    ("album_fts", "10.0, 1.0, 3.0, 2.0, 1.0, 1.0, 1.0, 1.0"),
    ("artist_fts", "10.0, 1.0, 10.0"),
];
/// The columns a substring search reads, for words the index cannot split.
const LIKE_COLUMNS: &[(&str, &[&str])] = &[
    ("mf", &["title", "album", "artist", "album_artist"]),
    ("al", &["name", "album_artist"]),
    ("ar", &["name"]),
];

fn search_for(alias: &str, fts: &str, mbids: &[&str], text: &str, natural: &str) -> Search {
    let plain = |filter: String, parameters: Vec<Sql>, order: String| Search {
        join: String::new(),
        join_parameters: vec![],
        filter,
        parameters,
        order,
    };
    let text = text.trim().trim_end_matches('*').trim();
    if text.is_empty() || text == "\"\"" {
        return plain("1 = 1".into(), vec![], format!("order by {alias}.rowid"));
    }
    if is_uuid(text) {
        let filter = mbids
            .iter()
            .map(|c| format!("{alias}.{c} = ?"))
            .collect::<Vec<_>>()
            .join(" or ");
        return plain(
            filter,
            mbids.iter().map(|_| Sql::Text(text.into())).collect(),
            natural.into(),
        );
    }
    let tokens = words(text);
    if tokens.is_empty() {
        return plain("1 = 0".into(), vec![], natural.into());
    }
    if is_cjk(text) {
        let columns = LIKE_COLUMNS
            .iter()
            .find(|(a, _)| *a == alias)
            .map(|(_, c)| *c)
            .unwrap_or(&[]);
        let mut parts = Vec::new();
        let mut parameters = Vec::new();
        for token in &tokens {
            let either: Vec<String> = columns.iter().map(|c| format!("{alias}.{c} like ?")).collect();
            parts.push(format!("({})", either.join(" or ")));
            parameters.extend(columns.iter().map(|_| Sql::Text(format!("%{token}%"))));
        }
        return plain(parts.join(" and "), parameters, natural.into());
    }
    // FTS5 takes an implicit AND only between phrases, not before a parenthesised group.
    let expression = tokens
        .iter()
        .map(|t| format!("(\"{t}\" OR \"{t}\"*)"))
        .collect::<Vec<_>>()
        .join(" AND ");
    Search {
        join: format!("join {fts} on {fts}.rowid = {alias}.rowid and {fts} match ?"),
        join_parameters: vec![Sql::Text(expression)],
        filter: "1 = 1".into(),
        parameters: vec![],
        order: format!(
            "order by bm25({fts}, {}), {}",
            WEIGHTS
                .iter()
                .find(|(t, _)| *t == fts)
                .map(|(_, w)| *w)
                .unwrap_or("1.0"),
            natural.trim_start_matches("order by ")
        ),
    }
}

pub fn search(context: &Context) -> Answer {
    let query = &context.query;
    let text = query.get("query").unwrap_or("").to_string();
    let mut artists = Vec::new();
    if query.number("artistCount", 20, 0, 500)? > 0 {
        let s = search_for(
            "ar",
            "artist_fts",
            &["mbz_artist_id"],
            &text,
            "order by ar.order_artist_name",
        );
        let mut parameters = s.join_parameters.clone();
        parameters.extend(s.parameters.clone());
        let rows = context.rows(
            &format!(
                "select ar.* from artist ar {} where ar.missing = 0 and ar.id in (select artist_id from library_artist \
                 where {}) and ({}) {} {}",
                s.join,
                context.in_libraries("library_id"),
                s.filter,
                s.order,
                page(query, "artistCount", "artistOffset", 20, 500)?
            ),
            &parameters,
        )?;
        artists = context.artists(&rows)?;
    }
    let mut albums = Vec::new();
    if query.number("albumCount", 20, 0, 500)? > 0 {
        let s = search_for(
            "al",
            "album_fts",
            &["mbz_album_id", "mbz_release_group_id"],
            &text,
            "order by al.order_album_name",
        );
        let limit = page(query, "albumCount", "albumOffset", 20, 500)?;
        let rows = context.album_rows_with(&s.join, &s.join_parameters, &s.filter, &s.parameters, &s.order, &limit)?;
        albums = context.albums(&rows)?;
    }
    let mut songs = Vec::new();
    if query.number("songCount", 20, 0, 500)? > 0 {
        let s = search_for(
            "mf",
            "media_file_fts",
            &["mbz_recording_id", "mbz_release_track_id"],
            &text,
            "order by mf.order_title",
        );
        let limit = page(query, "songCount", "songOffset", 20, 500)?;
        let rows = context.song_rows_with(&s.join, &s.join_parameters, &s.filter, &s.parameters, &s.order, &limit)?;
        songs = context.songs(&rows)?;
    }
    one(
        "searchResult3",
        lists(vec![("artist", artists), ("album", albums), ("song", songs)]),
    )
}

/// The artist's songs that are Deezer's top tracks for them, in Deezer's order.
pub fn top_songs(context: &Context) -> Answer {
    let name = context.query.required("artist")?;
    let count = context.query.number("count", 50, 0, 500)? as usize;
    let tracks = match artist_info::top_tracks(&context.state.info, &name, count) {
        Ok(tracks) => tracks,
        Err(why) => {
            eprintln!("music-library: top songs for {name}: {why}");
            Vec::new()
        }
    };
    let rows = if tracks.is_empty() {
        Vec::new()
    } else {
        context.song_rows(
            "mf.id in (select l.media_file_id from media_file_artists l join artist a on a.id = l.artist_id \
             where a.name = ? collate nocase and l.role in ('artist', 'albumartist'))",
            &[Sql::Text(name)],
            "order by mf.path",
            "",
        )?
    };
    let songs: Vec<artist_info::Song> = rows
        .iter()
        .map(|r| artist_info::Song {
            id: r.text("id"),
            title: r.text("title"),
            album: r.text("album"),
            seconds: r.real("duration").unwrap_or(0.0),
        })
        .collect();
    let chosen: Vec<Record> = artist_info::pick(&tracks, &songs, count)
        .iter()
        .filter_map(|id| rows.iter().find(|r| r.text("id") == *id).cloned())
        .collect();
    one("topSongs", lists(vec![("song", context.songs(&chosen)?)]))
}

/// Songs by the artist (or the song's, or the album's) and by the artists like it.
pub fn similar_songs(context: &Context) -> Answer {
    let item = context.query.required("id")?;
    let found = context.rows(
        "select artist_id as id from media_file where id = ? union all select album_artist_id from album where id = ?",
        &[Sql::Text(item.clone()), Sql::Text(item.clone())],
    )?;
    let artist_id = found.first().map(|r| r.text("id")).unwrap_or(item);
    let row = context.artist_row(&artist_id)?;
    let mut ids = vec![artist_id];
    ids.extend(
        serde_json::from_str::<Vec<Value>>(&row.text("similar_artists"))
            .unwrap_or_default()
            .iter()
            .filter_map(|e| e["id"].as_str().map(String::from)),
    );
    let limit = format!("limit {}", context.query.number("count", 50, 0, 500)?);
    let rows = context.song_rows(
        &format!("mf.artist_id in ({})", marks(ids.len())),
        &text_values(&ids),
        "order by random()",
        &limit,
    )?;
    one("similarSongs2", lists(vec![("song", context.songs(&rows)?)]))
}

/// The song's lyrics: a `.lrc` beside the file, else a `.txt`, else those in its tags.
pub fn song_lyrics(context: &Context) -> Answer {
    let row = context.song_row(&context.query.required("id")?)?;
    let mut found = Vec::new();
    if let Some(path) = crate::media::song_path(context, &row) {
        for suffix in ["lrc", "txt"] {
            let beside = path.with_extension(suffix);
            if let Ok(text) = std::fs::read_to_string(&beside) {
                found.push(lyrics::structured(&text, &row.text("artist"), &row.text("title")));
                break;
            }
        }
    }
    if found.is_empty() {
        for entry in serde_json::from_str::<Vec<Value>>(&row.text("lyrics")).unwrap_or_default() {
            let lines: Vec<Value> = entry["line"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|line| match line.get("start").filter(|s| !s.is_null()) {
                    Some(start) => json!({"start": start, "value": line["value"]}),
                    None => json!({"value": line["value"]}),
                })
                .collect();
            if !lines.is_empty() {
                let mut shape = Map::new();
                shape.insert("displayArtist".into(), json!(row.text("artist")));
                shape.insert("displayTitle".into(), json!(row.text("title")));
                shape.insert(
                    "lang".into(),
                    json!(entry["lang"].as_str().filter(|l| !l.is_empty()).unwrap_or("xxx")),
                );
                shape.insert("line".into(), json!(lines));
                shape.insert("synced".into(), json!(entry["synced"].as_bool().unwrap_or(false)));
                found.push(Value::Object(shape));
            }
        }
    }
    one("lyricsList", json!({"structuredLyrics": found}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_of_several_words_finds_what_has_every_one() {
        let search = search_for("mf", "media_file_fts", &[], "song a", "order by mf.rowid");
        let Some(Sql::Text(expression)) = search.join_parameters.first() else {
            panic!("a full-text search");
        };
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "create virtual table media_file_fts using fts5(title);
                 insert into media_file_fts (title) values ('Song A'), ('Song B'), ('Another Tune');",
            )
            .unwrap();
        let found: Vec<String> = connection
            .prepare("select title from media_file_fts where media_file_fts match ?1")
            .unwrap()
            .query_map([expression], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(found, ["Song A"]);
    }
}
