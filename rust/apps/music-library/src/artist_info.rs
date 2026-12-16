//! Artist information from Deezer, kept in the artist's row as Navidrome kept it: the biography,
//! the pictures, the related artists (those in the library first, by name, then the others) and
//! when it was fetched. An artist never looked up is looked up when asked for; one looked up more
//! than a day ago is looked up again in the background. Artists without a picture get Deezer's,
//! kept with the library's artwork. Top tracks are matched to the library's songs.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::database::{Library, records};
use crate::deezer::{Deezer, Failure, Track};
use crate::state::State;
use crate::times;

/// How long fetched information is kept before it is fetched again, in seconds.
pub const KEPT: f64 = 24.0 * 3600.0;
/// Related artists kept per artist.
const RELATED: usize = 100;
/// Requests to Deezer are spaced so the rate stays under its limit (50 every 5 seconds).
const SPACING: Duration = Duration::from_millis(150);
const NOT_LOOKED_UP: &[&str] = &["[Unknown Artist]", "Various Artists"];

/// The Deezer client, the artists waiting for a background lookup and top tracks fetched lately.
#[derive(Default)]
pub struct Info {
    pub deezer: Deezer,
    waiting: Mutex<Vec<String>>,
    top: Mutex<HashMap<String, (Instant, Vec<Track>)>>,
    pictures_due: AtomicBool,
}

impl Info {
    /// Asks for the artist to be looked up again in the background.
    pub fn ask(&self, artist: &str) {
        if let Ok(mut waiting) = self.waiting.lock()
            && !waiting.iter().any(|a| a == artist)
        {
            waiting.push(artist.to_string());
        }
    }

    /// Asks for pictures to be found for artists without one.
    pub fn want_pictures(&self) {
        self.pictures_due.store(true, Ordering::SeqCst);
    }

    fn next(&self) -> Option<String> {
        let mut waiting = self.waiting.lock().ok()?;
        (!waiting.is_empty()).then(|| waiting.remove(0))
    }
}

/// A biography as the row keeps it: text without markup, on one line.
pub fn biography(text: &str) -> String {
    let unescaped = text
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    unescaped.replace('\n', " ").trim().to_string()
}

/// The related artists as the row keeps them: those in the library by id and name, in Deezer's
/// order, then the others by name alone.
fn related(library: &Library, names: &[String]) -> Result<Value, String> {
    let connection = library.read().map_err(|e| e.to_string())?;
    let (mut present, mut absent) = (Vec::new(), Vec::new());
    for name in names {
        let found =
            records(&connection, "select id from artist where name = ?1 limit 1", [name]).map_err(|e| e.to_string())?;
        match found.first() {
            Some(row) => present.push(json!({"id": row.text("id"), "name": name})),
            None => absent.push(json!({"name": name})),
        }
    }
    present.extend(absent);
    present.truncate(RELATED);
    Ok(Value::Array(present))
}

/// Looks the artist up and keeps what Deezer has. An artist Deezer does not know is kept as looked
/// up; a quota refusal leaves the row as it was, so the next ask tries again.
pub fn refresh(library: &Library, info: &Info, artist_id: &str, language: &str) -> Result<(), String> {
    let connection = library.read().map_err(|e| e.to_string())?;
    let name = records(&connection, "select name from artist where id = ?1", [artist_id])
        .map_err(|e| e.to_string())?
        .first()
        .map(|row| row.text("name"))
        .ok_or(format!("no artist {artist_id}"))?;
    drop(connection);
    let stamp = times::stored(times::now(), 9);
    let found = match info.deezer.find(&name) {
        Ok(found) => found,
        Err(Failure::Quota) => return Ok(()),
        Err(Failure::Other(why)) => return Err(why),
    };
    let Some(artist) = found else {
        return library
            .write(|t| {
                t.execute(
                    "update artist set external_info_updated_at = ?1 where id = ?2",
                    params![stamp, artist_id],
                )
            })
            .map(|_| ())
            .map_err(|e| e.to_string());
    };
    std::thread::sleep(SPACING);
    let bio = match info.deezer.biography(artist.id, language) {
        Ok(bio) => bio.map(|b| biography(&b)),
        Err(Failure::Quota) => return Ok(()),
        Err(Failure::Other(_)) => None,
    };
    std::thread::sleep(SPACING);
    let similar = match info.deezer.related(artist.id) {
        Ok(names) => Some(related(library, &names)?),
        Err(Failure::Quota) => return Ok(()),
        Err(Failure::Other(_)) => None,
    };
    let [_, medium, big, xl] = artist.pictures;
    library
        .write(|t| -> rusqlite::Result<()> {
            t.execute(
                "update artist set small_image_url = ?1, medium_image_url = ?2, large_image_url = ?3, \
                 external_info_updated_at = ?4 where id = ?5",
                params![medium, big, xl, stamp, artist_id],
            )?;
            if let Some(bio) = &bio {
                t.execute(
                    "update artist set biography = ?1 where id = ?2",
                    params![bio, artist_id],
                )?;
            }
            if let Some(similar) = &similar {
                t.execute(
                    "update artist set similar_artists = ?1 where id = ?2",
                    params![crate::scanner::stored_json(similar), artist_id],
                )?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())
}

/// The top tracks Deezer lists for the artist named, kept for a day.
pub fn top_tracks(info: &Info, name: &str, count: usize) -> Result<Vec<Track>, Failure> {
    let key = name.to_lowercase();
    if let Ok(kept) = info.top.lock()
        && let Some((at, tracks)) = kept.get(&key)
        && at.elapsed().as_secs_f64() < KEPT
        && tracks.len() >= count
    {
        return Ok(tracks[..count].to_vec());
    }
    let Some(artist) = info.deezer.find(name)? else {
        return Ok(Vec::new());
    };
    std::thread::sleep(SPACING);
    let tracks = info.deezer.top(artist.id, count)?;
    if let Ok(mut kept) = info.top.lock() {
        kept.insert(key, (Instant::now(), tracks.clone()));
    }
    Ok(tracks)
}

/// A title or album name to match by: lowercase letters and digits only.
fn matchable(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The text without what is in brackets: a version or a featured artist.
fn unbracketed(text: &str) -> String {
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    plain
}

/// A library song to match: its id, title, album and length in seconds.
pub struct Song {
    pub id: String,
    pub title: String,
    pub album: String,
    pub seconds: f64,
}

/// The songs that are the top tracks, in their order, each once: the same title (else the same
/// title without what is in brackets), on the same album when one is, else the closest length.
pub fn pick(tracks: &[Track], songs: &[Song], count: usize) -> Vec<String> {
    let mut chosen: Vec<String> = Vec::new();
    for track in tracks {
        if chosen.len() >= count {
            break;
        }
        let album = matchable(&track.album);
        let keys: [fn(&str) -> String; 2] = [matchable, |t| matchable(&unbracketed(t))];
        for key in keys {
            let wanted = key(&track.title);
            let mut fits: Vec<&Song> = songs
                .iter()
                .filter(|s| !chosen.contains(&s.id) && !wanted.is_empty() && key(&s.title) == wanted)
                .collect();
            fits.sort_by(|a, b| {
                let off = |s: &Song| (s.seconds - track.seconds as f64).abs();
                (matchable(&b.album) == album)
                    .cmp(&(matchable(&a.album) == album))
                    .then(off(a).total_cmp(&off(b)))
            });
            if let Some(song) = fits.first() {
                chosen.push(song.id.clone());
                break;
            }
        }
    }
    chosen
}

/// Keeps a picture with the library's artwork, named by the hash of its bytes, and gives the hash.
fn keep_picture(state: &State, bytes: &[u8]) -> Result<String, String> {
    let hash = format!("{:x}", Sha256::digest(bytes))[..16].to_string();
    let folder = state.artwork().join("hashed").join(&hash[..2]).join(&hash[2..4]);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    std::fs::write(folder.join(format!("{hash}.jpg")), bytes).map_err(|e| e.to_string())?;
    Ok(hash)
}

/// Gives artists that have no picture yet Deezer's, one at a time. An artist Deezer has no picture
/// for is kept as tried. Gives how many pictures were kept.
pub fn pictures(library: &Library, state: &State, info: &Info) -> Result<usize, String> {
    let connection = library.read().map_err(|e| e.to_string())?;
    let wanted = records(
        &connection,
        "select id, name from artist where missing = 0 and name not in (?1, ?2) and id not in \
         (select item_id from item_artwork where item_kind = 'ar')",
        params![NOT_LOOKED_UP[0], NOT_LOOKED_UP[1]],
    )
    .map_err(|e| e.to_string())?;
    drop(connection);
    let mut kept = 0;
    for row in wanted {
        std::thread::sleep(SPACING);
        let (hash, source) = match info.deezer.find(&row.text("name")) {
            Ok(Some(artist)) if !artist.pictures[3].is_empty() => {
                std::thread::sleep(SPACING);
                let bytes = info.deezer.download(&artist.pictures[3]).map_err(|e| e.to_string())?;
                kept += 1;
                (keep_picture(state, &bytes)?, "external:deezer")
            }
            Ok(_) => (String::new(), ""),
            Err(Failure::Quota) => break,
            Err(Failure::Other(why)) => return Err(why),
        };
        let stamp = times::stored(times::now(), 9);
        library
            .write(|t| {
                t.execute(
                    "insert into item_artwork (item_kind, item_id, image_type, hash, source, source_path, ref_mtime, \
                     attempted_at, updated_at, trace, last_failure) values ('ar', ?1, 'primary', ?2, ?3, '', 0, ?4, ?4, \
                     '[]', '[]') on conflict (item_kind, item_id, image_type) do nothing",
                    params![row.text("id"), hash, source, stamp],
                )
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(kept)
}

/// The background work: the artists asked about, then pictures when they are due.
pub fn work(library: &Library, state: &State) {
    let info = &state.info;
    while let Some(artist) = info.next() {
        if let Err(why) = refresh(library, info, &artist, &state.config.deezer_language) {
            eprintln!("music-library: artist info for {artist}: {why}");
        }
        std::thread::sleep(SPACING);
    }
    if info.pictures_due.swap(false, Ordering::SeqCst) {
        match pictures(library, state, info) {
            Ok(0) => {}
            Ok(kept) => eprintln!("music-library: kept {kept} artist pictures from Deezer"),
            Err(why) => eprintln!("music-library: artist pictures: {why}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, title: &str, album: &str, seconds: f64) -> Song {
        Song {
            id: id.into(),
            title: title.into(),
            album: album.into(),
            seconds,
        }
    }

    fn track(title: &str, album: &str, seconds: i64) -> Track {
        Track {
            title: title.into(),
            album: album.into(),
            seconds,
        }
    }

    #[test]
    fn top_tracks_match_songs_by_title_then_album_then_length() {
        let songs = [
            song("a1", "Song A", "Album B", 200.0),
            song("a2", "Song A", "Album A", 300.0),
            song("b", "Song B (Live)", "Album A", 180.0),
            song("c", "Song C", "Album C", 100.0),
        ];
        let tracks = [
            track("Song A", "Album A", 200),
            track("Song B", "Album X", 180),
            track("song a!", "Other", 205),
            track("Song D", "Album D", 100),
        ];
        assert_eq!(pick(&tracks, &songs, 10), ["a2", "b", "a1"]);
        assert_eq!(pick(&tracks, &songs, 1), ["a2"]);
    }

    #[test]
    fn a_biography_is_kept_as_one_line_of_text() {
        assert_eq!(
            biography("Line A &amp; more\nLine &quot;B&quot;\n"),
            "Line A & more Line \"B\""
        );
    }
}
