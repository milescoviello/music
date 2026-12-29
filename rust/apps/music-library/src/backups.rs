use std::path::{Path, PathBuf};

use chrono::{DateTime, Days, NaiveDateTime, NaiveTime, TimeZone, Timelike, Utc};
use chrono_tz::America::New_York;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::database::Library;
use crate::{playlists, times};

pub const KEPT: usize = 14;
const NIGHTLY_HOUR: u32 = 3;
const PLAYLISTS: &str = "playlists-";
const BEFORE_A_RESTORE: &str = "before-restore-";
const STAMP: &str = "%Y%m%dT%H%M%SZ";

#[derive(Serialize, Deserialize)]
struct Saved {
    playlists: Vec<SavedPlaylist>,
}

#[derive(Serialize, Deserialize)]
struct SavedPlaylist {
    id: String,
    name: String,
    comment: String,
    public: bool,
    owner_id: String,
    created_at: Option<String>,
    updated_at: Option<String>,
    rules: Option<String>,
    songs: Vec<SavedSong>,
}

#[derive(Serialize, Deserialize)]
struct SavedSong {
    id: String,
    title: String,
    artist: String,
    album: String,
    path: String,
    #[serde(default)]
    added_at: Option<String>,
}

pub struct Restored {
    pub name: String,
    pub songs: usize,
    pub gone: Vec<String>,
    pub as_it_was: PathBuf,
}

pub fn stamp(now: DateTime<Utc>) -> String {
    now.format(STAMP).to_string()
}

fn last_night(now: DateTime<Utc>) -> DateTime<Utc> {
    let here = now.with_timezone(&New_York).naive_local();
    let mut day = here.date();
    if here.hour() < NIGHTLY_HOUR {
        day = day.checked_sub_days(Days::new(1)).unwrap_or(day);
    }
    let nightly = NaiveTime::from_hms_opt(NIGHTLY_HOUR, 0, 0).unwrap_or_default();
    New_York
        .from_local_datetime(&day.and_time(nightly))
        .earliest()
        .map_or(now, |at| at.with_timezone(&Utc))
}

fn dated(folder: &Path, prefix: &str, suffix: &str) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(folder)?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let stamp = path.file_name()?.to_str()?.strip_prefix(prefix)?.strip_suffix(suffix)?;
            Some((stamp.to_string(), path.clone()))
        })
        .collect();
    found.sort();
    Ok(found)
}

pub fn is_due(folder: &Path, now: DateTime<Utc>) -> bool {
    let newest = dated(folder, "library-", ".db")
        .ok()
        .and_then(|found| found.last().map(|(stamp, _)| stamp.clone()))
        .and_then(|stamp| NaiveDateTime::parse_from_str(&stamp, STAMP).ok());
    newest.is_none_or(|made| made.and_utc() < last_night(now))
}

pub fn keep_newest(folder: &Path, prefix: &str, suffix: &str) -> std::io::Result<()> {
    let found = dated(folder, prefix, suffix)?;
    for (_, old) in found.iter().take(found.len().saturating_sub(KEPT)) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

pub fn make(library: &Library, folder: &Path, stamp: &str) -> std::io::Result<PathBuf> {
    save_playlists(library, folder, PLAYLISTS, stamp)?;
    library.backup(folder, stamp)
}

fn save_playlists(library: &Library, folder: &Path, prefix: &str, stamp: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let saved = library
        .read()
        .and_then(|connection| read(&connection))
        .map_err(std::io::Error::other)?;
    let target = folder.join(format!("{prefix}{stamp}.json"));
    let partial = target.with_extension("json.part");
    std::fs::write(&partial, serde_json::to_vec_pretty(&saved)?)?;
    std::fs::rename(&partial, &target)?;
    keep_newest(folder, prefix, ".json")?;
    Ok(target)
}

fn read(connection: &Connection) -> rusqlite::Result<Saved> {
    let mut playlists: Vec<SavedPlaylist> = connection
        .prepare(
            "select id, name, comment, public, owner_id, created_at, updated_at, nullif(rules, '') \
             from playlist order by name collate nocase, id",
        )?
        .query_map([], |row| {
            Ok(SavedPlaylist {
                id: row.get(0)?,
                name: row.get(1)?,
                comment: row.get(2)?,
                public: row.get(3)?,
                owner_id: row.get(4)?,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
                rules: row.get(7)?,
                songs: Vec::new(),
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut songs = connection.prepare(
        "select mf.id, mf.title, mf.artist, mf.album, mf.path, pt.added_at from playlist_tracks pt \
         join media_file mf on mf.id = pt.media_file_id where pt.playlist_id = ?1 order by pt.id",
    )?;
    for playlist in playlists.iter_mut().filter(|playlist| playlist.rules.is_none()) {
        playlist.songs = songs
            .query_map([&playlist.id], |row| {
                Ok(SavedSong {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    artist: row.get(2)?,
                    album: row.get(3)?,
                    path: row.get(4)?,
                    added_at: row.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
    }
    Ok(Saved { playlists })
}

pub fn restore(library: &Library, folder: &Path, file: &Path, wanted: &str, now: f64) -> std::io::Result<Restored> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(file)?)?;
    let mut matching = saved
        .playlists
        .into_iter()
        .filter(|playlist| playlist.id == wanted || playlist.name == wanted);
    let playlist = match (matching.next(), matching.next()) {
        (Some(only), None) => only,
        (None, _) => {
            return Err(std::io::Error::other(format!(
                "no playlist {wanted} in {}",
                file.display()
            )));
        }
        (Some(_), Some(_)) => {
            return Err(std::io::Error::other(format!(
                "more than one playlist is called {wanted}: give its id"
            )));
        }
    };
    let as_it_was = save_playlists(library, folder, BEFORE_A_RESTORE, &stamp(Utc::now()))?;
    let (songs, gone) = library
        .write(|t| put_back(t, &playlist, now))
        .map_err(std::io::Error::other)?;
    Ok(Restored {
        name: playlist.name,
        songs,
        gone,
        as_it_was,
    })
}

fn put_back(t: &Transaction, playlist: &SavedPlaylist, now: f64) -> rusqlite::Result<(usize, Vec<String>)> {
    t.execute(
        "insert into playlist (id, name, comment, duration, song_count, public, created_at, updated_at, path, sync, \
         size, owner_id, rules) values (?1, ?2, ?3, 0, 0, ?4, ?5, ?6, '', 0, 0, ?7, ?8) \
         on conflict (id) do update set name = ?2, comment = ?3, public = ?4, rules = ?8",
        params![
            playlist.id,
            playlist.name,
            playlist.comment,
            playlist.public,
            playlist.created_at,
            times::stored(now, 9),
            playlist.owner_id,
            playlist.rules,
        ],
    )?;
    if playlist.rules.is_some() {
        return Ok((0, Vec::new()));
    }
    let (mut found, mut added, mut gone) = (Vec::new(), Vec::new(), Vec::new());
    for song in &playlist.songs {
        let id: Option<String> = t
            .query_row(
                "select id from media_file where id = ?1 or path = ?2 order by id = ?1 desc limit 1",
                [&song.id, &song.path],
                |row| row.get(0),
            )
            .optional()?;
        match id {
            Some(id) => {
                found.push(id);
                added.push(&song.added_at);
            }
            None => gone.push(format!("{} - {}", song.artist, song.title)),
        }
    }
    playlists::replace_tracks(t, &playlist.id, &found, now, false)?;
    for (index, when) in added.iter().enumerate().filter(|(_, when)| when.is_some()) {
        t.execute(
            "update playlist_tracks set added_at = ?1 where playlist_id = ?2 and id = ?3",
            params![when, playlist.id, index as i64 + 1],
        )?;
    }
    Ok((found.len(), gone))
}

#[cfg(test)]
mod tests;
