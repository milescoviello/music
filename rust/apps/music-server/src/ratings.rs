use rusqlite::{Connection, OptionalExtension, Row};
use serde_json::{Value, json};

fn text(row: &Row, at: usize) -> rusqlite::Result<Option<String>> {
    row.get(at)
}

fn cover(kind: &str, id: Option<&str>) -> Option<String> {
    id.map(|id| {
        if id.is_empty() {
            String::new()
        } else {
            format!("{kind}-{id}")
        }
    })
}

pub fn rated(library: &Connection, user: &str) -> rusqlite::Result<Vec<Value>> {
    let rows: Vec<(String, String, i64)> = library
        .prepare(
            "select a.item_type, a.item_id, max(a.rating)
             from annotation a join user u on u.id = a.user_id
             where a.rating > 0 and (?1 = '' or u.user_name = ?1)
             group by a.item_type, a.item_id",
        )?
        .query_map([user], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut songs =
        library.prepare("select title, artist, album, album_id, artist_id, duration from media_file where id = ?")?;
    let mut albums = library.prepare("select name, album_artist, album_artist_id from album where id = ?")?;
    let mut artists = library.prepare("select name from artist where id = ?")?;
    let mut found = Vec::with_capacity(rows.len());
    for (kind, id, stars) in rows {
        let item = match kind.as_str() {
            "media_file" => songs.query_row([&id], |row| {
                let album = text(row, 3)?;
                Ok(
                    json!({"about": "song", "id": id, "stars": stars, "title": text(row, 0)?, "artist": text(row, 1)?,
                    "album": text(row, 2)?, "coverArt": cover("al", album.as_deref()), "albumID": album,
                    "artistID": text(row, 4)?, "duration": row.get::<_, Option<f64>>(5)?.unwrap_or(0.0) as i64}),
                )
            }),
            "album" => albums.query_row([&id], |row| {
                Ok(
                    json!({"about": "album", "id": id, "stars": stars, "title": text(row, 0)?, "artist": text(row, 1)?,
                    "artistID": text(row, 2)?, "coverArt": format!("al-{id}")}),
                )
            }),
            "artist" => artists.query_row([&id], |row| {
                Ok(
                    json!({"about": "artist", "id": id, "stars": stars, "title": text(row, 0)?,
                    "coverArt": format!("ar-{id}")}),
                )
            }),
            _ => continue,
        };
        found.extend(item.optional()?);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_albums_and_artists_with_stars_for_that_user() {
        let library = Connection::open_in_memory().unwrap();
        library
            .execute_batch(
                "create table user (id text, user_name text);
                create table annotation (user_id text, item_id text, item_type text, rating int);
                create table media_file (id text, title text, artist text, album text, album_id text, artist_id text,
                    duration real);
                create table album (id text, name text, album_artist text, album_artist_id text);
                create table artist (id text, name text);
                insert into user values ('u1', 'me'), ('u2', 'someone');
                insert into media_file values ('s1', 'Low Tide', 'Glass Harbor', 'Salt Year', 'al1', 'ar1', 241.6);
                insert into album values ('al1', 'Salt Year', 'Glass Harbor', 'ar1');
                insert into artist values ('ar1', 'Glass Harbor');
                insert into annotation values ('u1', 's1', 'media_file', 4), ('u1', 'al1', 'album', 5),
                    ('u1', 'ar1', 'artist', 3), ('u2', 's1', 'media_file', 1), ('u1', 'gone', 'media_file', 2),
                    ('u1', 'unrated', 'media_file', 0);",
            )
            .unwrap();
        assert_eq!(
            rated(&library, "me").unwrap(),
            [
                json!({"about": "album", "id": "al1", "stars": 5, "title": "Salt Year", "artist": "Glass Harbor",
                    "artistID": "ar1", "coverArt": "al-al1"}),
                json!({"about": "artist", "id": "ar1", "stars": 3, "title": "Glass Harbor", "coverArt": "ar-ar1"}),
                json!({"about": "song", "id": "s1", "stars": 4, "title": "Low Tide", "artist": "Glass Harbor",
                    "album": "Salt Year", "albumID": "al1", "artistID": "ar1", "coverArt": "al-al1", "duration": 241}),
            ]
        );
    }
}
