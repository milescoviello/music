//! It starts as a copy of Navidrome's database ([`copy_from`]), so every id, play, star,
//! rating, playlist, bookmark, the play queue and the users carry over as they are;
//! [`differences`] says what a copy does not hold that the source does, and a copy with any
//! is not used. Navidrome's file is only ever read, from a snapshot of it and its log.
//!
//! Every change is one transaction under one lock, on disk before it returns
//! (`synchronous = FULL`), so a change the server has answered for is kept. [`Library::backup`]
//! keeps dated copies made with SQLite's online backup.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, Params, Row};

pub const COMPARED: &[&str] = &[
    "user",
    "user_library",
    "library",
    "media_file",
    "album",
    "artist",
    "folder",
    "annotation",
    "scrobbles",
    "playlist",
    "playlist_tracks",
    "playqueue",
    "bookmark",
    "player",
    "item_artwork",
    "artwork",
    "media_file_artists",
    "album_artists",
    "library_artist",
    "tag",
    "media_file_tags",
    "library_tag",
    "transcoding",
    "property",
];
pub const BACKUPS_KEPT: usize = 14;

pub type Result<T> = std::result::Result<T, rusqlite::Error>;

pub struct Library {
    pub path: PathBuf,
    writer: Mutex<Connection>,
}

fn prepare(connection: &Connection) -> Result<()> {
    connection.busy_timeout(Duration::from_secs(30))?;
    connection.pragma_update(None, "journal_mode", "wal")?;
    connection.pragma_update(None, "synchronous", "full")?;
    Ok(())
}

impl Library {
    pub fn open(path: &Path) -> Result<Library> {
        let writer = Connection::open(path)?;
        prepare(&writer)?;
        Ok(Library {
            path: path.to_path_buf(),
            writer: Mutex::new(writer),
        })
    }

    pub fn read(&self) -> Result<Connection> {
        let connection = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        prepare(&connection)?;
        Ok(connection)
    }

    pub fn write<T, E: From<rusqlite::Error>>(
        &self,
        work: impl FnOnce(&rusqlite::Transaction) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let mut connection = self.writer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let result = work(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    pub fn backup(&self, folder: &Path, stamp: &str) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(folder)?;
        let target = folder.join(format!("library-{stamp}.db"));
        let partial = target.with_extension("db.part");
        {
            let connection = self.writer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut destination = Connection::open(&partial).map_err(std::io::Error::other)?;
            rusqlite::backup::Backup::new(&connection, &mut destination)
                .and_then(|backup| backup.run_to_completion(256, Duration::ZERO, None))
                .map_err(std::io::Error::other)?;
        }
        std::fs::rename(&partial, &target)?;
        let mut kept: Vec<PathBuf> = std::fs::read_dir(folder)?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("library-") && name.ends_with(".db"))
            })
            .collect();
        kept.sort();
        for old in kept.iter().take(kept.len().saturating_sub(BACKUPS_KEPT)) {
            std::fs::remove_file(old)?;
        }
        Ok(target)
    }
}

/// A copy of `source` and its write-ahead log, taken together into `scratch`: a reader on the
/// live file can trip over a checkpoint, and the source is never written.
fn snapshot(source: &Path, scratch: &Path) -> std::io::Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| std::io::Error::other("the database has no file name"))?;
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", source.display()));
        if from.exists() {
            std::fs::copy(&from, scratch.join(format!("{}{suffix}", name.to_string_lossy())))?;
        }
    }
    Ok(scratch.join(name))
}

pub fn copy_from(source: &Path, target: &Path, scratch: &Path) -> std::io::Result<Vec<Difference>> {
    let io = std::io::Error::other;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = PathBuf::from(format!("{}.part", target.display()));
    let _ = std::fs::remove_file(&partial);
    let origin_path = snapshot(source, scratch)?;
    let origin = Connection::open(&origin_path).map_err(io)?;
    {
        let mut destination = Connection::open(&partial).map_err(io)?;
        rusqlite::backup::Backup::new(&origin, &mut destination)
            .and_then(|backup| backup.run_to_completion(1024, Duration::ZERO, None))
            .map_err(io)?;
        destination.pragma_update(None, "journal_mode", "wal").map_err(io)?;
    }
    let found = differences(&origin, &partial).map_err(io)?;
    if !found.is_empty() {
        let _ = std::fs::remove_file(&partial);
        return Ok(found);
    }
    std::fs::rename(&partial, target)?;
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", partial.display()));
    }
    Ok(Vec::new())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub table: String,
    pub only_source: i64,
    pub only_copy: i64,
}

pub fn differences(source: &Connection, copy: &Path) -> Result<Vec<Difference>> {
    source.execute("attach database ?1 as copy", [copy.to_string_lossy()])?;
    let found = (|| {
        let mut found = Vec::new();
        for table in COMPARED {
            let present: i64 = source.query_row(
                "select count(*) from main.sqlite_master where type = 'table' and name = ?1",
                [table],
                |row| row.get(0),
            )?;
            if present == 0 {
                continue;
            }
            let count = |side: &str| -> Result<i64> {
                source.query_row(&format!("select count(*) from {side}.[{table}]"), [], |row| row.get(0))
            };
            let only = |a: &str, b: &str| -> Result<i64> {
                source.query_row(
                    &format!("select count(*) from (select * from {a}.[{table}] except select * from {b}.[{table}])"),
                    [],
                    |row| row.get(0),
                )
            };
            let (in_source, in_copy) = (count("main")?, count("copy")?);
            let (only_source, only_copy) = (only("main", "copy")?, only("copy", "main")?);
            if in_source != in_copy || only_source > 0 || only_copy > 0 {
                found.push(Difference {
                    table: table.to_string(),
                    only_source: only_source.max(in_source - in_copy),
                    only_copy: only_copy.max(in_copy - in_source),
                });
            }
        }
        Ok(found)
    })();
    source.execute("detach database copy", [])?;
    found
}

/// A row by column name: the library's tables are wide, and each answer reads some of them.
#[derive(Debug, Clone, Default)]
pub struct Record {
    columns: Vec<(String, Value)>,
}

impl Record {
    pub fn from_row(row: &Row) -> Result<Record> {
        let statement = row.as_ref();
        let mut columns = Vec::with_capacity(statement.column_count());
        for index in 0..statement.column_count() {
            columns.push((statement.column_name(index)?.to_string(), row.get::<_, Value>(index)?));
        }
        Ok(Record { columns })
    }

    pub fn value(&self, name: &str) -> &Value {
        self.columns
            .iter()
            .find(|(column, _)| column == name)
            .map(|(_, value)| value)
            .unwrap_or(&Value::Null)
    }

    pub fn text(&self, name: &str) -> String {
        match self.value(name) {
            Value::Text(text) => text.clone(),
            Value::Integer(number) => number.to_string(),
            Value::Real(number) => number.to_string(),
            _ => String::new(),
        }
    }

    pub fn opt_text(&self, name: &str) -> Option<String> {
        match self.value(name) {
            Value::Null => None,
            _ => Some(self.text(name)).filter(|text| !text.is_empty()),
        }
    }

    /// A whole number, 0 for null; a real one is cut short as Go's int conversion does.
    pub fn int(&self, name: &str) -> i64 {
        match self.value(name) {
            Value::Integer(number) => *number,
            Value::Real(number) => *number as i64,
            Value::Text(text) => text.trim().parse().unwrap_or(0),
            _ => 0,
        }
    }

    pub fn real(&self, name: &str) -> Option<f64> {
        match self.value(name) {
            Value::Integer(number) => Some(*number as f64),
            Value::Real(number) => Some(*number),
            Value::Text(text) => text.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn flag(&self, name: &str) -> bool {
        self.int(name) != 0 || self.text(name).eq_ignore_ascii_case("true")
    }
}

pub fn records(connection: &Connection, sql: &str, params: impl Params) -> Result<Vec<Record>> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(params, Record::from_row)?;
    rows.collect()
}

pub fn in_order(ids: &[String], rows: Vec<Record>) -> Vec<Record> {
    let by_id: std::collections::HashMap<String, Record> = rows.into_iter().map(|r| (r.text("id"), r)).collect();
    ids.iter().filter_map(|id| by_id.get(id).cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_come_back_in_the_order_asked_with_repeats_kept() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "create table song (id text, title text);
                 insert into song values ('s1', 'Song A'), ('s2', 'Song B'), ('s3', 'Song C');",
            )
            .unwrap();
        let rows = records(&connection, "select * from song", []).unwrap();
        let ids: Vec<String> = ["s3", "s1", "gone", "s3"].iter().map(|s| s.to_string()).collect();
        let titles: Vec<String> = in_order(&ids, rows).iter().map(|r| r.text("title")).collect();
        assert_eq!(titles, ["Song C", "Song A", "Song C"]);
    }

    fn source(dir: &Path) -> PathBuf {
        let path = dir.join("navidrome.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "pragma journal_mode = wal;
                 create table user (id text, user_name text);
                 create table annotation (user_id text, item_id text, play_count integer);
                 insert into user values ('u1', 'tester');
                 insert into annotation values ('u1', 'song-a', 3), ('u1', 'song-b', 1);",
            )
            .unwrap();
        path
    }

    #[test]
    fn a_copy_holds_every_row_and_one_that_does_not_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let from = source(dir.path());
        let target = dir.path().join("library.db");
        assert_eq!(copy_from(&from, &target, scratch.path()).unwrap(), Vec::new());
        let copied = Connection::open(&target).unwrap();
        let plays: i64 = copied
            .query_row("select sum(play_count) from annotation", [], |row| row.get(0))
            .unwrap();
        assert_eq!(plays, 4);
        copied
            .execute("delete from annotation where item_id = 'song-b'", [])
            .unwrap();
        let origin = Connection::open(&from).unwrap();
        assert_eq!(
            differences(&origin, &target).unwrap(),
            vec![Difference {
                table: "annotation".into(),
                only_source: 1,
                only_copy: 0
            }]
        );
    }

    #[test]
    fn a_change_is_kept_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("library.db")).unwrap();
        library
            .write(|t| t.execute_batch("create table annotation (item_id text, play_count integer)"))
            .unwrap();
        let failed: std::result::Result<(), rusqlite::Error> = library.write(|t| {
            t.execute("insert into annotation values ('song-a', 1)", [])?;
            t.execute("insert into no_such_table values (1)", [])?;
            Ok(())
        });
        assert!(failed.is_err());
        let count: i64 = library
            .read()
            .unwrap()
            .query_row("select count(*) from annotation", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn backups_are_dated_and_the_oldest_go() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("library.db")).unwrap();
        library
            .write(|t| t.execute_batch("create table t (x integer)"))
            .unwrap();
        let folder = dir.path().join("backups");
        for day in 1..=(BACKUPS_KEPT + 2) {
            library.backup(&folder, &format!("202601{day:02}T000000Z")).unwrap();
        }
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), BACKUPS_KEPT);
        assert_eq!(names[0], "library-20260103T000000Z.db");
    }
}
