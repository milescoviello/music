use std::cell::RefCell;
use std::collections::HashMap;

use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value};

use crate::database::{Library, Record, in_order, records};
use crate::envelope::SubsonicError;
use crate::shapes;
use crate::state::State;

pub const SONGS_AT_ONCE: usize = 500;

#[derive(Debug, Clone, Default)]
pub struct Query {
    pairs: Vec<(String, String)>,
}

impl Query {
    pub fn new(pairs: Vec<(String, String)>) -> Query {
        Query { pairs }
    }

    pub fn parse(text: &str) -> Query {
        Query::new(form_urlencoded::parse(text.as_bytes()).into_owned().collect())
    }

    pub fn extend(&mut self, other: Query) {
        self.pairs.extend(other.pairs);
    }

    pub fn pairs(&self) -> &[(String, String)] {
        &self.pairs
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn all(&self, name: &str) -> Vec<String> {
        self.pairs
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .collect()
    }

    pub fn required(&self, name: &str) -> Result<String, SubsonicError> {
        self.get(name)
            .filter(|value| !value.is_empty())
            .map(String::from)
            .ok_or_else(|| SubsonicError::missing(name))
    }

    pub fn number(&self, name: &str, default: i64, lowest: i64, highest: i64) -> Result<i64, SubsonicError> {
        match self.get(name).filter(|value| !value.is_empty()) {
            None => Ok(default),
            Some(text) => text
                .trim()
                .parse::<i64>()
                .map(|n| n.clamp(lowest, highest))
                .map_err(|_| SubsonicError::new(10, format!("{name} is not a number"))),
        }
    }

    pub fn flag(&self, name: &str, default: bool) -> bool {
        self.get(name)
            .map(|value| matches!(value.to_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(default)
    }
}

pub fn page(query: &Query, count: &str, offset: &str, default: i64, most: i64) -> Result<String, SubsonicError> {
    Ok(format!(
        "limit {} offset {}",
        query.number(count, default, 0, most)?,
        query.number(offset, 0, 0, i64::MAX)?
    ))
}

pub fn marks(count: usize) -> String {
    vec!["?"; count].join(",")
}

pub struct Context<'a> {
    pub connection: Connection,
    pub library: &'a Library,
    pub state: &'a State,
    pub user: Record,
    pub query: Query,
    pub base_url: String,
    pub now: f64,
    user_libraries: Vec<i64>,
    hashes: RefCell<HashMap<(String, String), String>>,
}

impl<'a> Context<'a> {
    pub fn new(
        library: &'a Library,
        state: &'a State,
        user: Record,
        query: Query,
        base_url: String,
        now: f64,
    ) -> Result<Context<'a>, SubsonicError> {
        let connection = library.read()?;
        let user_libraries = records(
            &connection,
            "select library_id from user_library where user_id = ?1 order by library_id",
            [user.text("id")],
        )?
        .iter()
        .map(|row| row.int("library_id"))
        .collect();
        Ok(Context {
            connection,
            library,
            state,
            user,
            query,
            base_url,
            now,
            user_libraries,
            hashes: RefCell::new(HashMap::new()),
        })
    }

    pub fn asking(&self, pairs: Vec<(String, String)>) -> Result<Context<'a>, SubsonicError> {
        Context::new(
            self.library,
            self.state,
            self.user.clone(),
            Query::new(pairs),
            self.base_url.clone(),
            self.now,
        )
    }

    pub fn user_id(&self) -> String {
        self.user.text("id")
    }

    pub fn is_admin(&self) -> bool {
        self.user.flag("is_admin")
    }

    pub fn libraries(&self) -> Vec<i64> {
        let asked: Vec<i64> = self
            .query
            .all("musicFolderId")
            .iter()
            .filter_map(|v| v.parse().ok())
            .collect();
        if asked.is_empty() {
            self.user_libraries.clone()
        } else {
            self.user_libraries
                .iter()
                .copied()
                .filter(|l| asked.contains(l))
                .collect()
        }
    }

    pub fn in_libraries(&self, column: &str) -> String {
        let chosen = self.libraries();
        let list = if chosen.is_empty() {
            "-1".to_string()
        } else {
            chosen.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
        };
        format!("{column} in ({list})")
    }

    pub fn rows(&self, sql: &str, parameters: &[Sql]) -> Result<Vec<Record>, SubsonicError> {
        Ok(records(
            &self.connection,
            sql,
            rusqlite::params_from_iter(parameters.iter()),
        )?)
    }

    pub fn song_rows(
        &self,
        filter: &str,
        parameters: &[Sql],
        order: &str,
        limit: &str,
    ) -> Result<Vec<Record>, SubsonicError> {
        self.song_rows_with("", &[], filter, parameters, order, limit)
    }

    pub fn song_rows_with(
        &self,
        join: &str,
        join_parameters: &[Sql],
        filter: &str,
        parameters: &[Sql],
        order: &str,
        limit: &str,
    ) -> Result<Vec<Record>, SubsonicError> {
        let all: Vec<Sql> = join_parameters.iter().chain(parameters).cloned().collect();
        self.rows(
            &format!(
                "select mf.* from media_file mf {join} where mf.missing = 0 and {} and ({filter}) {order} {limit}",
                self.in_libraries("mf.library_id")
            ),
            &all,
        )
    }

    pub fn song_row(&self, id: &str) -> Result<Record, SubsonicError> {
        self.song_rows("mf.id = ?", &[Sql::Text(id.into())], "", "")?
            .into_iter()
            .next()
            .ok_or_else(|| SubsonicError::not_found("Song"))
    }

    pub fn song_rows_of(&self, ids: &[String]) -> Result<Vec<Record>, SubsonicError> {
        let mut found = Vec::new();
        for chunk in ids.chunks(SONGS_AT_ONCE) {
            let parameters: Vec<Sql> = chunk.iter().map(|id| Sql::Text(id.clone())).collect();
            found.extend(self.song_rows(&format!("mf.id in ({})", marks(chunk.len())), &parameters, "", "")?);
        }
        Ok(found)
    }

    pub fn songs_of(&self, ids: &[String]) -> Result<Vec<Value>, SubsonicError> {
        let mut songs = Vec::with_capacity(ids.len());
        for some in ids.chunks(SONGS_AT_ONCE) {
            let rows = self.song_rows_of(some)?;
            songs.extend(self.songs(in_order(some, &rows))?);
        }
        Ok(songs)
    }

    pub fn album_rows(
        &self,
        filter: &str,
        parameters: &[Sql],
        order: &str,
        limit: &str,
    ) -> Result<Vec<Record>, SubsonicError> {
        self.album_rows_with("", &[], filter, parameters, order, limit)
    }

    pub fn album_rows_with(
        &self,
        join: &str,
        join_parameters: &[Sql],
        filter: &str,
        parameters: &[Sql],
        order: &str,
        limit: &str,
    ) -> Result<Vec<Record>, SubsonicError> {
        let all: Vec<Sql> = join_parameters.iter().chain(parameters).cloned().collect();
        self.rows(
            &format!(
                "select al.* from album al {join} where al.missing = 0 and {} and ({filter}) {order} {limit}",
                self.in_libraries("al.library_id")
            ),
            &all,
        )
    }

    pub fn album_row(&self, id: &str) -> Result<Record, SubsonicError> {
        self.album_rows("al.id = ?", &[Sql::Text(id.into())], "", "")?
            .into_iter()
            .next()
            .ok_or_else(|| SubsonicError::not_found("Album"))
    }

    pub fn artist_row(&self, id: &str) -> Result<Record, SubsonicError> {
        let row = self
            .rows(
                "select * from artist where id = ? and missing = 0",
                &[Sql::Text(id.into())],
            )?
            .into_iter()
            .next();
        match row {
            Some(row) if self.artist_stats(&[id.to_string()])?.contains_key(id) => Ok(row),
            _ => Err(SubsonicError::not_found("Artist")),
        }
    }

    pub fn artist_stats(&self, ids: &[String]) -> Result<HashMap<String, Map<String, Value>>, SubsonicError> {
        self.artist_stats_in(ids, None)
    }

    pub fn artist_stats_in(
        &self,
        ids: &[String],
        role: Option<&str>,
    ) -> Result<HashMap<String, Map<String, Value>>, SubsonicError> {
        let mut found: HashMap<String, Map<String, Value>> = HashMap::new();
        for chunk in ids.chunks(500) {
            let rows = self.rows(
                &format!(
                    "select artist_id, stats from library_artist where {} and artist_id in ({})",
                    self.in_libraries("library_id"),
                    marks(chunk.len())
                ),
                &chunk.iter().map(|id| Sql::Text(id.clone())).collect::<Vec<_>>(),
            )?;
            for row in rows {
                let stats: Map<String, Value> = serde_json::from_str(&row.text("stats")).unwrap_or_default();
                if role.is_some_and(|role| !stats.contains_key(role)) {
                    continue;
                }
                let merged = found.entry(row.text("artist_id")).or_default();
                for (role, counts) in stats {
                    let into = merged.entry(role).or_insert_with(|| Value::Object(Map::new()));
                    if let (Value::Object(into), Value::Object(counts)) = (into, counts) {
                        for (key, value) in counts {
                            let sum =
                                into.get(&key).and_then(Value::as_f64).unwrap_or(0.0) + value.as_f64().unwrap_or(0.0);
                            into.insert(key, serde_json::json!(sum as i64));
                        }
                    }
                }
            }
        }
        Ok(found)
    }

    pub fn artwork_hash(&self, kind: &str, id: &str) -> String {
        let key = (kind.to_string(), id.to_string());
        if let Some(found) = self.hashes.borrow().get(&key) {
            return found.clone();
        }
        let found: String = self
            .connection
            .query_row(
                "select hash from item_artwork where item_kind = ?1 and item_id = ?2 and image_type = 'primary'",
                [kind, id],
                |row| row.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .unwrap_or_default();
        self.hashes.borrow_mut().insert(key, found.clone());
        found
    }

    pub fn notes(&self, kind: &str, ids: &[String]) -> Result<HashMap<String, Record>, SubsonicError> {
        let mut found = HashMap::new();
        for chunk in ids.chunks(500) {
            let mut parameters = vec![Sql::Text(self.user_id()), Sql::Text(kind.into())];
            parameters.extend(chunk.iter().map(|id| Sql::Text(id.clone())));
            for row in self.rows(
                &format!(
                    "select * from annotation where user_id = ? and item_type = ? and item_id in ({})",
                    marks(chunk.len())
                ),
                &parameters,
            )? {
                found.insert(row.text("item_id"), row);
            }
        }
        Ok(found)
    }

    pub fn songs<'r>(&self, rows: impl IntoIterator<Item = &'r Record>) -> Result<Vec<Value>, SubsonicError> {
        let rows: Vec<&Record> = rows.into_iter().collect();
        let ids: Vec<String> = rows.iter().map(|row| row.text("id")).collect();
        let notes = self.notes("media_file", &ids)?;
        Ok(rows
            .iter()
            .map(|row| shapes::song(self, row, notes.get(&row.text("id"))))
            .collect())
    }

    pub fn albums(&self, rows: &[Record]) -> Result<Vec<Value>, SubsonicError> {
        let ids: Vec<String> = rows.iter().map(|row| row.text("id")).collect();
        let notes = self.notes("album", &ids)?;
        Ok(rows
            .iter()
            .map(|row| shapes::album(self, row, notes.get(&row.text("id"))))
            .collect())
    }

    pub fn artists(&self, rows: &[Record]) -> Result<Vec<Value>, SubsonicError> {
        self.artists_counting(rows, "albumartist", None)
    }

    pub fn artists_counting(
        &self,
        rows: &[Record],
        counting: &str,
        only: Option<&str>,
    ) -> Result<Vec<Value>, SubsonicError> {
        let ids: Vec<String> = rows.iter().map(|row| row.text("id")).collect();
        let notes = self.notes("artist", &ids)?;
        let stats = self.artist_stats_in(&ids, only)?;
        Ok(rows
            .iter()
            .map(|row| {
                let id = row.text("id");
                shapes::artist(
                    self,
                    row,
                    notes.get(&id),
                    stats.get(&id).cloned().unwrap_or_default(),
                    counting,
                )
            })
            .collect())
    }

    pub fn image_url(&self, cover: &str, size: i64) -> String {
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (key, value) in self.query.pairs() {
            if ["u", "t", "s", "p", "v", "c"].contains(&key.as_str()) {
                query.append_pair(key, value);
            }
        }
        query.append_pair("id", cover).append_pair("size", &size.to_string());
        format!("{}/rest/getCoverArt.view?{}", self.base_url, query.finish())
    }
}
