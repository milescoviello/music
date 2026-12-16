//! Smart playlists: a playlist's `rules` (JSON) turned into the songs it holds.
//!
//! `{"all": [...]}` or `{"any": [...]}` nest; each condition is `{operator: {field: value}}`.
//! Operators: is, isNot, gt, lt, contains, notContains, startsWith, endsWith, inTheRange,
//! before, after, inTheLast and notInTheLast (days; a song never played is not in the last
//! days), inPlaylist and notInPlaylist. Then `sort` (fields, `-` for descending, `random`),
//! `order`, `limit` and `offset`. A field or operator not known here is an error.

use rusqlite::types::Value as Sql;
use serde_json::Value;

use crate::envelope::SubsonicError;

fn annotation(column: &str) -> String {
    format!(
        "(select an.{column} from annotation an where an.item_id = mf.id and an.item_type = 'media_file' and an.user_id = ?1)"
    )
}

pub fn column(field: &str) -> Option<String> {
    let plain = match field.to_lowercase().as_str() {
        "title" => "mf.title",
        "album" => "mf.album",
        "artist" => "mf.artist",
        "albumartist" => "mf.album_artist",
        "albumtype" => "mf.mbz_album_type",
        "albumcomment" => "mf.mbz_album_comment",
        "comment" => "mf.comment",
        "year" => "mf.year",
        "tracknumber" => "mf.track_number",
        "discnumber" => "mf.disc_number",
        "discsubtitle" => "mf.disc_subtitle",
        "duration" => "mf.duration",
        "bitrate" => "mf.bit_rate",
        "bitdepth" => "mf.bit_depth",
        "samplerate" => "mf.sample_rate",
        "bpm" => "mf.bpm",
        "channels" => "mf.channels",
        "size" => "mf.size",
        "filetype" => "mf.suffix",
        "filepath" => "mf.path",
        "compilation" => "mf.compilation",
        "hascoverart" => "mf.has_cover_art",
        "catalognumber" => "mf.catalog_num",
        "explicitstatus" => "mf.explicit_status",
        "sorttitle" => "mf.order_title",
        "sortalbum" => "mf.order_album_name",
        "sortartist" => "mf.order_artist_name",
        "sortalbumartist" => "mf.order_album_artist_name",
        "library_id" => "mf.library_id",
        "dateadded" => "mf.created_at",
        "datemodified" => "mf.updated_at",
        "originalyear" => "mf.original_year",
        "releaseyear" => "mf.release_year",
        "mbz_recording_id" => "mf.mbz_recording_id",
        "mbz_album_id" => "mf.mbz_album_id",
        "mbz_artist_id" => "mf.mbz_artist_id",
        "loved" => return Some(format!("coalesce({}, 0)", annotation("starred"))),
        "dateloved" => return Some(annotation("starred_at")),
        "lastplayed" => return Some(annotation("play_date")),
        "playcount" => return Some(format!("coalesce({}, 0)", annotation("play_count"))),
        "rating" => return Some(format!("coalesce({}, 0)", annotation("rating"))),
        _ => return None,
    };
    Some(plain.to_string())
}

const GENRE: &str = "mf.id in (select mft.media_file_id from media_file_tags mft join tag t on t.id = mft.tag_id \
                     where t.tag_name = 'genre' and t.tag_value ";

/// One playlist's rules as SQL over `media_file mf`; `?1` is the owner's id.
pub struct Rules<'a> {
    rules: &'a Value,
    pub parameters: Vec<Sql>,
    now: f64,
}

impl<'a> Rules<'a> {
    pub fn new(rules: &'a Value, user_id: &str, now: f64) -> Rules<'a> {
        Rules {
            rules,
            parameters: vec![Sql::Text(user_id.into())],
            now,
        }
    }

    fn mark(&mut self, value: Sql) -> String {
        self.parameters.push(value);
        format!("?{}", self.parameters.len())
    }

    fn sql_value(value: &Value) -> Sql {
        match value {
            Value::Bool(flag) => Sql::Integer(*flag as i64),
            Value::Number(n) if n.is_i64() => Sql::Integer(n.as_i64().unwrap_or(0)),
            Value::Number(n) => Sql::Real(n.as_f64().unwrap_or(0.0)),
            Value::String(text) => Sql::Text(text.clone()),
            other => Sql::Text(other.to_string()),
        }
    }

    pub fn filter(&mut self) -> Result<String, SubsonicError> {
        let rules = self.rules;
        if rules.get("all").is_some() || rules.get("any").is_some() {
            self.group(rules)
        } else {
            Ok("1 = 1".into())
        }
    }

    fn group(&mut self, group: &Value) -> Result<String, SubsonicError> {
        let (joiner, conditions) = match (group.get("all"), group.get("any")) {
            (Some(all), _) => (" and ", all),
            (_, Some(any)) => (" or ", any),
            _ => return Err(SubsonicError::new(0, "A smart playlist group needs all or any")),
        };
        let mut parts = Vec::new();
        for condition in conditions.as_array().into_iter().flatten() {
            parts.push(if condition.get("all").is_some() || condition.get("any").is_some() {
                self.group(condition)?
            } else {
                self.condition(condition)?
            });
        }
        if parts.is_empty() {
            parts.push("1 = 1".into());
        }
        Ok(format!("({})", parts.join(joiner)))
    }

    fn days_ago(&self, days: &Value) -> String {
        crate::times::stored(self.now - days.as_f64().unwrap_or(0.0) * 86_400.0, 0)
            .trim_end_matches("+00:00")
            .to_string()
    }

    fn condition(&mut self, condition: &Value) -> Result<String, SubsonicError> {
        let (operator, test) = condition
            .as_object()
            .and_then(|o| o.iter().next())
            .ok_or_else(|| SubsonicError::new(0, "An empty smart playlist condition"))?;
        let (field, value) = test
            .as_object()
            .and_then(|o| o.iter().next())
            .ok_or_else(|| SubsonicError::new(0, "A smart playlist condition without a field"))?;
        if field.eq_ignore_ascii_case("genre") {
            return self.genre(operator, value);
        }
        let column = column(field)
            .ok_or_else(|| SubsonicError::new(0, format!("Smart playlist field not supported: {field}")))?;
        let like = |pattern: &str| pattern.replace("{}", value.as_str().unwrap_or(&value.to_string()));
        Ok(match operator.as_str() {
            "is" => format!("{column} = {}", self.mark(Self::sql_value(value))),
            "isNot" => format!("{column} != {}", self.mark(Self::sql_value(value))),
            "gt" => format!("{column} > {}", self.mark(Self::sql_value(value))),
            "lt" => format!("{column} < {}", self.mark(Self::sql_value(value))),
            "contains" => format!("{column} like {}", self.mark(Sql::Text(like("%{}%")))),
            "notContains" => format!("not ({column} like {})", self.mark(Sql::Text(like("%{}%")))),
            "startsWith" => format!("{column} like {}", self.mark(Sql::Text(like("{}%")))),
            "endsWith" => format!("{column} like {}", self.mark(Sql::Text(like("%{}")))),
            "inTheRange" => {
                let range = value
                    .as_array()
                    .filter(|r| r.len() == 2)
                    .ok_or_else(|| SubsonicError::new(0, "inTheRange needs two values"))?;
                let (low, high) = (Self::sql_value(&range[0]), Self::sql_value(&range[1]));
                format!("{column} between {} and {}", self.mark(low), self.mark(high))
            }
            "before" => format!("{column} < {}", self.mark(Self::sql_value(value))),
            "after" => format!("{column} > {}", self.mark(Self::sql_value(value))),
            "inTheLast" => {
                let since = self.days_ago(value);
                format!("{column} > {}", self.mark(Sql::Text(since)))
            }
            "notInTheLast" => {
                let since = self.days_ago(value);
                format!("({column} < {} or {column} is null)", self.mark(Sql::Text(since)))
            }
            "inPlaylist" | "notInPlaylist" => {
                let id = value
                    .get("id")
                    .and_then(Value::as_str)
                    .or(value.as_str())
                    .unwrap_or("")
                    .to_string();
                let inside = format!(
                    "mf.id in (select media_file_id from playlist_tracks where playlist_id = {})",
                    self.mark(Sql::Text(id))
                );
                if operator == "inPlaylist" {
                    inside
                } else {
                    format!("not ({inside})")
                }
            }
            other => {
                return Err(SubsonicError::new(
                    0,
                    format!("Smart playlist operator not supported: {other}"),
                ));
            }
        })
    }

    fn genre(&mut self, operator: &str, value: &Value) -> Result<String, SubsonicError> {
        let text = value.as_str().unwrap_or("").to_string();
        Ok(match operator {
            "is" => format!("{GENRE}= {})", self.mark(Sql::Text(text))),
            "isNot" => format!("not {GENRE}= {})", self.mark(Sql::Text(text))),
            "contains" => format!("{GENRE}like {})", self.mark(Sql::Text(format!("%{text}%")))),
            "notContains" => format!("not {GENRE}like {})", self.mark(Sql::Text(format!("%{text}%")))),
            other => {
                return Err(SubsonicError::new(
                    0,
                    format!("Smart playlist operator not supported for genre: {other}"),
                ));
            }
        })
    }

    pub fn order(&self) -> Result<String, SubsonicError> {
        let sort = self
            .rules
            .get("sort")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("title");
        let descending = self
            .rules
            .get("order")
            .and_then(Value::as_str)
            .is_some_and(|o| o.eq_ignore_ascii_case("desc"));
        let mut parts = Vec::new();
        for raw in sort.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let flip = raw.starts_with('-');
            let name = raw.trim_start_matches(['+', '-']);
            if name.eq_ignore_ascii_case("random") {
                parts.push("random()".to_string());
                continue;
            }
            let column = column(name)
                .ok_or_else(|| SubsonicError::new(0, format!("Smart playlist sort not supported: {name}")))?;
            parts.push(format!("{column} {}", if descending != flip { "desc" } else { "asc" }));
        }
        parts.push("mf.id".into());
        Ok(format!("order by {}", parts.join(", ")))
    }

    pub fn limit(&self) -> String {
        let limit = self.rules.get("limit").and_then(Value::as_i64).filter(|l| *l > 0);
        let offset = self.rules.get("offset").and_then(Value::as_i64).filter(|o| *o > 0);
        match (limit, offset) {
            (Some(l), Some(o)) => format!("limit {l} offset {o}"),
            (Some(l), None) => format!("limit {l}"),
            (None, Some(o)) => format!("limit -1 offset {o}"),
            (None, None) => String::new(),
        }
    }
}

/// The ids of the songs a smart playlist holds now, in its order.
pub fn songs(
    connection: &rusqlite::Connection,
    rules: &Value,
    owner: &str,
    libraries: &[i64],
    now: f64,
) -> Result<Vec<String>, SubsonicError> {
    let mut compiled = Rules::new(rules, owner, now);
    let filter = compiled.filter()?;
    let chosen = if libraries.is_empty() {
        "-1".into()
    } else {
        libraries.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    };
    let sql = format!(
        "select mf.id from media_file mf where mf.missing = 0 and mf.library_id in ({chosen}) and {filter} {} {}",
        compiled.order()?,
        compiled.limit()
    );
    let mut statement = connection.prepare(&sql)?;
    let ids = statement.query_map(rusqlite::params_from_iter(compiled.parameters.iter()), |row| {
        row.get::<_, String>(0)
    })?;
    Ok(ids.collect::<Result<Vec<_>, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;

    fn library() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "create table media_file (id text, title text, library_id integer, missing integer, created_at text);
                 create table annotation (user_id text, item_id text, item_type text, play_count integer, play_date text,
                                          rating integer, starred integer, starred_at text);
                 create table playlist_tracks (id integer, playlist_id text, media_file_id text);
                 insert into media_file values ('a', 'Song A', 1, 0, '2026-12-01 10:00:00.000+00:00'),
                                               ('b', 'Song B', 1, 0, '2026-01-01 10:00:00.000+00:00'),
                                               ('c', 'Song C', 1, 0, '2026-12-10 10:00:00.000+00:00'),
                                               ('d', 'Song D', 2, 0, '2026-12-10 10:00:00.000+00:00');
                 insert into annotation values ('u', 'a', 'media_file', 3, '2026-12-14 09:00:00.000+00:00', 0, 1, '2026-12-02 00:00:00+00:00'),
                                               ('u', 'b', 'media_file', 1, '2026-06-01 09:00:00.000+00:00', 0, 1, '2026-12-03 00:00:00+00:00');",
            )
            .unwrap();
        connection
    }

    // 2026-12-15 00:00:00 UTC.
    const NOW: f64 = 1_797_292_800.0;

    #[test]
    fn rules_pick_and_order_the_songs() {
        let connection = library();
        let loved = json!({"all": [{"is": {"loved": true}}], "sort": "dateLoved", "order": "desc"});
        assert_eq!(songs(&connection, &loved, "u", &[1], NOW).unwrap(), vec!["b", "a"]);
        let recent = json!({"all": [{"inTheLast": {"dateAdded": 30}}], "sort": "dateAdded", "order": "desc"});
        assert_eq!(songs(&connection, &recent, "u", &[1], NOW).unwrap(), vec!["c", "a"]);
        let forgotten = json!({"all": [{"is": {"loved": true}}, {"notInTheLast": {"lastPlayed": 30}}]});
        assert_eq!(songs(&connection, &forgotten, "u", &[1], NOW).unwrap(), vec!["b"]);
        let everything = json!({"all": [{"contains": {"title": ""}}], "sort": "-title", "limit": 2});
        assert_eq!(
            songs(&connection, &everything, "u", &[1, 2], NOW).unwrap(),
            vec!["d", "c"]
        );
        let unknown = json!({"all": [{"is": {"nosuchfield": 1}}]});
        assert!(songs(&connection, &unknown, "u", &[1], NOW).is_err());
    }
}
