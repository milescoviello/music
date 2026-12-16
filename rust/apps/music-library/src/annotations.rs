//! The user's marks on the library: stars, ratings and plays.
//!
//! A play (`scrobble` with `submission`) is one transaction: the song's, its album's and each
//! of its artists' play counts go up by one and their last play becomes the later of the two,
//! and the play is logged in `scrobbles`. It is on disk before the answer goes back, so a
//! client that hears no answer sends it again; a play logged already (the same song and
//! second) is not counted twice. A scrobble without `submission` is what is playing now.

use rusqlite::Transaction;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::browse::{Answer, one};
use crate::catalogue::Context;
use crate::database::Record;
use crate::envelope::SubsonicError;
use crate::state::{NOW_PLAYING_SECONDS, Playing};
use crate::times;

fn upsert(t: &Transaction, user: &str, kind: &str, item: &str, columns: &[(&str, Sql)]) -> rusqlite::Result<()> {
    let sets = columns
        .iter()
        .map(|(c, _)| format!("{c} = ?"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut values: Vec<Sql> = columns.iter().map(|(_, v)| v.clone()).collect();
    values.extend([Sql::Text(user.into()), Sql::Text(kind.into()), Sql::Text(item.into())]);
    let changed = t.execute(
        &format!("update annotation set {sets} where user_id = ? and item_type = ? and item_id = ?"),
        rusqlite::params_from_iter(values.iter()),
    )?;
    if changed == 0 {
        let names: Vec<&str> = ["user_id", "item_type", "item_id"]
            .into_iter()
            .chain(columns.iter().map(|(c, _)| *c))
            .collect();
        let mut values: Vec<Sql> = vec![Sql::Text(user.into()), Sql::Text(kind.into()), Sql::Text(item.into())];
        values.extend(columns.iter().map(|(_, v)| v.clone()));
        t.execute(
            &format!(
                "insert into annotation ({}) values ({})",
                names.join(", "),
                vec!["?"; names.len()].join(", ")
            ),
            rusqlite::params_from_iter(values.iter()),
        )?;
    }
    Ok(())
}

/// Which table an id is from: a song, an album or an artist.
fn kind_of(context: &Context, id: &str) -> Result<&'static str, SubsonicError> {
    for (kind, table) in [("media_file", "media_file"), ("album", "album"), ("artist", "artist")] {
        if !context
            .rows(&format!("select 1 from {table} where id = ?"), &[Sql::Text(id.into())])?
            .is_empty()
        {
            return Ok(kind);
        }
    }
    Err(SubsonicError::new(70, format!("Item not found: {id}")))
}

fn mark_star(context: &Context, starred: bool) -> Answer {
    let query = &context.query;
    let mut items = Vec::new();
    for id in query.all("id") {
        items.push((kind_of(context, &id)?, id));
    }
    items.extend(query.all("albumId").into_iter().map(|id| ("album", id)));
    items.extend(query.all("artistId").into_iter().map(|id| ("artist", id)));
    if items.is_empty() {
        return Err(SubsonicError::missing("id, albumId or artistId"));
    }
    let stamp = times::stored(context.now, 9);
    let user = context.user_id();
    context.library.write(|t| -> Result<(), SubsonicError> {
        for (kind, id) in &items {
            upsert(
                t,
                &user,
                kind,
                id,
                &[
                    ("starred", Sql::Integer(starred as i64)),
                    ("starred_at", Sql::Text(stamp.clone())),
                ],
            )?;
        }
        Ok(())
    })?;
    Ok(Map::new())
}

pub fn star(context: &Context) -> Answer {
    mark_star(context, true)
}

pub fn unstar(context: &Context) -> Answer {
    mark_star(context, false)
}

pub fn set_rating(context: &Context) -> Answer {
    let id = context.query.required("id")?;
    let rating = context.query.number("rating", -1, -1, 6)?;
    if !(0..=5).contains(&rating) {
        return Err(SubsonicError::new(0, "rating must be from 0 to 5"));
    }
    let kind = kind_of(context, &id)?;
    let (user, stamp) = (context.user_id(), times::stored(context.now, 9));
    context.library.write(|t| -> Result<(), SubsonicError> {
        upsert(
            t,
            &user,
            kind,
            &id,
            &[("rating", Sql::Integer(rating)), ("rated_at", Sql::Text(stamp.clone()))],
        )?;
        t.execute(
            &format!(
                "update {kind} set average_rating = coalesce((select round(avg(rating), 2) from annotation \
                 where item_id = ?1 and item_type = ?2 and rating > 0), 0) where id = ?1"
            ),
            [&id, kind],
        )?;
        Ok(())
    })?;
    Ok(Map::new())
}

/// One play, in the transaction; false when this play was logged already.
pub fn record_play(t: &Transaction, user: &str, song: &Record, played_at: f64) -> rusqlite::Result<bool> {
    let second = played_at.floor() as i64;
    let id = song.text("id");
    let logged: i64 = t.query_row(
        "select count(*) from scrobbles where user_id = ?1 and media_file_id = ?2 and submission_time = ?3",
        rusqlite::params![user, id, second],
        |row| row.get(0),
    )?;
    if logged > 0 {
        return Ok(false);
    }
    let stamp = times::stored(played_at, 3);
    let participants: Map<String, Value> = serde_json::from_str(&song.text("participants")).unwrap_or_default();
    let mut targets = vec![("media_file", id.clone()), ("album", song.text("album_id"))];
    for artist in participants
        .get("artist")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(artist_id) = artist["id"].as_str() {
            targets.push(("artist", artist_id.to_string()));
        }
    }
    for (kind, item) in targets {
        let changed = t.execute(
            "update annotation set play_count = coalesce(play_count, 0) + 1, play_date = max(ifnull(play_date, ''), ?1) \
             where user_id = ?2 and item_type = ?3 and item_id = ?4",
            rusqlite::params![stamp, user, kind, item],
        )?;
        if changed == 0 {
            t.execute(
                "insert into annotation (user_id, item_type, item_id, play_count, play_date) values (?1, ?2, ?3, 1, ?4)",
                rusqlite::params![user, kind, item, stamp],
            )?;
        }
    }
    t.execute(
        "insert into scrobbles (media_file_id, user_id, submission_time) values (?1, ?2, ?3)",
        rusqlite::params![id, user, second],
    )?;
    Ok(true)
}

pub fn scrobble(context: &Context) -> Answer {
    let query = &context.query;
    let ids = query.all("id");
    if ids.is_empty() {
        return Err(SubsonicError::missing("id"));
    }
    let given = query.all("time");
    if !given.is_empty() && given.len() != ids.len() {
        return Err(SubsonicError::new(
            10,
            "time must be given once for each id, or not at all",
        ));
    }
    let mut played = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        let at = match given.get(index) {
            Some(ms) => {
                ms.parse::<f64>()
                    .map_err(|_| SubsonicError::new(10, "time is not a number"))?
                    / 1000.0
            }
            None => context.now,
        };
        played.push((context.song_row(id)?, at));
    }
    if !query.flag("submission", true) {
        let (song, _) = played.last().expect("ids is not empty");
        let player = query.get("c").unwrap_or("").to_string();
        context
            .state
            .now_playing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                (context.user_id(), player),
                Playing {
                    song_id: song.text("id"),
                    at: context.now,
                    username: context.user.text("user_name"),
                },
            );
        return Ok(Map::new());
    }
    let user = context.user_id();
    context.library.write(|t| -> Result<(), SubsonicError> {
        for (song, at) in &played {
            record_play(t, &user, song, *at)?;
        }
        Ok(())
    })?;
    Ok(Map::new())
}

pub fn now_playing(context: &Context) -> Answer {
    let entries: Vec<((String, String), Playing)> = {
        let mut playing = context.state.now_playing.lock().unwrap_or_else(|p| p.into_inner());
        playing.retain(|_, entry| context.now - entry.at <= NOW_PLAYING_SECONDS);
        playing.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let mut listed = Vec::new();
    for ((_, player), entry) in entries {
        let rows = context.song_rows("mf.id = ?", &[Sql::Text(entry.song_id.clone())], "", "")?;
        if let Some(mut shaped) = context.songs(&rows)?.into_iter().next() {
            shaped["username"] = json!(entry.username);
            shaped["minutesAgo"] = json!(((context.now - entry.at) / 60.0) as i64);
            shaped["playerId"] = json!(0);
            shaped["playerName"] = json!(player);
            listed.push(shaped);
        }
    }
    one("nowPlaying", json!({"entry": listed}))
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
                    r#"create table media_file (id text, album_id text, participants text);
                       create table annotation (user_id text, item_id text, item_type text, play_count integer default 0,
                                                play_date text, rating integer default 0, starred integer default 0,
                                                starred_at text, rated_at text, unique (user_id, item_id, item_type));
                       create table scrobbles (id integer primary key, media_file_id text, user_id text, submission_time integer);
                       insert into media_file values ('song-a', 'album-a',
                           '{"artist":[{"id":"artist-a","name":"Test Artist"},{"id":"artist-b","name":"Guest"}]}');"#,
                )
            })
            .unwrap();
        (dir, library)
    }

    fn song(library: &Library) -> Record {
        records(&library.read().unwrap(), "select * from media_file", [])
            .unwrap()
            .remove(0)
    }

    fn plays(library: &Library, kind: &str, item: &str) -> (i64, String) {
        library
            .read()
            .unwrap()
            .query_row(
                "select play_count, play_date from annotation where item_type = ?1 and item_id = ?2",
                [kind, item],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn a_play_counts_for_the_song_its_album_and_each_artist_and_is_logged() {
        let (_dir, library) = library();
        let song = song(&library);
        assert!(
            library
                .write(|t| record_play(t, "u1", &song, 1_797_366_983.25))
                .unwrap()
        );
        for (kind, item) in [
            ("media_file", "song-a"),
            ("album", "album-a"),
            ("artist", "artist-a"),
            ("artist", "artist-b"),
        ] {
            assert_eq!(
                plays(&library, kind, item),
                (1, "2026-12-15 20:36:23.250+00:00".to_string())
            );
        }
        let logged: i64 = library
            .read()
            .unwrap()
            .query_row("select count(*) from scrobbles", [], |r| r.get(0))
            .unwrap();
        assert_eq!(logged, 1);
    }

    #[test]
    fn a_play_sent_again_is_counted_once_and_an_older_one_does_not_move_the_last_play_back() {
        let (_dir, library) = library();
        let song = song(&library);
        assert!(library.write(|t| record_play(t, "u1", &song, 2_000.0)).unwrap());
        assert!(!library.write(|t| record_play(t, "u1", &song, 2_000.4)).unwrap());
        assert!(library.write(|t| record_play(t, "u1", &song, 1_000.0)).unwrap());
        let (count, last) = plays(&library, "media_file", "song-a");
        assert_eq!(count, 2);
        assert_eq!(last, "1970-01-01 00:33:20.000+00:00");
    }
}
