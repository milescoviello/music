use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const NAMESPACE: Uuid = Uuid::from_u128(0x6f1c9e52_3b0a_4f7e_9d61_2a8c4b5e7d10);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Play {
    id: String,
    at: f64,
    #[serde(rename = "songID")]
    song_id: String,
    title: String,
    artist: String,
    album: String,
    #[serde(rename = "albumID")]
    album_id: Option<String>,
    #[serde(rename = "artistID")]
    artist_id: Option<String>,
    cover_art: Option<String>,
    duration: i64,
    genres: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Page {
    plays: Vec<Play>,
    after: i64,
    more: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    plays: i64,
    seconds: i64,
    first: Option<f64>,
    last: Option<f64>,
    last_row: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Tags {
    genre: Option<Vec<Genre>>,
}

#[derive(Deserialize)]
struct Genre {
    value: String,
}

pub fn genres(tags: Option<&str>) -> Vec<String> {
    let tags: Tags = tags
        .and_then(|tags| serde_json::from_str(tags).ok())
        .unwrap_or_default();
    tags.genre.into_iter().flatten().map(|genre| genre.value).collect()
}

fn play_id(row: i64) -> String {
    Uuid::new_v5(&NAMESPACE, format!("scrobble:{row}").as_bytes())
        .to_string()
        .to_uppercase()
}

/// The cursor is the row, not the time: imported plays are old but were written late, and a time
/// cursor would skip them.
pub fn page(library: &Connection, after: i64, user: &str, limit: usize) -> rusqlite::Result<Page> {
    let mut statement = library.prepare(
        "select s.id, s.submission_time, m.id, m.title, m.artist, m.album, m.album_id, m.album_artist_id, m.artist_id,
                m.duration, m.tags
         from scrobbles s
         join media_file m on m.id = s.media_file_id
         join user u on u.id = s.user_id
         where s.id > ?1 and (?2 = '' or u.user_name = ?2)
         order by s.id
         limit ?3",
    )?;
    let mut rows: Vec<(i64, Play)> = statement
        .query_map(params![after, user, limit as i64 + 1], |row| {
            let text = |at: usize| {
                row.get::<_, Option<String>>(at)
                    .map(|text| text.filter(|text| !text.is_empty()))
            };
            let number: i64 = row.get(0)?;
            let album_id = text(6)?;
            let play = Play {
                id: play_id(number),
                at: row.get(1)?,
                song_id: row.get(2)?,
                title: text(3)?.unwrap_or_default(),
                artist: text(4)?.unwrap_or_else(|| "Unknown Artist".into()),
                album: text(5)?.unwrap_or_else(|| "Unknown Album".into()),
                artist_id: text(7)?.or(text(8)?),
                cover_art: album_id.as_ref().map(|id| format!("al-{id}")),
                album_id,
                duration: row.get::<_, Option<f64>>(9)?.unwrap_or(0.0) as i64,
                genres: genres(row.get_ref(10)?.as_str_or_null()?),
            };
            Ok((number, play))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    Ok(Page {
        after: rows.last().map_or(after, |(number, _)| *number),
        plays: rows.into_iter().map(|(_, play)| play).collect(),
        more,
    })
}

/// Counted over the same join as `page`, so the two always agree.
pub fn summary(library: &Connection, user: &str) -> rusqlite::Result<Summary> {
    library.query_row(
        "select count(*), coalesce(sum(m.duration), 0), min(s.submission_time), max(s.submission_time), max(s.id)
         from scrobbles s
         join media_file m on m.id = s.media_file_id
         join user u on u.id = s.user_id
         where (?1 = '' or u.user_name = ?1)",
        [user],
        |row| {
            Ok(Summary {
                plays: row.get(0)?,
                seconds: row.get::<_, f64>(1)? as i64,
                first: row.get(2)?,
                last: row.get(3)?,
                last_row: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn library() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"create table user (id text, user_name text);
                insert into user values ('u1', 'listener'), ('u2', 'guest');
                create table media_file (id text, title text, artist text, album text, album_id text,
                    album_artist_id text, artist_id text, duration real, tags text);
                create table scrobbles (id integer primary key, media_file_id text, user_id text, submission_time integer);
                insert into media_file values ('s1', 'Low Tide', 'The Lanterns', 'Glass Harbor', 'a1', '', 'ar1', 201.6,
                    '{"genre": [{"id": "g", "value": "Dream Pop"}]}');
                insert into scrobbles values (1, 's1', 'u1', 1790000000), (2, 's1', 'u2', 1790000100),
                    (3, 's1', 'u1', 1760000000);"#,
            )
            .unwrap();
        connection
    }

    #[test]
    fn plays_are_paged_by_row_with_ids_that_stay() {
        let library = library();
        let first = page(&library, 0, "listener", 1).unwrap();
        assert_eq!((first.more, first.after), (true, 1));
        assert_eq!(
            serde_json::to_value(&first.plays[0]).unwrap(),
            json!({"id": "1E1ECF90-D225-5C51-BAB1-4D8EFB7F5C43", "at": 1790000000.0, "songID": "s1", "title": "Low Tide",
                "artist": "The Lanterns", "album": "Glass Harbor", "albumID": "a1", "artistID": "ar1",
                "coverArt": "al-a1", "duration": 201, "genres": ["Dream Pop"]})
        );
        let rest = page(&library, first.after, "listener", 10).unwrap();
        assert_eq!(
            (rest.more, rest.plays.len(), rest.plays[0].at),
            (false, 1, 1760000000.0)
        );
        assert_eq!(page(&library, 0, "", 10).unwrap().plays.len(), 3);
        assert_eq!(page(&library, 3, "listener", 10).unwrap().after, 3);
    }

    #[test]
    fn the_summary_counts_what_the_pages_hold() {
        let library = library();
        let counted = |plays, seconds, first, last, last_row| Summary {
            plays,
            seconds,
            first,
            last,
            last_row,
        };
        assert_eq!(
            summary(&library, "listener").unwrap(),
            counted(2, 403, Some(1760000000.0), Some(1790000000.0), 3)
        );
        assert_eq!(summary(&library, "nobody").unwrap(), counted(0, 0, None, None, 0));
    }
}
