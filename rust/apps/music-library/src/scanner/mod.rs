//! The scan: each library's folder read for new, changed, moved and removed music files, and
//! the library database brought up to date, as the copied rows were made.
//!
//! A file whose size and time are those of its row is not read again (unless the scan is
//! full). A new file with the identity of one that went missing (`pid`) is that file moved:
//! its row, id, plays and stars follow it. A file no longer there is marked missing, not
//! deleted, so its plays stay. The albums, artists, tags and folders the changes touch are
//! counted again. Files are read with no lock held; the writes go in transactions of
//! [`BATCH`] files, so a play or a star never waits long behind a scan.

mod album;
mod checks;
mod flac;
mod id3;
pub mod ids;
mod lrc;
mod mapping;
mod mp4;
mod mp4_tags;
mod people;
mod refresh;
mod rows;
pub mod tags;

pub use rows::stored_json;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::types::Value as Sql;
use rusqlite::{Transaction, params};

use crate::database::{Library, records};
use crate::state::State;
use crate::times;

pub const BATCH: usize = 100;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    pub added: usize,
    pub changed: usize,
    pub moved: usize,
    pub missing: usize,
    pub unreadable: Vec<String>,
}

#[derive(Debug, Clone)]
struct OnDisk {
    relative: String,
    absolute: PathBuf,
    size: i64,
    modified: f64,
    /// The modification time as the row keeps it, exact.
    modified_stored: String,
}

#[derive(Debug, Clone, Default)]
pub struct FolderSeen {
    pub relative: String,
    pub audio: i64,
    pub images: Vec<String>,
    pub lyrics: Vec<String>,
}

fn seconds(time: std::time::SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn walk(root: &Path, relative: &str, files: &mut Vec<OnDisk>, folders: &mut Vec<FolderSeen>) -> std::io::Result<()> {
    let here = if relative.is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let mut folder = FolderSeen {
        relative: relative.to_string(),
        ..Default::default()
    };
    let mut entries: Vec<_> = std::fs::read_dir(&here)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let child = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            walk(root, &child, files, folders)?;
            continue;
        }
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if tags::AUDIO.contains(&extension.as_str()) {
            folder.audio += 1;
            files.push(OnDisk {
                relative: child,
                absolute: path,
                size: metadata.len() as i64,
                modified: metadata.modified().map(seconds).unwrap_or(0.0),
                modified_stored: metadata.modified().map(times::stored_exact).unwrap_or_default(),
            });
        } else if ["jpg", "jpeg", "png", "webp", "gif"].contains(&extension.as_str()) {
            folder.images.push(name);
        } else if ["lrc", "txt"].contains(&extension.as_str()) {
            folder.lyrics.push(name);
        }
    }
    folders.push(folder);
    Ok(())
}

#[derive(Debug, Clone)]
struct Known {
    id: String,
    size: i64,
    modified: f64,
    missing: bool,
    pid: String,
    album_id: String,
}

/// A file to write: new (no id yet), changed, or moved onto a missing row.
struct Read {
    disk: OnDisk,
    tags: tags::FileTags,
    song: rows::Song,
    id: Option<String>,
}

pub fn parent(relative: &str) -> &str {
    relative.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

/// One library brought up to date with its folder.
fn scan_library(
    library: &Library,
    state: &State,
    library_id: i64,
    stored_root: &str,
    full: bool,
    now: f64,
) -> Result<Report, String> {
    let root = state
        .config
        .local_path(stored_root)
        .ok_or_else(|| format!("no local folder for {stored_root}"))?;
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    walk(&root, "", &mut files, &mut folders).map_err(|e| format!("{}: {e}", root.display()))?;
    let connection = library.read().map_err(|e| e.to_string())?;
    let known: HashMap<String, Known> = records(
        &connection,
        "select id, path, size, updated_at, missing, pid, album_id from media_file where library_id = ?1",
        [library_id],
    )
    .map_err(|e| e.to_string())?
    .into_iter()
    .map(|r| {
        (
            r.text("path"),
            Known {
                id: r.text("id"),
                size: r.int("size"),
                modified: times::seconds(&r.text("updated_at")).unwrap_or(0.0),
                missing: r.flag("missing"),
                pid: r.text("pid"),
                album_id: r.text("album_id"),
            },
        )
    })
    .collect();
    let on_disk: HashSet<&str> = files.iter().map(|f| f.relative.as_str()).collect();
    let mut report = Report::default();
    let mut pending: Vec<Read> = Vec::new();
    for file in &files {
        let row = known.get(&file.relative);
        let same =
            row.is_some_and(|k| !k.missing && k.size == file.size && k.modified.floor() == file.modified.floor());
        if same && !full {
            continue;
        }
        let stem = file
            .absolute
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match tags::read(&file.absolute) {
            Ok(read) => {
                let song = rows::song(&read, library_id, &stem);
                pending.push(Read {
                    disk: file.clone(),
                    tags: read,
                    song,
                    id: row.map(|k| k.id.clone()),
                });
            }
            Err(why) => report.unreadable.push(format!("{}: {why}", file.relative)),
        }
    }
    let gone: Vec<(&String, &Known)> = known
        .iter()
        .filter(|(path, k)| !k.missing && !on_disk.contains(path.as_str()))
        .collect();
    let mut gone_by_pid: HashMap<&str, Vec<&Known>> = HashMap::new();
    for (_, k) in &gone {
        gone_by_pid.entry(k.pid.as_str()).or_default().push(k);
    }
    let mut moved_ids = HashSet::new();
    for read in pending.iter_mut().filter(|r| r.id.is_none()) {
        if let Some(candidates) = gone_by_pid.get_mut(read.song.pid.as_str())
            && let Some(found) = candidates.pop()
        {
            read.id = Some(found.id.clone());
            moved_ids.insert(found.id.clone());
            report.moved += 1;
        }
    }
    let mut touched_albums: HashSet<String> = HashSet::new();
    let mut touched_files: Vec<String> = Vec::new();
    let mut read_names: HashMap<String, Vec<String>> = HashMap::new();
    for batch in pending.chunks_mut(BATCH) {
        library
            .write(|t| -> rusqlite::Result<()> {
                for read in batch.iter_mut() {
                    let new = read.id.is_none();
                    let id = read.id.get_or_insert_with(ids::random).clone();
                    if let Some(previous) = known.values().find(|k| k.id == id) {
                        touched_albums.insert(previous.album_id.clone());
                    }
                    write_song(t, library_id, read, &id, new, now)?;
                    read_names.insert(id.clone(), read.song.search_names.clone());
                    touched_albums.insert(read.song.album_id.clone());
                    touched_files.push(id);
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
    }
    for read in &pending {
        let moved = read.id.as_ref().is_some_and(|id| moved_ids.contains(id));
        if moved {
            continue;
        }
        if known.contains_key(&read.disk.relative) {
            report.changed += 1;
        } else {
            report.added += 1;
        }
    }
    let missing: Vec<&Known> = gone
        .iter()
        .map(|(_, k)| *k)
        .filter(|k| !moved_ids.contains(&k.id))
        .collect();
    report.missing = missing.len();
    library
        .write(|t| -> rusqlite::Result<()> {
            for k in &missing {
                t.execute(
                    "update media_file set missing = 1, updated_at = ?1 where id = ?2",
                    params![times::stored(now, 9), k.id],
                )?;
                touched_albums.insert(k.album_id.clone());
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    let changed = !pending.is_empty() || !missing.is_empty();
    refresh::folders(library, library_id, &folders, now).map_err(|e| e.to_string())?;
    if changed {
        let albums: Vec<String> = touched_albums.into_iter().filter(|a| !a.is_empty()).collect();
        refresh::albums(library, state, library_id, stored_root, &albums, &read_names, now)
            .map_err(|e| e.to_string())?;
        refresh::artists(library, library_id, &touched_files, &albums).map_err(|e| e.to_string())?;
        refresh::library_counts(library, library_id).map_err(|e| e.to_string())?;
    }
    library
        .write(|t| {
            t.execute(
                "update library set last_scan_at = ?1, updated_at = ?1 where id = ?2",
                params![times::stored(times::now(), 9), library_id],
            )
        })
        .map_err(|e| e.to_string())?;
    Ok(report)
}

fn write_song(t: &Transaction, library_id: i64, read: &Read, id: &str, new: bool, now: f64) -> rusqlite::Result<()> {
    let (song, file, disk) = (&read.song, &read.tags, &read.disk);
    let folder_id = ids::hash(&[&format!(
        "{library_id}:{}",
        Some(parent(&disk.relative)).filter(|p| !p.is_empty()).unwrap_or(".")
    )]);
    let names = song.search_names.clone();
    let title = rows::full_title(&song.title, &file.first("subtitle"));
    let (title_sort, album_sort, disc_subtitle) = (
        file.first("titlesort"),
        file.first("albumsort"),
        file.first("discsubtitle"),
    );
    let mut search: Vec<&str> = vec![
        &title,
        &song.album,
        &song.artist,
        &song.album_artist,
        &title_sort,
        &album_sort,
        &song.artist_sort,
        &song.album_artist_sort,
        &disc_subtitle,
    ];
    search.extend(names.iter().map(String::as_str));
    let first = |role: &str, field: &str| song.participants[role][0][field].as_str().unwrap_or("").to_string();
    let real = |text: &str| text.trim().parse::<f64>().map(Sql::Real).unwrap_or(Sql::Null);
    // A ReplayGain gain, else an R128 gain (Q7.8) raised 5 dB to ReplayGain's level.
    let gain = |name: &str, r128: &str| -> Sql {
        let given = file.first(name);
        if !given.is_empty()
            && let Sql::Real(v) = real(&given.replacen("dB", "", 1))
        {
            return Sql::Real(v);
        }
        match file.first(r128).parse::<i64>() {
            Ok(q) => Sql::Real(q as f64 / 256.0 + 5.0),
            Err(_) => Sql::Null,
        }
    };
    let columns: Vec<(&str, Sql)> = vec![
        ("path", Sql::Text(disk.relative.clone())),
        ("title", Sql::Text(song.title.clone())),
        ("album", Sql::Text(song.album.clone())),
        ("artist", Sql::Text(song.artist.clone())),
        ("artist_id", Sql::Text(song.artist_id.clone())),
        ("album_artist", Sql::Text(song.album_artist.clone())),
        ("album_id", Sql::Text(song.album_id.clone())),
        ("has_cover_art", Sql::Integer(file.picture.is_some() as i64)),
        ("track_number", Sql::Integer(song.track)),
        ("disc_number", Sql::Integer(song.disc)),
        ("year", Sql::Integer(song.year)),
        ("size", Sql::Integer(disk.size)),
        (
            "suffix",
            Sql::Text(
                disk.absolute
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase(),
            ),
        ),
        ("duration", Sql::Real(rows::duration(file.duration))),
        ("bit_rate", Sql::Integer(file.bit_rate)),
        ("genre", Sql::Text(String::new())),
        ("compilation", Sql::Integer(song.compilation as i64)),
        ("updated_at", Sql::Text(disk.modified_stored.clone())),
        ("full_text", Sql::Text(rows::full_text(&search))),
        ("album_artist_id", Sql::Text(song.album_artist_id.clone())),
        ("date", Sql::Text(song.date.clone())),
        ("original_year", Sql::Integer(song.original_year)),
        ("original_date", Sql::Text(song.original_date.clone())),
        ("release_year", Sql::Integer(song.release_year)),
        ("release_date", Sql::Text(song.release_date.clone())),
        ("order_album_name", Sql::Text(rows::order_without_article(&song.album))),
        (
            "order_album_artist_name",
            Sql::Text(rows::order_without_article(&first("albumartist", "name"))),
        ),
        (
            "order_artist_name",
            Sql::Text(rows::order_without_article(&first("artist", "name"))),
        ),
        ("sort_album_name", Sql::Text(file.first("albumsort"))),
        ("sort_artist_name", Sql::Text(song.artist_sort.clone())),
        ("sort_album_artist_name", Sql::Text(song.album_artist_sort.clone())),
        ("sort_title", Sql::Text(file.first("titlesort"))),
        ("disc_subtitle", Sql::Text(file.first("discsubtitle"))),
        ("catalog_num", Sql::Text(file.first("catalognumber"))),
        ("comment", Sql::Text(file.first("comment"))),
        ("order_title", Sql::Text(rows::order(&song.title))),
        ("mbz_recording_id", Sql::Text(file.first("musicbrainz_recordingid"))),
        ("mbz_album_id", Sql::Text(file.first("musicbrainz_albumid"))),
        ("mbz_artist_id", Sql::Text(String::new())),
        ("mbz_album_artist_id", Sql::Text(String::new())),
        ("mbz_album_type", Sql::Text(file.first("releasetype"))),
        ("mbz_album_comment", Sql::Text(file.first("musicbrainz_albumcomment"))),
        ("mbz_release_track_id", Sql::Text(file.first("musicbrainz_trackid"))),
        ("channels", Sql::Integer(file.channels)),
        ("lyrics", Sql::Text(rows::lyrics_column(file))),
        ("sample_rate", Sql::Integer(file.sample_rate)),
        ("library_id", Sql::Integer(library_id)),
        ("folder_id", Sql::Text(folder_id)),
        ("pid", Sql::Text(song.pid.clone())),
        ("missing", Sql::Integer(0)),
        (
            "mbz_release_group_id",
            Sql::Text(file.first("musicbrainz_releasegroupid")),
        ),
        ("tags", Sql::Text(rows::tags_json(&song.tags))),
        (
            "participants",
            Sql::Text(rows::stored_json(&serde_json::Value::Object(song.participants.clone()))),
        ),
        ("explicit_status", Sql::Text(song.explicit.clone())),
        (
            "birth_time",
            Sql::Text(times::stored_exact(std::time::SystemTime::now())),
        ),
        ("rg_album_gain", gain("replaygain_album_gain", "r128_album_gain")),
        ("rg_album_peak", real(&file.first("replaygain_album_peak"))),
        ("rg_track_gain", gain("replaygain_track_gain", "r128_track_gain")),
        ("rg_track_peak", real(&file.first("replaygain_track_peak"))),
        ("search_participants", Sql::Text(names.join(" "))),
        (
            "search_normalized",
            Sql::Text(rows::search_normalized(&[
                &title,
                &song.album,
                &song.artist,
                &song.album_artist,
            ])),
        ),
        (
            "codec",
            // The database names the codec only of MP3 and MP4 files.
            Sql::Text(
                if ["mp3", "m4a", "m4b", "mp4"].contains(
                    &disk
                        .absolute
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase()
                        .as_str(),
                ) {
                    file.codec.clone()
                } else {
                    String::new()
                },
            ),
        ),
        (
            "bpm",
            file.first("bpm")
                .parse::<f64>()
                .ok()
                .map(f64::round)
                .filter(|b| *b > 0.0)
                .map(|b| Sql::Integer(b as i64))
                .unwrap_or(Sql::Null),
        ),
        (
            "bit_depth",
            if file.bit_depth > 0 {
                Sql::Integer(file.bit_depth)
            } else {
                Sql::Null
            },
        ),
    ];
    if new {
        let mut names: Vec<&str> = vec!["id", "created_at", "average_rating", "probe_data"];
        names.extend(columns.iter().map(|(c, _)| *c));
        let mut values = vec![
            Sql::Text(id.into()),
            Sql::Text(times::stored_exact(std::time::SystemTime::now())),
            Sql::Real(0.0),
            Sql::Text(String::new()),
        ];
        values.extend(columns.into_iter().map(|(_, v)| v));
        t.execute(
            &format!(
                "insert into media_file ({}) values ({})",
                names.join(", "),
                vec!["?"; names.len()].join(", ")
            ),
            rusqlite::params_from_iter(values.iter()),
        )?;
    } else {
        let sets: Vec<String> = columns.iter().map(|(c, _)| format!("{c} = ?")).collect();
        let mut values: Vec<Sql> = columns.into_iter().map(|(_, v)| v).collect();
        values.push(Sql::Text(id.into()));
        t.execute(
            &format!("update media_file set {} where id = ?", sets.join(", ")),
            rusqlite::params_from_iter(values.iter()),
        )?;
    }
    refresh::song_links(t, library_id, id, song, now)?;
    t.execute("delete from item_artwork where item_kind = 'mf' and item_id = ?1", [id])?;
    Ok(())
}

/// Every library brought up to date; `full` reads every file again.
pub fn scan(library: &Library, state: &State, full: bool) -> Result<Report, String> {
    let now = times::now();
    let connection = library.read().map_err(|e| e.to_string())?;
    let libraries = records(&connection, "select id, path from library order by id", []).map_err(|e| e.to_string())?;
    drop(connection);
    let mut total = Report::default();
    for row in libraries {
        let report = scan_library(library, state, row.int("id"), &row.text("path"), full, now)?;
        total.added += report.added;
        total.changed += report.changed;
        total.moved += report.moved;
        total.missing += report.missing;
        total.unreadable.extend(report.unreadable);
    }
    let started = chrono::DateTime::<chrono::Utc>::from_timestamp(now as i64, 0).unwrap_or_default();
    library
        .write(|t| -> rusqlite::Result<()> {
            for (key, value) in [
                ("LastScanStartTime", started.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
                ("LastScanType", if full { "full".into() } else { "quick".into() }),
                ("LastScanError", String::new()),
            ] {
                t.execute(
                    "insert or replace into property (id, value) values (?1, ?2)",
                    params![key, value],
                )?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    Ok(total)
}
