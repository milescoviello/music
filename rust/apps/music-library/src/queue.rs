//! The play queue kept for the user across devices, and bookmarks (a place in a song).

use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use crate::browse::{Answer, one};
use crate::catalogue::{Context, marks};
use crate::database::Record;
use crate::envelope::SubsonicError;
use crate::playlists::new_id;
use crate::times;

pub fn play_queue(context: &Context) -> Answer {
    let Some(row) = context
        .rows(
            "select * from playqueue where user_id = ?",
            &[Sql::Text(context.user_id())],
        )?
        .into_iter()
        .next()
        .filter(|row| row.opt_text("items").is_some())
    else {
        return Ok(Map::new());
    };
    let ids: Vec<String> = row.text("items").split(',').map(String::from).collect();
    let rows = context.song_rows(
        &format!("mf.id in ({})", marks(ids.len())),
        &ids.iter().map(|id| Sql::Text(id.clone())).collect::<Vec<_>>(),
        "",
        "",
    )?;
    let ordered: Vec<Record> = ids
        .iter()
        .filter_map(|id| rows.iter().find(|r| r.text("id") == *id).cloned())
        .collect();
    let mut body = Map::new();
    body.insert("entry".into(), json!(context.songs(&ordered)?));
    let current = row.int("current");
    if let Some(id) = usize::try_from(current).ok().and_then(|i| ids.get(i)) {
        body.insert("current".into(), json!(id));
    }
    body.insert("position".into(), json!(row.int("position")));
    body.insert("username".into(), json!(context.user.text("user_name")));
    body.insert("changed".into(), json!(times::api(&row.text("updated_at"))));
    body.insert("changedBy".into(), json!(row.text("changed_by")));
    one("playQueue", Value::Object(body))
}

pub fn save_play_queue(context: &Context) -> Answer {
    let query = &context.query;
    let ids = query.all("id");
    for id in &ids {
        context.song_row(id)?;
    }
    let current = query.get("current").map(String::from);
    let index = match &current {
        Some(current) => ids
            .iter()
            .position(|id| id == current)
            .ok_or_else(|| SubsonicError::new(0, "current is not one of the queue's songs"))?,
        None => 0,
    };
    let position = query.number("position", 0, 0, i64::MAX)?;
    let changed_by = query.get("c").unwrap_or("").to_string();
    let (user, stamp, items) = (context.user_id(), times::stored(context.now, 9), ids.join(","));
    context.library.write(|t| -> Result<(), SubsonicError> {
        if ids.is_empty() {
            t.execute("delete from playqueue where user_id = ?1", [&user])?;
            return Ok(());
        }
        let changed = t.execute(
            "update playqueue set current = ?1, changed_by = ?2, items = ?3, updated_at = ?4, position = ?5 where user_id = ?6",
            rusqlite::params![index as i64, changed_by, items, stamp, position, user],
        )?;
        if changed == 0 {
            t.execute(
                "insert into playqueue (id, user_id, current, changed_by, items, created_at, updated_at, position) \
                 values (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
                rusqlite::params![new_id(), user, index as i64, changed_by, items, stamp, position],
            )?;
        }
        Ok(())
    })?;
    Ok(Map::new())
}

pub fn bookmarks(context: &Context) -> Answer {
    let rows = context.rows(
        "select * from bookmark where user_id = ? and item_type = 'media_file' order by updated_at desc",
        &[Sql::Text(context.user_id())],
    )?;
    let mut listed = Vec::new();
    for row in rows {
        let songs = context.song_rows("mf.id = ?", &[Sql::Text(row.text("item_id"))], "", "")?;
        if let Some(entry) = context.songs(&songs)?.into_iter().next() {
            listed.push(
                json!({"position": row.int("position"), "username": context.user.text("user_name"),
                               "comment": row.text("comment"), "created": times::api(&row.text("created_at")),
                               "changed": times::api(&row.text("updated_at")), "entry": entry}),
            );
        }
    }
    one(
        "bookmarks",
        if listed.is_empty() {
            json!({})
        } else {
            json!({"bookmark": listed})
        },
    )
}

pub fn create_bookmark(context: &Context) -> Answer {
    let song = context.song_row(&context.query.required("id")?)?;
    let position = context.query.number("position", -1, -1, i64::MAX)?;
    if position < 0 {
        return Err(SubsonicError::missing("position"));
    }
    let comment = context.query.get("comment").unwrap_or("").to_string();
    let changed_by = context.query.get("c").unwrap_or("").to_string();
    let (user, stamp, id) = (context.user_id(), times::stored(context.now, 9), song.text("id"));
    context.library.write(|t| -> Result<(), SubsonicError> {
        let changed = t.execute(
            "update bookmark set position = ?1, comment = ?2, changed_by = ?3, updated_at = ?4 \
             where user_id = ?5 and item_id = ?6 and item_type = 'media_file'",
            rusqlite::params![position, comment, changed_by, stamp, user, id],
        )?;
        if changed == 0 {
            t.execute(
                "insert into bookmark (user_id, item_id, item_type, comment, position, changed_by, created_at, updated_at) \
                 values (?1, ?2, 'media_file', ?3, ?4, ?5, ?6, ?6)",
                rusqlite::params![user, id, comment, position, changed_by, stamp],
            )?;
        }
        Ok(())
    })?;
    Ok(Map::new())
}

pub fn delete_bookmark(context: &Context) -> Answer {
    let id = context.query.required("id")?;
    let user = context.user_id();
    context
        .library
        .write(|t| t.execute("delete from bookmark where user_id = ?1 and item_id = ?2", [&user, &id]))?;
    Ok(Map::new())
}
