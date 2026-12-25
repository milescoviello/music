use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};

use super::picking::Video;
use crate::times::now;

const SCHEMA: &str = "
create table if not exists picks (key text primary key, video_id text, title text, channel text, duration real,
    manual integer not null default 0, offset real not null default 0, at real not null)";
const FOUND_FOR: f64 = 90.0 * 86_400.0;
/// Looked for again sooner, as a video can appear later.
const NOTHING_FOR: f64 = 7.0 * 86_400.0;
/// Picks from before YouTube Music was asked first took lyric videos and album tracks over a still
/// picture, so they are made again.
const FIRST_GOOD: f64 = 1_794_379_723.0;

pub struct Picks(Mutex<Connection>);

#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub video: Option<Video>,
    pub is_by_hand: bool,
    pub offset: f64,
    at: f64,
}

impl Pick {
    pub fn is_fresh(&self) -> bool {
        let kept_for = if self.video.is_some() { FOUND_FOR } else { NOTHING_FOR };
        self.is_by_hand || (self.at >= FIRST_GOOD && now() - self.at < kept_for)
    }
}

impl Picks {
    pub fn open(path: &Path) -> rusqlite::Result<Picks> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch(SCHEMA)?;
        Ok(Picks(Mutex::new(connection)))
    }

    fn connection(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn get(&self, key: &str) -> rusqlite::Result<Option<Pick>> {
        let query = "select video_id, title, channel, duration, manual, offset, at from picks where key = ?";
        let read = |row: &rusqlite::Row| {
            let text = |at: usize| row.get::<_, Option<String>>(at);
            let id = text(0)?.filter(|id| !id.is_empty());
            let video = id.map(|id| {
                Ok::<_, rusqlite::Error>(Video {
                    id,
                    title: text(1)?.unwrap_or_default(),
                    channel: text(2)?.unwrap_or_default(),
                    duration: row.get(3)?,
                })
            });
            Ok(Pick {
                video: video.transpose()?,
                is_by_hand: row.get(4)?,
                offset: row.get(5)?,
                at: row.get(6)?,
            })
        };
        self.connection().query_row(query, [key], read).optional()
    }

    pub fn put(&self, key: &str, video: Option<&Video>, is_by_hand: bool) -> rusqlite::Result<()> {
        self.connection().execute(
            "insert or replace into picks (key, video_id, title, channel, duration, manual, offset, at)
             values (?, ?, ?, ?, ?, ?, 0, ?)",
            params![
                key,
                video.map(|video| &video.id),
                video.map(|video| &video.title),
                video.map(|video| &video.channel),
                video.and_then(|video| video.duration),
                is_by_hand,
                now()
            ],
        )?;
        Ok(())
    }

    pub fn delete(&self, key: &str) -> rusqlite::Result<()> {
        self.connection().execute("delete from picks where key = ?", [key])?;
        Ok(())
    }
}
