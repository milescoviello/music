use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::{Found, Link};
use crate::fetch::Failed;
use crate::reply::Refused;
use crate::times::now;

const HOUR: f64 = 3600.0;
const DAY: f64 = 24.0 * HOUR;

const FOUND: i64 = 1;
const NOTHING: i64 = 0;
const FAILED: i64 = -1;

pub struct Summary {
    pub text: String,
    pub basis: String,
    pub links: Vec<Link>,
    pub is_all_there_is: bool,
}

/// What Genius and Wikipedia had: kept half a year, "nothing" a month, and a failure an hour.
pub struct LookedUp {
    path: PathBuf,
    is_by_kind: bool,
    fetching: Mutex<()>,
}

struct Row {
    at: f64,
    state: i64,
    found: Found,
}

fn read(data: Option<String>) -> Found {
    data.and_then(|data| serde_json::from_str(&data).ok())
        .unwrap_or_default()
}

fn has_something(found: &Found) -> bool {
    let has = |name: &str| {
        found
            .get(name)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    };
    has("sections") || has("notes")
}

impl LookedUp {
    pub fn songs(path: PathBuf) -> rusqlite::Result<LookedUp> {
        LookedUp::open(
            path,
            false,
            "create table if not exists about (id text primary key, at real not null, found integer not null, data text)",
        )
    }

    pub fn records(path: PathBuf) -> rusqlite::Result<LookedUp> {
        LookedUp::open(
            path,
            true,
            "create table if not exists about (kind text not null, id text not null, at real not null,
                found integer not null, data text, primary key (kind, id))",
        )
    }

    fn open(path: PathBuf, is_by_kind: bool, schema: &str) -> rusqlite::Result<LookedUp> {
        let looked_up = LookedUp {
            path,
            is_by_kind,
            fetching: Mutex::default(),
        };
        looked_up.connection()?.execute_batch(schema)?;
        Ok(looked_up)
    }

    fn connection(&self) -> rusqlite::Result<Connection> {
        let connection = Connection::open(&self.path)?;
        connection.busy_timeout(Duration::from_secs(10))?;
        Ok(connection)
    }

    fn row(&self, kind: &str, id: &str) -> rusqlite::Result<Option<Row>> {
        let kind_is = if self.is_by_kind { "kind = ?1" } else { "?1 is not null" };
        self.connection()?
            .query_row(
                &format!("select at, found, data from about where {kind_is} and id = ?2"),
                [kind, id],
                |row| {
                    Ok(Row {
                        at: row.get(0)?,
                        state: row.get(1)?,
                        found: read(row.get(2)?),
                    })
                },
            )
            .optional()
    }

    pub fn stored(&self, kind: &str, id: &str) -> Result<Option<Found>, Refused> {
        Ok(self.row(kind, id)?.map(|row| row.found))
    }

    fn keep(&self, kind: &str, id: &str, state: i64, found: &Found) -> rusqlite::Result<()> {
        let kind_column = if self.is_by_kind { ("kind, ", "?1, ") } else { ("", "") };
        self.connection()?.execute(
            &format!(
                "insert or replace into about ({}id, at, found, data) values ({}?2, ?3, ?4, ?5)",
                kind_column.0, kind_column.1
            ),
            params![kind, id, now(), state, json!(found).to_string()],
        )?;
        Ok(())
    }

    pub fn found(
        &self,
        kind: &str,
        id: &str,
        refresh: bool,
        fetch: impl FnOnce() -> Result<Found, Failed>,
    ) -> Result<Found, Refused> {
        let row = self.row(kind, id)?;
        if let Some(row) = row.as_ref().filter(|_| !refresh) {
            let kept_for = match row.state {
                FOUND => 180.0 * DAY,
                NOTHING => 30.0 * DAY,
                _ => HOUR,
            };
            if now() - row.at < kept_for {
                return Ok(row.found.clone());
            }
        }
        let _one_at_a_time = self.fetching.lock().unwrap_or_else(|p| p.into_inner());
        let (state, found) = match fetch() {
            Ok(found) => (if has_something(&found) { FOUND } else { NOTHING }, found),
            Err(failed) => {
                eprintln!("music-server: about {kind} {id}: {}", failed.message);
                if let Some(row) = row.filter(|row| has_something(&row.found)) {
                    return Ok(row.found);
                }
                let nothing = json!({"sections": [], "notes": [], "links": [], "unavailable": true});
                let mut nothing = nothing.as_object().cloned().unwrap_or_default();
                if self.is_by_kind {
                    nothing.remove("notes");
                }
                (FAILED, nothing)
            }
        };
        self.keep(kind, id, state, &found)?;
        Ok(found)
    }
}

pub fn summary(folder: &std::path::Path, id: &str) -> Option<Summary> {
    if id.is_empty() || id.contains('/') || id.starts_with('.') {
        return None;
    }
    let text = std::fs::read(folder.join(format!("{id}.json"))).ok()?;
    let stored: Value = serde_json::from_slice(&text).ok()?;
    let text = stored["text"].as_str().map(str::trim).filter(|text| !text.is_empty())?;
    let links = stored["links"].as_array().into_iter().flatten().filter_map(|link| {
        let (name, url) = (link["name"].as_str()?, link["url"].as_str()?);
        (!name.is_empty() && url.starts_with("http")).then(|| Link {
            name: name.into(),
            url: Some(url.into()),
        })
    });
    Some(Summary {
        text: text.into(),
        basis: stored["basis"].as_str().unwrap_or("").into(),
        links: links.collect(),
        is_all_there_is: stored["sources"] == "own",
    })
}
