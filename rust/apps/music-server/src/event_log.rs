use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::reply::Refused;

pub const BATCH: usize = 5000;
const NAME_LETTERS: usize = 64;

const SCHEMA: &str = "
create table if not exists events (
    seq integer primary key autoincrement,
    id text unique not null,
    device text not null,
    kind text not null,
    at real not null,
    body text not null);
create index if not exists events_device on events(device, seq);
";

pub struct EventLog {
    kinds: &'static [&'static str],
    most_bytes: usize,
    connection: Mutex<Connection>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Added {
    pub added: usize,
    pub seq: i64,
}

#[derive(Debug, Serialize)]
pub struct Since {
    pub events: Vec<Value>,
    pub seq: i64,
}

#[derive(Deserialize)]
struct Head {
    kind: String,
    id: String,
    at: f64,
}

fn is_short(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= NAME_LETTERS
}

impl EventLog {
    pub fn plays(path: &Path) -> rusqlite::Result<EventLog> {
        EventLog::open(path, &["play", "skip"], 4096)
    }

    pub fn opinions(path: &Path) -> rusqlite::Result<EventLog> {
        EventLog::open(path, &["score", "note", "pick", "unpick"], 32 * 1024)
    }

    fn open(path: &Path, kinds: &'static [&'static str], most_bytes: usize) -> rusqlite::Result<EventLog> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch(SCHEMA)?;
        Ok(EventLog {
            kinds,
            most_bytes,
            connection: Mutex::new(connection),
        })
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn head(&self, event: &RawValue) -> Result<Head, Refused> {
        let head: Option<Head> = serde_json::from_str(event.get()).ok();
        head.filter(|head| self.kinds.contains(&head.kind.as_str()) && is_short(&head.id))
            .ok_or_else(|| {
                let kinds = self.kinds.join(" or ");
                Refused::new(400, format!("each event needs a kind ({kinds}), an id and a time"))
            })
    }

    pub fn add(&self, device: &str, events: &[Box<RawValue>]) -> Result<Added, Refused> {
        if !is_short(device) {
            return Err(Refused::new(400, "device must be a short string"));
        }
        if events.len() > BATCH {
            return Err(Refused::new(400, format!("events must be a list of at most {BATCH}")));
        }
        let heads: Vec<Head> = events
            .iter()
            .map(|event| self.head(event))
            .collect::<Result<_, Refused>>()?;
        if events.iter().any(|event| event.get().len() > self.most_bytes) {
            return Err(Refused::new(400, "an event is too big"));
        }
        let mut connection = self.connection();
        let writing = connection.transaction()?;
        let mut added = 0;
        {
            let mut statement = writing
                .prepare_cached("insert or ignore into events (id, device, kind, at, body) values (?, ?, ?, ?, ?)")?;
            for (head, event) in heads.iter().zip(events) {
                added += statement.execute(params![head.id, device, head.kind, head.at, event.get()])?;
            }
        }
        writing.commit()?;
        Ok(Added {
            added,
            seq: latest(&connection)?,
        })
    }

    pub fn is_scored(&self, item: &str) -> rusqlite::Result<bool> {
        let query = "select json_extract(body, '$.score') is not null from events
             where kind = 'score' and json_extract(body, '$.item.id') = ? order by at desc, id desc limit 1";
        let scored = self
            .connection()
            .query_row(query, [item], |row| row.get(0))
            .optional()?;
        Ok(scored.unwrap_or(false))
    }

    pub fn since(&self, seq: i64, device: &str, limit: usize) -> Result<Since, Refused> {
        let connection = self.connection();
        let rows: Vec<(i64, String)> = connection
            .prepare_cached("select seq, body from events where seq > ? and device != ? order by seq limit ?")?
            .query_map(params![seq, device, limit as i64], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let through = match rows.last() {
            Some((last, _)) if rows.len() == limit => *last,
            _ => latest(&connection)?,
        };
        drop(connection);
        let events = rows
            .into_iter()
            .map(|(number, body)| {
                let mut event: Map<String, Value> =
                    serde_json::from_str(&body).map_err(|e| Refused::new(500, format!("event {number}: {e}")))?;
                event.insert("seq".into(), number.into());
                Ok(Value::Object(event))
            })
            .collect::<Result<_, Refused>>()?;
        Ok(Since { events, seq: through })
    }
}

fn latest(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row("select coalesce(max(seq), 0) from events", [], |row| row.get(0))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn raw(events: &[Value]) -> Vec<Box<RawValue>> {
        events
            .iter()
            .map(|event| serde_json::value::to_raw_value(event).unwrap())
            .collect()
    }

    fn event(id: &str) -> Value {
        json!({"id": id, "kind": "play", "at": 1.0, "songID": "s", "title": "T", "artist": "A"})
    }

    fn ids(since: &Since) -> Vec<&str> {
        since.events.iter().filter_map(|event| event["id"].as_str()).collect()
    }

    fn log(open: fn(&Path) -> rusqlite::Result<EventLog>) -> EventLog {
        open(Path::new(":memory:")).unwrap()
    }

    #[test]
    fn a_device_reads_the_others_and_not_its_own() {
        let log = log(EventLog::plays);
        log.add("phone", &raw(&[event("p1"), event("p2")])).unwrap();
        log.add("desktop", &raw(&[event("d1")])).unwrap();
        let phone = log.since(0, "phone", BATCH).unwrap();
        assert_eq!((ids(&phone), phone.events[0]["seq"].clone()), (vec!["d1"], json!(3)));
        assert_eq!(ids(&log.since(0, "desktop", BATCH).unwrap()), ["p1", "p2"]);
        assert!(log.since(phone.seq, "phone", BATCH).unwrap().events.is_empty());
    }

    #[test]
    fn sending_twice_is_harmless() {
        let log = log(EventLog::plays);
        log.add("phone", &raw(&[event("p1")])).unwrap();
        let again = log.add("phone", &raw(&[event("p1"), event("p2")])).unwrap();
        assert_eq!(again.added, 1);
        assert_eq!(ids(&log.since(0, "desktop", BATCH).unwrap()), ["p1", "p2"]);
    }

    #[test]
    fn a_long_read_is_paged() {
        let log = log(EventLog::plays);
        let events: Vec<Value> = (0..10).map(|n| event(&format!("p{n}"))).collect();
        log.add("phone", &raw(&events)).unwrap();
        let first = log.since(0, "desktop", 4).unwrap();
        assert_eq!((first.events.len(), first.seq), (4, 4));
        assert_eq!(log.since(first.seq, "desktop", 100).unwrap().events.len(), 6);
    }

    #[test]
    fn nonsense_is_refused_and_nothing_of_it_kept() {
        let log = log(EventLog::plays);
        let refused = |device: &str, events: &[Value]| log.add(device, &raw(events)).unwrap_err().message;
        assert!(
            refused("phone", &[event("ok"), json!({"id": "x", "kind": "dance", "at": 1})]).contains("play or skip")
        );
        assert!(refused("phone", &[json!({"id": "x", "kind": "play", "at": "noon"})]).contains("a time"));
        assert!(refused("phone", &[json!("x")]).contains("a kind"));
        assert!(refused("", &[event("p1")]).contains("device"));
        assert!(log.since(0, "", BATCH).unwrap().events.is_empty());
    }

    #[test]
    fn a_score_stands_until_it_is_taken_back() {
        let log = log(EventLog::opinions);
        let score = |id: &str, at: f64, score: Value| json!({"id": id, "kind": "score", "at": at, "item": {"id": "s1"}, "score": score});
        assert!(!log.is_scored("s1").unwrap());
        log.add("phone", &raw(&[score("e1", 1.0, json!(8))])).unwrap();
        assert!(log.is_scored("s1").unwrap() && !log.is_scored("s2").unwrap());
        log.add("phone", &raw(&[score("e2", 2.0, Value::Null)])).unwrap();
        assert!(!log.is_scored("s1").unwrap());
    }

    #[test]
    fn opinions_have_kinds_of_their_own_and_room_for_a_long_note() {
        let log = log(EventLog::opinions);
        let note = |id: &str, letters: usize| json!({"id": id, "kind": "note", "at": 1.0, "text": "x".repeat(letters)});
        assert_eq!(log.add("phone", &raw(&[note("n1", 20_000)])).unwrap().added, 1);
        assert_eq!(
            log.add("phone", &raw(&[note("n2", 40_000)])).unwrap_err().message,
            "an event is too big"
        );
        assert_eq!(log.add("phone", &raw(&[event("p1")])).unwrap_err().status, 400);
    }
}
