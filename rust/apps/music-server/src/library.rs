use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::config::Config;

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: String,
    pub path: String,
    pub album_id: String,
    pub album_artist_id: String,
    pub track_artist_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub duration: f64,
    pub year: i64,
    pub plays: i64,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Located {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
}

#[derive(Default)]
pub struct Songs {
    tracks: Vec<Track>,
    places: HashMap<String, usize>,
}

impl Songs {
    pub fn new(tracks: Vec<Track>) -> Songs {
        let places = tracks
            .iter()
            .enumerate()
            .map(|(at, track)| (track.id.clone(), at))
            .collect();
        Songs { tracks, places }
    }

    pub fn get(&self, id: &str) -> Option<&Track> {
        self.tracks.get(*self.places.get(id)?)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Track> {
        self.tracks.iter()
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }
}

impl Track {
    pub fn located(&self) -> Located {
        Located {
            path: self.path.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            duration: self.duration,
        }
    }
}

/// The audio's identity, not the file's: a retag rewrites the file without touching a sample, and
/// a library-wide genre pass once threw away 17,000 analyses that way.
pub fn audio_fingerprint(suffix: &str, rate: i64, depth: i64, channels: i64, duration: f64) -> String {
    format!(
        "audio:{}:{rate}:{depth}:{channels}:{duration:.3}",
        suffix.to_lowercase()
    )
}

fn columns(connection: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    connection
        .prepare(&format!("pragma table_info({table})"))?
        .query_map([], |row| row.get(1))?
        .collect()
}

/// A reader on the live file can trip over a checkpoint, so long reads go to a copy.
pub struct Snapshot {
    pub connection: Connection,
    _folder: tempfile::TempDir,
}

impl Snapshot {
    pub fn of(source: &Path) -> Result<Snapshot, String> {
        let failed = |e: String| format!("the library's database at {}: {e}", source.display());
        let folder = tempfile::tempdir().map_err(|e| failed(e.to_string()))?;
        let name = source.file_name().ok_or_else(|| failed("no file name".into()))?;
        for suffix in ["", "-wal", "-shm"] {
            let part = PathBuf::from(format!("{}{suffix}", source.display()));
            if part.exists() {
                let target = folder.path().join(format!("{}{suffix}", name.to_string_lossy()));
                std::fs::copy(&part, target).map_err(|e| failed(e.to_string()))?;
            }
        }
        let connection = Connection::open_with_flags(folder.path().join(name), OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|e| failed(e.to_string()))?;
        Ok(Snapshot {
            connection,
            _folder: folder,
        })
    }
}

pub fn live(source: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    connection.busy_timeout(std::time::Duration::from_secs(10))?;
    Ok(connection)
}

fn joined(root: &str, relative: &str) -> String {
    if root.is_empty() {
        relative.to_string()
    } else {
        format!("{}/{relative}", root.trim_end_matches('/'))
    }
}

pub fn read(connection: &Connection, config: &Config) -> rusqlite::Result<Vec<Track>> {
    let present = columns(connection, "media_file")?;
    let has = |name: &str| present.contains(name);
    let has_libraries = has("library_id") && !columns(connection, "library")?.is_empty();
    let column = |name: &str| {
        if has(name) {
            format!("mf.{name}")
        } else {
            "null".to_string()
        }
    };
    let (root, join) = if has_libraries {
        ("l.path", "join library l on l.id = mf.library_id")
    } else {
        ("''", "")
    };
    let album_artist = if has("album_artist_id") {
        "album_artist_id"
    } else {
        "artist_id"
    };
    let here = if has("missing") { "where mf.missing = 0" } else { "" };

    let mut plays: HashMap<String, i64> = HashMap::new();
    if !columns(connection, "annotation")?.is_empty() {
        let mut statement = connection.prepare(
            "select item_id, sum(play_count) from annotation where item_type = 'media_file' group by item_id",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            plays.insert(row.get(0)?, row.get::<_, Option<i64>>(1)?.unwrap_or(0));
        }
    }

    let mut statement = connection.prepare(&format!(
        "select mf.id, {root}, mf.path, mf.album_id, mf.{album_artist}, mf.artist_id, mf.title, mf.artist, mf.album, \
         mf.duration, mf.year, {}, {}, {}, {}, {} from media_file mf {join} {here}",
        column("suffix"),
        column("sample_rate"),
        column("bit_depth"),
        column("channels"),
        column("album_artist"),
    ))?;
    let mut rows = statement.query([])?;
    let mut tracks = Vec::new();
    while let Some(row) = rows.next()? {
        let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
        let whole = |at: usize| row.get::<_, Option<i64>>(at).map(Option::unwrap_or_default);
        let Some(path) = config.local_path(&joined(&text(1)?, &text(2)?)) else {
            continue;
        };
        let id = text(0)?;
        let duration = row.get::<_, Option<f64>>(9)?.unwrap_or(0.0);
        let track_artist_id = text(5)?;
        let album_artist_id = Some(text(4)?).filter(|id| !id.is_empty());
        tracks.push(Track {
            path,
            album_id: text(3)?,
            album_artist_id: album_artist_id.unwrap_or_else(|| track_artist_id.clone()),
            track_artist_id,
            title: text(6)?,
            artist: text(7)?,
            album: text(8)?,
            album_artist: text(15)?,
            duration,
            year: whole(10)?,
            plays: plays.get(&id).copied().unwrap_or(0),
            fingerprint: audio_fingerprint(&text(11)?, whole(12)?, whole(13)?, whole(14)?, duration),
            id,
        });
    }
    Ok(tracks)
}

pub fn locate(config: &Config, id: &str) -> Result<Option<Located>, String> {
    let snapshot = Snapshot::of(&config.library_db)?;
    located(&snapshot.connection, config, id).map_err(|e| e.to_string())
}

fn located(connection: &Connection, config: &Config, id: &str) -> rusqlite::Result<Option<Located>> {
    let present = columns(connection, "media_file")?;
    let has_libraries = present.contains("library_id") && !columns(connection, "library")?.is_empty();
    let (root, join) = if has_libraries {
        ("l.path", "join library l on l.id = mf.library_id")
    } else {
        ("''", "")
    };
    let here = if present.contains("missing") {
        "and mf.missing = 0"
    } else {
        ""
    };
    let found = connection
        .query_row(
            &format!(
                "select {root}, mf.path, mf.title, mf.artist, mf.album, mf.duration \
                 from media_file mf {join} where mf.id = ?1 {here}"
            ),
            [id],
            |row| {
                let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
                Ok(Located {
                    path: joined(&text(0)?, &text(1)?),
                    title: text(2)?,
                    artist: text(3)?,
                    album: text(4)?,
                    duration: row.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
                })
            },
        )
        .optional()?;
    Ok(found.and_then(|found| {
        let path = config.local_path(&found.path)?;
        Some(Located { path, ..found })
    }))
}
