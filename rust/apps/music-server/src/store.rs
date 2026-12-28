use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, Params, Row, params, params_from_iter};

use crate::config::ANALYSIS_VERSION;
use crate::index::stored_levels;
use crate::library::Track;
use crate::times::now;

const SCHEMA: &str = "
create table if not exists tracks (
    id text primary key,
    path text not null,
    album_id text not null default '',
    artist_id text not null default '',
    track_artist_id text not null default '',
    title text not null default '',
    artist text not null default '',
    album text not null default '',
    duration real not null default 0,
    year integer not null default 0,
    plays integer not null default 0,
    fingerprint text not null default '',
    vector blob,
    levels blob,
    loudness real,
    lra real,
    analysed_at real,
    version integer,
    error text
);
create table if not exists same_recording (
    id text primary key,
    grp integer not null
);
create index if not exists tracks_state on tracks (analysed_at, error, loudness);
";

const ADDED_COLUMNS: [(&str, &str); 13] = [
    ("bpm", "real"),
    ("beat_confidence", "real"),
    ("beats", "blob"),
    ("key", "text"),
    ("scale", "text"),
    ("key_strength", "real"),
    ("analysis", "blob"),
    ("heard", "real"),
    ("voice", "real"),
    ("instrumental", "integer"),
    ("print", "blob"),
    ("bandwidth", "text"),
    ("end_beats", "text"),
];

const COUNTS: &str = "select count(*), count(analysed_at), count(error) from tracks";
const LOUDNESS_AVERAGE: &str =
    "select avg(loudness) from tracks where loudness is not null and analysed_at is not null";

pub type Result<T> = rusqlite::Result<T>;

pub struct Store {
    connection: Mutex<Connection>,
    /// A walk of the whole table takes seconds once the file has left memory: what the apps wait for is read here.
    quick: Mutex<Connection>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Counts {
    pub tracks: i64,
    pub analysed: i64,
    pub failed: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Synced {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

pub struct Job {
    pub id: String,
    pub path: String,
    pub duration: f64,
}

pub struct IndexRow {
    pub id: String,
    pub album_id: String,
    pub artist_id: String,
    pub track_artist_id: String,
    pub title: String,
    pub artist: String,
    pub plays: i64,
    pub vector: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct Features {
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub scale: Option<String>,
    pub loudness: Option<f64>,
    pub confidence: Option<f64>,
}

pub struct Rhythm {
    pub bpm: Option<f64>,
    pub confidence: Option<f64>,
    pub beats: Option<Vec<u8>>,
    pub key: Option<String>,
    pub scale: Option<String>,
    pub key_strength: Option<f64>,
    pub duration: Option<f64>,
    pub loudness: Option<f64>,
    pub end_beats: Option<String>,
}

#[derive(Default)]
pub struct Analysed {
    pub vector: Option<Vec<u8>>,
    pub levels: Option<Vec<u8>>,
    pub loudness: Option<f64>,
    pub range: Option<f64>,
    pub heard: Option<f64>,
    pub bpm: Option<f64>,
    pub confidence: Option<f64>,
    pub beats: Option<Vec<u8>>,
    pub key: Option<String>,
    pub scale: Option<String>,
    pub key_strength: Option<f64>,
    pub document: Option<Vec<u8>>,
    pub voice: Option<f64>,
    pub instrumental: Option<i64>,
    pub print: Option<Vec<u8>>,
    pub bandwidth: Option<String>,
}

pub struct Copy {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub path: String,
}

pub struct CutShort {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub path: String,
    pub listed: f64,
    pub heard: f64,
}

fn metadata(track: &Track) -> [Sql; 11] {
    let text = |value: &str| Sql::Text(value.to_string());
    [
        text(&track.path),
        text(&track.album_id),
        text(&track.album_artist_id),
        text(&track.track_artist_id),
        text(&track.title),
        text(&track.artist),
        text(&track.album),
        Sql::Real(track.duration),
        Sql::Integer(track.year),
        Sql::Integer(track.plays),
        text(&track.fingerprint),
    ]
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(30))?;
        connection.pragma_update(None, "journal_mode", "wal")?;
        connection.execute_batch(SCHEMA)?;
        let existing: HashSet<String> = connection
            .prepare("pragma table_info(tracks)")?
            .query_map([], |row| row.get(1))?
            .collect::<Result<_>>()?;
        for (name, kind) in ADDED_COLUMNS {
            if !existing.contains(name) {
                connection.execute(&format!("alter table tracks add column {name} {kind}"), [])?;
            }
        }
        let quick = Connection::open(path)?;
        quick.busy_timeout(Duration::from_secs(30))?;
        quick.pragma_update(None, "query_only", true)?;
        Ok(Store {
            connection: Mutex::new(connection),
            quick: Mutex::new(quick),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn quick(&self) -> MutexGuard<'_, Connection> {
        self.quick.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn rows<T>(&self, sql: &str, parameters: impl Params, read: impl FnMut(&Row) -> Result<T>) -> Result<Vec<T>> {
        self.lock().prepare_cached(sql)?.query_map(parameters, read)?.collect()
    }

    fn column<T: rusqlite::types::FromSql>(&self, column: &str, id: &str) -> Result<Option<T>> {
        let found = self
            .quick()
            .query_row(&format!("select {column} from tracks where id = ?1"), [id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(found.flatten())
    }

    fn update_all(&self, sql: &str, rows: impl IntoIterator<Item = impl Params>) -> Result<()> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        {
            let mut statement = transaction.prepare(sql)?;
            for row in rows {
                statement.execute(row)?;
            }
        }
        transaction.commit()
    }

    /// Only the rows that changed are written: SQLite rewrites a whole row, its analysis of a
    /// hundred kilobytes with it, for any column.
    pub fn sync(&self, tracks: &[Track]) -> Result<Synced> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        let known: HashMap<String, Vec<Sql>> = transaction
            .prepare(
                "select id, path, album_id, artist_id, track_artist_id, title, artist, album, duration, year, plays, \
                 fingerprint from tracks",
            )?
            .query_map([], |row| {
                let values = (1..12).map(|at| row.get(at)).collect::<Result<_>>()?;
                Ok((row.get(0)?, values))
            })?
            .collect::<Result<_>>()?;
        let mut done = Synced::default();
        let mut seen: HashSet<&str> = HashSet::with_capacity(tracks.len());
        for track in tracks {
            seen.insert(&track.id);
            let values = metadata(track);
            let Some(before) = known.get(&track.id) else {
                done.added += 1;
                transaction
                    .prepare_cached(
                        "insert into tracks (path, album_id, artist_id, track_artist_id, title, artist, album, \
                         duration, year, plays, fingerprint, id) values (?,?,?,?,?,?,?,?,?,?,?,?)",
                    )?
                    .execute(params_from_iter(
                        values.into_iter().chain([Sql::Text(track.id.clone())]),
                    ))?;
                continue;
            };
            if before[..] == values {
                continue;
            }
            let was = match &before[10] {
                Sql::Text(was) => was.as_str(),
                _ => "",
            };
            // A fingerprint from before they described the audio says nothing about it.
            let new_audio = was.starts_with("audio:") && was != track.fingerprint;
            let reset = if new_audio {
                done.changed += 1;
                ", vector = null, levels = null, analysed_at = null, error = null, end_beats = null"
            } else {
                ""
            };
            transaction
                .prepare_cached(&format!(
                    "update tracks set path=?, album_id=?, artist_id=?, track_artist_id=?, title=?, artist=?, \
                     album=?, duration=?, year=?, plays=?, fingerprint=? {reset} where id=?"
                ))?
                .execute(params_from_iter(
                    values.into_iter().chain([Sql::Text(track.id.clone())]),
                ))?;
        }
        for id in known.keys().filter(|id| !seen.contains(id.as_str())) {
            transaction
                .prepare_cached("delete from tracks where id = ?1")?
                .execute([id])?;
            done.removed += 1;
        }
        transaction.commit()?;
        Ok(done)
    }

    pub fn pending(&self) -> Result<Vec<Job>> {
        self.rows(
            "select id, path, duration from tracks where (analysed_at is null and error is null) \
             or coalesce(version, 0) < ?1 order by album_id, id",
            [ANALYSIS_VERSION],
            |row| {
                Ok(Job {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    duration: row.get(2)?,
                })
            },
        )
    }

    /// Version 0 is older than any analysis, so `pending` takes these up while the old vector,
    /// beats and key go on being served; only the levels were wrong.
    pub fn requeue_unreadable_levels(&self) -> Result<usize> {
        let broken: Vec<String> = self
            .rows("select id, levels from tracks where levels is not null", [], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })?
            .into_iter()
            .filter(|(_, levels)| stored_levels(levels).is_none())
            .map(|(id, _)| id)
            .collect();
        self.update_all(
            "update tracks set version = 0 where id = ?1",
            broken.iter().map(|id| [id]),
        )?;
        Ok(broken.len())
    }

    pub fn save_error(&self, id: &str, error: &str) -> Result<()> {
        self.lock().execute(
            "update tracks set error = ?1, analysed_at = null, version = ?2 where id = ?3",
            params![error, ANALYSIS_VERSION, id],
        )?;
        Ok(())
    }

    pub fn save(&self, id: &str, found: &Analysed) -> Result<()> {
        self.lock()
            .prepare_cached(
                "update tracks set vector=?1, levels=?2, loudness=?3, lra=?4, heard=?5, analysed_at=?6, version=?7, \
                 error=null, bpm=?8, beat_confidence=?9, beats=?10, key=?11, scale=?12, key_strength=?13, \
                 analysis=?14, voice=?15, instrumental=?16, print=?17, bandwidth=?18 where id=?19",
            )?
            .execute(params![
                found.vector,
                found.levels,
                found.loudness,
                found.range,
                found.heard,
                now(),
                ANALYSIS_VERSION,
                found.bpm,
                found.confidence,
                found.beats,
                found.key,
                found.scale,
                found.key_strength,
                found.document,
                found.voice,
                found.instrumental,
                found.print,
                found.bandwidth,
                id
            ])?;
        Ok(())
    }

    pub fn counts(&self) -> Result<Counts> {
        self.quick().query_row(COUNTS, [], |row| {
            Ok(Counts {
                tracks: row.get(0)?,
                analysed: row.get(1)?,
                failed: row.get(2)?,
            })
        })
    }

    pub fn vectors_by_path(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let query = "select path, vector from tracks where vector is not null";
        self.rows(query, [], |row| Ok((row.get(0)?, row.get(1)?)))
    }

    pub fn index_rows(&self) -> Result<Vec<IndexRow>> {
        self.rows(
            "select id, album_id, artist_id, track_artist_id, title, artist, plays, vector from tracks \
             where vector is not null",
            [],
            |row| {
                Ok(IndexRow {
                    id: row.get(0)?,
                    album_id: row.get(1)?,
                    artist_id: row.get(2)?,
                    track_artist_id: row.get(3)?,
                    title: row.get(4)?,
                    artist: row.get(5)?,
                    plays: row.get(6)?,
                    vector: row.get(7)?,
                })
            },
        )
    }

    pub fn rhythm(&self, id: &str) -> Result<Option<Rhythm>> {
        self.quick()
            .query_row(
                "select bpm, beat_confidence, beats, key, scale, key_strength, coalesce(heard, duration), loudness, \
                 end_beats from tracks where id = ?1 and analysed_at is not null",
                [id],
                |row| {
                    Ok(Rhythm {
                        bpm: row.get(0)?,
                        confidence: row.get(1)?,
                        beats: row.get(2)?,
                        key: row.get(3)?,
                        scale: row.get(4)?,
                        key_strength: row.get(5)?,
                        duration: row.get(6)?,
                        loudness: row.get(7)?,
                        end_beats: row.get(8)?,
                    })
                },
            )
            .optional()
    }

    pub fn instrumental(&self) -> Result<(Vec<String>, i64)> {
        let ids = self.rows("select id from tracks where instrumental = 1 order by id", [], |row| {
            row.get(0)
        })?;
        let known = self
            .lock()
            .query_row("select count(*) from tracks where instrumental in (0, 1)", [], |row| {
                row.get(0)
            })?;
        Ok((ids, known))
    }

    fn documents_without(&self, column: &str, limit: usize) -> Result<Vec<(String, Vec<u8>)>> {
        self.rows(
            &format!("select id, analysis from tracks where analysis is not null and {column} is null limit ?1"),
            [limit as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    pub fn voices_missing(&self, limit: usize) -> Result<Vec<(String, Vec<u8>)>> {
        self.documents_without("instrumental", limit)
    }

    pub fn set_voices(&self, rows: &[(String, Option<f64>, i64)]) -> Result<()> {
        self.update_all(
            "update tracks set voice = ?1, instrumental = ?2 where id = ?3",
            rows.iter().map(|(id, voice, instrumental)| (voice, instrumental, id)),
        )
    }

    pub fn prints_missing(&self, limit: usize) -> Result<Vec<(String, Vec<u8>)>> {
        self.documents_without("print", limit)
    }

    pub fn set_prints(&self, rows: &[(String, Vec<u8>)]) -> Result<()> {
        self.update_all(
            "update tracks set print = ?1 where id = ?2",
            rows.iter().map(|(id, print)| (print, id)),
        )
    }

    /// A library's fingerprints are hundreds of megabytes, so they are read a few at a time.
    pub fn prints_after(&self, id: &str, limit: usize) -> Result<Vec<(String, f64, Vec<u8>)>> {
        self.rows(
            "select id, coalesce(heard, duration), print from tracks where id > ?1 and length(print) > 0 \
             order by id limit ?2",
            params![id, limit as i64],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
    }

    pub fn loudness_average(&self) -> Result<Option<f64>> {
        self.quick().query_row(LOUDNESS_AVERAGE, [], |row| row.get(0))
    }

    pub fn path(&self, id: &str) -> Result<Option<String>> {
        self.column("path", id)
    }

    pub fn copies(&self, id: &str) -> Result<Vec<Copy>> {
        self.rows(
            "select t.id, t.title, t.artist, t.album, t.path from same_recording a \
             join same_recording b on b.grp = a.grp join tracks t on t.id = b.id \
             where a.id = ?1 and b.id != a.id order by t.album, t.id",
            [id],
            |row| {
                Ok(Copy {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    artist: row.get(2)?,
                    album: row.get(3)?,
                    path: row.get(4)?,
                })
            },
        )
    }

    pub fn set_same_recordings(&self, groups: &[Vec<String>]) -> Result<()> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        transaction.execute("delete from same_recording", [])?;
        for (number, group) in groups.iter().enumerate() {
            for id in group {
                transaction
                    .prepare_cached("insert into same_recording (id, grp) values (?1, ?2)")?
                    .execute(params![id, number as i64])?;
            }
        }
        transaction.commit()
    }

    pub fn same_recordings(&self) -> Result<Vec<Vec<(String, String, String)>>> {
        let rows: Vec<(i64, String, String, String)> = self.rows(
            "select s.grp, t.id, t.title, t.artist from same_recording s join tracks t on t.id = s.id \
             order by s.grp, t.id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        Ok(rows
            .chunk_by(|a, b| a.0 == b.0)
            .filter(|group| group.len() > 1)
            .map(|group| {
                group
                    .iter()
                    .map(|(_, id, title, artist)| (id.clone(), title.clone(), artist.clone()))
                    .collect()
            })
            .collect())
    }

    pub fn cut_short(&self) -> Result<Vec<CutShort>> {
        self.rows(
            "select id, title, artist, album, path, duration, heard from tracks \
             where heard is not null and duration - heard > max(5, duration * 0.05) order by artist, album, title",
            [],
            |row| {
                Ok(CutShort {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    artist: row.get(2)?,
                    album: row.get(3)?,
                    path: row.get(4)?,
                    listed: row.get(5)?,
                    heard: row.get(6)?,
                })
            },
        )
    }

    pub fn features(&self, ids: &[String]) -> Result<HashMap<String, Features>> {
        let mut found = HashMap::with_capacity(ids.len());
        let connection = self.lock();
        for chunk in ids.chunks(900) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut statement = connection.prepare(&format!(
                "select id, bpm, key, scale, loudness, beat_confidence from tracks \
                 where analysed_at is not null and id in ({marks})"
            ))?;
            let mut rows = statement.query(params_from_iter(chunk))?;
            while let Some(row) = rows.next()? {
                found.insert(
                    row.get(0)?,
                    Features {
                        bpm: row.get(1)?,
                        key: row.get(2)?,
                        scale: row.get(3)?,
                        loudness: row.get(4)?,
                        confidence: row.get(5)?,
                    },
                );
            }
        }
        Ok(found)
    }

    pub fn bandwidth_missing(&self, limit: usize) -> Result<Vec<(String, String)>> {
        self.rows(
            "select id, path from tracks where analysis is not null and bandwidth is null order by id limit ?1",
            [limit as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    pub fn set_bandwidth(&self, rows: &[(String, String)]) -> Result<()> {
        self.update_all(
            "update tracks set bandwidth = ?2 where id = ?1",
            rows.iter().map(|(id, check)| (id, check)),
        )
    }

    pub fn bandwidth(&self, id: &str) -> Result<Option<String>> {
        self.column("bandwidth", id)
    }

    pub fn end_beats_missing(&self, limit: usize) -> Result<Vec<(String, String)>> {
        self.rows(
            "select id, path from tracks where analysed_at is not null and end_beats is null \
             order by plays desc, id limit ?1",
            [limit as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    pub fn set_end_beats(&self, rows: &[(String, String)]) -> Result<()> {
        self.update_all(
            "update tracks set end_beats = ?2 where id = ?1",
            rows.iter().map(|(id, found)| (id, found)),
        )
    }

    pub fn document(&self, id: &str) -> Result<Option<Vec<u8>>> {
        self.column("analysis", id)
    }

    pub fn levels(&self, id: &str) -> Result<Option<Vec<u8>>> {
        self.column("levels", id)
    }
}

#[cfg(test)]
mod tests;
