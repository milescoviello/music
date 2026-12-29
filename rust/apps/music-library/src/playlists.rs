use std::collections::HashMap;

use rand::Rng;
use rand::distr::Alphanumeric;
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, Transaction};
use serde_json::{Map, Value, json};

use crate::browse::{Answer, one};
use crate::catalogue::Context;
use crate::database::Record;
use crate::envelope::SubsonicError;
use crate::songs_answer::SongsAnswer;
use crate::{smart, times};

pub const SMART_FRESH_SECONDS: f64 = 5.0;

pub fn new_id() -> String {
    rand::rng()
        .sample_iter(&Alphanumeric)
        .take(22)
        .map(char::from)
        .collect()
}

fn visible(context: &Context, row: &Record) -> bool {
    row.text("owner_id") == context.user_id() || row.flag("public") || context.is_admin()
}

fn playlist_row(context: &Context, id: &str) -> Result<Record, SubsonicError> {
    context
        .rows("select * from playlist where id = ?", &[Sql::Text(id.into())])?
        .into_iter()
        .next()
        .filter(|row| visible(context, row))
        .ok_or_else(|| SubsonicError::not_found("Playlist"))
}

fn writable(context: &Context, id: &str) -> Result<Record, SubsonicError> {
    let row = playlist_row(context, id)?;
    if row.text("owner_id") != context.user_id() && !context.is_admin() {
        return Err(SubsonicError::new(50, "Not the playlist's owner"));
    }
    if row.opt_text("rules").is_some() {
        return Err(SubsonicError::new(50, "A smart playlist is changed through its rules"));
    }
    Ok(row)
}

fn owner_name(context: &Context, owner: &str) -> String {
    context
        .rows("select user_name from user where id = ?", &[Sql::Text(owner.into())])
        .ok()
        .and_then(|rows| rows.first().map(|r| r.text("user_name")))
        .unwrap_or_default()
}

pub fn shape(context: &Context, row: &Record) -> Map<String, Value> {
    let id = row.text("id");
    let mut body = Map::new();
    body.insert("id".into(), json!(id));
    body.insert("name".into(), json!(row.text("name")));
    if let Some(comment) = row.opt_text("comment") {
        body.insert("comment".into(), json!(comment));
    }
    body.insert("songCount".into(), json!(row.int("song_count")));
    body.insert("duration".into(), json!(row.int("duration")));
    if row.flag("public") {
        body.insert("public".into(), json!(true));
    }
    body.insert("owner".into(), json!(owner_name(context, &row.text("owner_id"))));
    body.insert("created".into(), json!(times::api(&row.text("created_at"))));
    body.insert("changed".into(), json!(times::api(&row.text("updated_at"))));
    let hash = context.artwork_hash("pl", &id);
    body.insert(
        "coverArt".into(),
        json!(if hash.is_empty() {
            format!("pl-{id}")
        } else {
            format!("pl-{id}_{hash}")
        }),
    );
    let smart = row.opt_text("rules").is_some();
    body.insert(
        "readonly".into(),
        json!(smart || row.text("owner_id") != context.user_id()),
    );
    if smart && let Some(evaluated) = times::seconds(&row.text("evaluated_at")) {
        body.insert(
            "validUntil".into(),
            json!(times::api(&times::stored(evaluated + SMART_FRESH_SECONDS, 9))),
        );
    }
    body
}

/// Rows from before the time was kept, and those an older server wrote, count their present order as the order they
/// were added in.
pub fn keep_when_added(connection: &Connection) -> rusqlite::Result<()> {
    let columns: Vec<String> = connection
        .prepare("select name from pragma_table_info('playlist_tracks')")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    if columns.is_empty() {
        return Ok(());
    }
    if !columns.iter().any(|name| name == "added_at") {
        connection.execute("alter table playlist_tracks add column added_at datetime", [])?;
    }
    connection.execute(
        "update playlist_tracks set added_at = strftime('%Y-%m-%d %H:%M:%f', p.created, \
         printf('+%.3f seconds', playlist_tracks.id / 1000.0)) || '000000+00:00' \
         from (select id, coalesce(strftime('%Y-%m-%d %H:%M:%f', created_at), '2000-01-01') as created \
               from playlist where coalesce(rules, '') = '') p \
         where p.id = playlist_tracks.playlist_id and playlist_tracks.added_at is null",
        [],
    )?;
    Ok(())
}

fn added_times_latest_first(t: &Transaction, playlist: &str) -> rusqlite::Result<HashMap<String, Vec<String>>> {
    let mut times: HashMap<String, Vec<String>> = HashMap::new();
    let mut statement = t.prepare(
        "select media_file_id, added_at from playlist_tracks where playlist_id = ?1 and added_at is not null \
         order by added_at desc, id desc",
    )?;
    let mut rows = statement.query([playlist])?;
    while let Some(row) = rows.next()? {
        times.entry(row.get(0)?).or_default().push(row.get(1)?);
    }
    Ok(times)
}

fn added_order(connection: &Connection, playlist: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement =
        connection.prepare("select media_file_id from playlist_tracks where playlist_id = ?1 order by added_at, id")?;
    let ids = statement.query_map([playlist], |row| row.get(0))?;
    ids.collect()
}

pub fn replace_tracks(
    t: &Transaction,
    playlist: &str,
    songs: &[String],
    now: f64,
    evaluated: bool,
) -> rusqlite::Result<()> {
    const APART: f64 = 0.001;
    let mut known = if evaluated {
        HashMap::new()
    } else {
        added_times_latest_first(t, playlist)?
    };
    let latest = known
        .values()
        .filter_map(|times| times.first())
        .filter_map(|added| times::seconds(added))
        .fold(now - APART, f64::max);
    let mut added = (1..).map(|nth| times::stored(latest + f64::from(nth) * APART, 9));
    t.execute("delete from playlist_tracks where playlist_id = ?1", [playlist])?;
    {
        let mut insert = t.prepare(
            "insert into playlist_tracks (id, playlist_id, media_file_id, added_at) values (?1, ?2, ?3, ?4)",
        )?;
        for (index, song) in songs.iter().enumerate() {
            let when = match known.get_mut(song).and_then(Vec::pop) {
                Some(kept) => Some(kept),
                None if evaluated => None,
                None => added.next(),
            };
            insert.execute(rusqlite::params![index as i64 + 1, playlist, song, when])?;
        }
    }
    let stamp = times::stored(now, 9);
    let totals = "(select count(*) from playlist_tracks pt join media_file mf on mf.id = pt.media_file_id where pt.playlist_id = ?1), \
                  (select coalesce(sum(mf.duration), 0) from playlist_tracks pt join media_file mf on mf.id = pt.media_file_id where pt.playlist_id = ?1), \
                  (select coalesce(sum(mf.size), 0) from playlist_tracks pt join media_file mf on mf.id = pt.media_file_id where pt.playlist_id = ?1)";
    t.execute(
        &format!(
            "update playlist set (song_count, duration, size) = ({totals}), updated_at = ?2{} where id = ?1",
            if evaluated { ", evaluated_at = ?2" } else { "" }
        ),
        [playlist, &stamp],
    )?;
    Ok(())
}

fn track_ids(connection: &Connection, playlist: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement =
        connection.prepare("select media_file_id from playlist_tracks where playlist_id = ?1 order by id")?;
    let ids = statement.query_map([playlist], |row| row.get(0))?;
    ids.collect()
}

fn refreshed(context: &Context, row: Record) -> Result<Record, SubsonicError> {
    let Some(rules) = row.opt_text("rules") else {
        return Ok(row);
    };
    let fresh = times::seconds(&row.text("evaluated_at")).is_some_and(|at| context.now - at < SMART_FRESH_SECONDS);
    if fresh {
        return Ok(row);
    }
    let rules: Value = serde_json::from_str(&rules)
        .map_err(|e| SubsonicError::new(0, format!("Unreadable smart playlist rules: {e}")))?;
    let ids = smart::songs(
        &context.connection,
        &rules,
        &row.text("owner_id"),
        &context.libraries(),
        context.now,
    )?;
    let id = row.text("id");
    context.library.write(|t| keep_evaluated(t, &id, &ids, context.now))?;
    playlist_row(context, &id)
}

fn keep_evaluated(t: &Transaction, playlist: &str, songs: &[String], now: f64) -> rusqlite::Result<()> {
    if track_ids(t, playlist)? == songs {
        t.execute(
            "update playlist set evaluated_at = ?2 where id = ?1",
            [playlist, &times::stored(now, 9)],
        )?;
        return Ok(());
    }
    replace_tracks(t, playlist, songs, now, true)
}

pub fn playlists(context: &Context) -> Answer {
    let asked = context.query.get("username").map(str::to_lowercase);
    let rows = context.rows("select * from playlist order by name collate nocase", &[])?;
    let listed: Vec<Value> = rows
        .iter()
        .filter(|row| visible(context, row))
        .filter(|row| {
            asked
                .as_ref()
                .is_none_or(|name| owner_name(context, &row.text("owner_id")).to_lowercase() == *name)
        })
        .map(|row| shape(context, row).into())
        .collect();
    one("playlists", json!({"playlist": listed}))
}

pub fn playlist(context: &Context) -> Result<Option<SongsAnswer>, SubsonicError> {
    let row = refreshed(context, playlist_row(context, &context.query.required("id")?)?)?;
    let id = row.text("id");
    let mut about = shape(context, &row);
    if row.opt_text("rules").is_none() {
        about.insert("addedOrder".into(), json!(added_order(&context.connection, &id)?));
    }
    Ok(Some(SongsAnswer {
        key: "playlist",
        about,
        ids: track_ids(&context.connection, &id)?,
    }))
}

pub fn create(context: &Context) -> Answer {
    let query = &context.query;
    let songs = query.all("songId");
    for song in &songs {
        context.song_row(song)?;
    }
    let existing = query.get("playlistId").filter(|id| !id.is_empty()).map(String::from);
    let id = match &existing {
        Some(id) => {
            writable(context, id)?;
            id.clone()
        }
        None => new_id(),
    };
    let name = if existing.is_none() {
        Some(query.required("name")?)
    } else {
        None
    };
    let (user, stamp) = (context.user_id(), times::stored(context.now, 9));
    context.library.write(|t| -> Result<(), SubsonicError> {
        if let Some(name) = &name {
            t.execute(
                "insert into playlist (id, name, comment, duration, song_count, public, created_at, updated_at, path, sync, \
                 size, owner_id) values (?1, ?2, '', 0, 0, 0, ?3, ?3, '', 0, 0, ?4)",
                [&id, name, &stamp, &user],
            )?;
        }
        replace_tracks(t, &id, &songs, context.now, false)?;
        Ok(())
    })?;
    let asking = context.asking(vec![("id".into(), id)])?;
    playlist(&asking)?.map_or_else(|| Ok(Map::new()), |made| made.whole(&asking))
}

pub fn update(context: &Context) -> Answer {
    let query = &context.query;
    let id = query.required("playlistId")?;
    writable(context, &id)?;
    let adding = query.all("songIdToAdd");
    for song in &adding {
        context.song_row(song)?;
    }
    let mut removing: Vec<usize> = query
        .all("songIndexToRemove")
        .iter()
        .filter_map(|i| i.parse().ok())
        .collect();
    removing.sort_unstable_by(|a, b| b.cmp(a));
    removing.dedup();
    context.library.write(|t| -> Result<(), SubsonicError> {
        let mut ids = track_ids(t, &id)?;
        for index in &removing {
            if *index >= ids.len() {
                return Err(SubsonicError::new(0, format!("No song at index {index}")));
            }
            ids.remove(*index);
        }
        ids.extend(adding.iter().cloned());
        for (column, value) in [
            ("name", query.get("name").map(String::from)),
            ("comment", query.get("comment").map(String::from)),
        ] {
            if let Some(value) = value {
                t.execute(
                    &format!("update playlist set {column} = ?1 where id = ?2"),
                    [&value, &id],
                )?;
            }
        }
        if query.get("public").is_some() {
            t.execute(
                "update playlist set public = ?1 where id = ?2",
                rusqlite::params![query.flag("public", false), id],
            )?;
        }
        replace_tracks(t, &id, &ids, context.now, false)?;
        Ok(())
    })?;
    Ok(Map::new())
}

pub fn delete(context: &Context) -> Answer {
    let id = context.query.required("id")?;
    let row = playlist_row(context, &id)?;
    if row.text("owner_id") != context.user_id() && !context.is_admin() {
        return Err(SubsonicError::new(50, "Not the playlist's owner"));
    }
    context.library.write(|t| -> Result<(), SubsonicError> {
        t.execute("delete from playlist_tracks where playlist_id = ?1", [&id])?;
        t.execute("delete from playlist where id = ?1", [&id])?;
        Ok(())
    })?;
    Ok(Map::new())
}

pub fn move_track(
    context: &Context,
    playlist: &str,
    position: usize,
    insert_before: usize,
) -> Result<(), SubsonicError> {
    writable(context, playlist)?;
    context.library.write(|t| -> Result<(), SubsonicError> {
        let mut ids = track_ids(t, playlist)?;
        if position < 1 || position > ids.len() {
            return Err(SubsonicError::not_found("Track"));
        }
        let target = insert_before.clamp(1, ids.len());
        let moved = ids.remove(position - 1);
        ids.insert(target - 1, moved);
        replace_tracks(t, playlist, &ids, context.now, false)?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{Library, records};

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("library.db")).unwrap();
        library
            .write(|t| {
                t.execute_batch(
                    "create table media_file (id text, duration real, size integer);
                     create table playlist (id text, song_count integer, duration real, size integer,
                                            created_at text, updated_at text, evaluated_at text, rules text);
                     create table playlist_tracks (id integer, playlist_id text, media_file_id text);
                     insert into media_file values ('song-a', 200, 1000), ('song-b', 180, 900);
                     insert into media_file values ('song-c', 160, 800);
                     insert into playlist (id, rules) values ('smart', '{}');
                     insert into playlist (id, created_at, rules) values ('mine', '2026-01-02 03:04:05.5+00:00', '');
                     insert into playlist_tracks values (1, 'mine', 'song-c'), (2, 'mine', 'song-a'),
                                                        (3, 'mine', 'song-b'), (1, 'smart', 'song-a');",
                )?;
                keep_when_added(t)
            })
            .unwrap();
        (dir, library)
    }

    fn added(library: &Library, playlist: &str) -> Vec<String> {
        added_order(&library.read().unwrap(), playlist).unwrap()
    }

    fn rearrange(library: &Library, songs: &[&str], now: f64) {
        let songs: Vec<String> = songs.iter().map(|song| song.to_string()).collect();
        library
            .write(|t| replace_tracks(t, "mine", &songs, now, false))
            .unwrap();
    }

    #[test]
    fn the_order_a_playlist_has_now_is_the_order_its_songs_were_added_in() {
        let (_dir, library) = library();
        let now = track_ids(&library.read().unwrap(), "mine").unwrap();
        assert_eq!(added(&library, "mine"), now);
        rearrange(&library, &["song-a", "song-b", "song-c"], 2e9);
        assert_eq!(added(&library, "mine"), now, "moving songs changes nothing");
        library.write(|t| keep_when_added(t)).unwrap();
        assert_eq!(added(&library, "mine"), now, "nor does the server starting again");
    }

    #[test]
    fn a_song_added_comes_last_wherever_it_is_put_and_one_put_back_is_new() {
        let (_dir, library) = library();
        rearrange(&library, &["song-c", "song-b"], 2e9);
        rearrange(&library, &["song-a", "song-c", "song-b"], 2e9);
        assert_eq!(added(&library, "mine"), ["song-c", "song-b", "song-a"]);
        rearrange(&library, &["song-b", "song-a", "song-b", "song-c", "song-c"], 1e9);
        assert_eq!(
            added(&library, "mine"),
            ["song-c", "song-b", "song-a", "song-b", "song-c"],
            "after the others though the clock went back"
        );
    }

    #[test]
    fn a_smart_playlist_keeps_no_times() {
        let (_dir, library) = library();
        library
            .write(|t| {
                replace_tracks(t, "smart", &["song-b".into()], 2e9, true)?;
                keep_when_added(t)
            })
            .unwrap();
        let times: i64 = library
            .read()
            .unwrap()
            .query_row(
                "select count(added_at) from playlist_tracks where playlist_id = 'smart'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(times, 0);
    }

    fn stamps(library: &Library) -> (String, String) {
        let row = records(
            &library.read().unwrap(),
            "select * from playlist where id = 'smart'",
            [],
        )
        .unwrap()
        .remove(0);
        (row.text("updated_at"), row.text("evaluated_at"))
    }

    #[test]
    fn a_smart_playlist_evaluated_to_the_same_songs_keeps_its_change_stamp() {
        let (_dir, library) = library();
        let songs = ["song-a".to_string(), "song-b".to_string()];
        library.write(|t| keep_evaluated(t, "smart", &songs, 1_000.0)).unwrap();
        let (changed, _) = stamps(&library);

        library.write(|t| keep_evaluated(t, "smart", &songs, 2_000.0)).unwrap();
        let (unchanged, evaluated) = stamps(&library);
        assert_eq!(unchanged, changed);
        assert_eq!(evaluated, times::stored(2_000.0, 9));

        let reordered = ["song-b".to_string(), "song-a".to_string()];
        library
            .write(|t| keep_evaluated(t, "smart", &reordered, 3_000.0))
            .unwrap();
        let (moved, _) = stamps(&library);
        assert_eq!(moved, times::stored(3_000.0, 9));
    }
}
