use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use super::{Line, SongLyrics, lines_of};
use crate::library::Track;

pub const SUFFIXES: [&str; 2] = ["lrc", "txt"];

const SCHEMA: &str =
    "create table if not exists sidecars (path text primary key, key text not null, lines text not null)";

type StoredLine = (Option<i64>, String);

pub fn decoded(data: &[u8]) -> String {
    let wide = |of: fn([u8; 2]) -> u16| {
        let (pairs, _) = data[2..].as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| of(*pair)).collect();
        String::from_utf16_lossy(&units)
    };
    match data {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data)).into_owned(),
    }
}

pub fn read_text(path: &Path) -> std::io::Result<String> {
    std::fs::read(path).map(|data| decoded(&data))
}

/// Reading every lyrics file over the share takes minutes, so each one's lines are kept with its size
/// and time, and only a file that changed is read again.
struct Read {
    connection: Connection,
    seen: HashSet<String>,
    read_again: usize,
}

impl Read {
    fn open(path: &Path) -> rusqlite::Result<Read> {
        let connection = Connection::open(path)?;
        connection.execute_batch(SCHEMA)?;
        connection.execute_batch("begin")?;
        Ok(Read {
            connection,
            seen: HashSet::new(),
            read_again: 0,
        })
    }

    fn kept(&self, path: &str, state: &str) -> rusqlite::Result<Option<Vec<StoredLine>>> {
        let lines: Option<String> = self
            .connection
            .prepare_cached("select lines from sidecars where path = ? and key = ?")?
            .query_row([path, state], |row| row.get(0))
            .optional()?;
        Ok(lines.and_then(|lines| serde_json::from_str(&lines).ok()))
    }

    fn lines(&mut self, path: &Path) -> rusqlite::Result<Vec<Line>> {
        let name = path.to_string_lossy().into_owned();
        let Ok(state) = path.metadata() else {
            return Ok(Vec::new());
        };
        let state = format!(
            "{}:{}",
            state.len(),
            state.mtime() as i128 * 1_000_000_000 + state.mtime_nsec() as i128
        );
        let stored = match self.kept(&name, &state)? {
            Some(stored) => stored,
            None => {
                let Ok(text) = read_text(path) else {
                    return Ok(Vec::new());
                };
                self.read_again += 1;
                let stored: Vec<StoredLine> = lines_of(&text)
                    .into_iter()
                    .map(|line| (line.start, line.words))
                    .collect();
                self.connection
                    .prepare_cached("insert or replace into sidecars (path, key, lines) values (?, ?, ?)")?
                    .execute(params![name, state, serde_json::json!(stored).to_string()])?;
                stored
            }
        };
        self.seen.insert(name);
        Ok(stored.into_iter().map(|(start, words)| Line { start, words }).collect())
    }

    fn finish(self) -> rusqlite::Result<(usize, usize)> {
        let gone: Vec<String> = self
            .connection
            .prepare("select path from sidecars")?
            .query_map([], |row| row.get(0))?
            .filter(|path| path.as_ref().map_or(true, |path: &String| !self.seen.contains(path)))
            .collect::<rusqlite::Result<_>>()?;
        for path in gone {
            self.connection.execute("delete from sidecars where path = ?", [path])?;
        }
        self.connection.execute_batch("commit")?;
        Ok((self.seen.len(), self.read_again))
    }
}

fn names_in(folder: &Path) -> HashSet<OsString> {
    let entries = std::fs::read_dir(folder).into_iter().flatten();
    entries.filter_map(|entry| Some(entry.ok()?.file_name())).collect()
}

/// Files beside the songs come before the tags, and an `.lrc` before a `.txt`, the first with words in
/// it: the library server's own order.
pub fn each_song(
    tracks: &[Track],
    in_tags: Vec<SongLyrics>,
    kept: &Path,
    mut take: impl FnMut(SongLyrics),
) -> rusqlite::Result<()> {
    let mut tagged: HashMap<String, SongLyrics> = in_tags.into_iter().map(|song| (song.id.clone(), song)).collect();
    let mut folders: HashMap<&Path, Vec<&Track>> = HashMap::new();
    for track in tracks {
        if let Some(folder) = Path::new(&track.path).parent() {
            folders.entry(folder).or_default().push(track);
        }
    }
    let mut files = Read::open(kept)?;
    for (folder, tracks) in folders {
        let names = names_in(folder);
        for track in tracks {
            let beside = SUFFIXES
                .map(|suffix| PathBuf::from(&track.path).with_extension(suffix))
                .into_iter()
                .filter(|path| path.file_name().is_some_and(|name| names.contains(name)));
            for path in beside {
                let lines = files.lines(&path)?;
                if !lines.is_empty() {
                    tagged.remove(&track.id);
                    take(SongLyrics {
                        id: track.id.clone(),
                        title: track.title.clone(),
                        artist: track.artist.clone(),
                        lines,
                    });
                    break;
                }
            }
        }
    }
    let (beside, read_again) = files.finish()?;
    eprintln!("music-server: lyrics files: {beside} beside songs, {read_again} read again");
    tagged.into_values().for_each(take);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::testing;

    fn track(folder: &Path, id: &str) -> Track {
        Track {
            path: folder.join(format!("{id}.flac")).display().to_string(),
            ..testing::track(id)
        }
    }

    fn words(songs: &[SongLyrics], id: &str) -> Vec<(Option<i64>, String)> {
        let song = songs.iter().find(|song| song.id == id).unwrap();
        song.lines.iter().map(|line| (line.start, line.words.clone())).collect()
    }

    #[test]
    fn a_file_beside_a_song_comes_before_its_tags_and_is_read_once() {
        let folder = tempfile::tempdir().unwrap();
        let kept = folder.path().join("lyric-files.db");
        let beside = |name: &str| folder.path().join(name);
        std::fs::write(beside("a.lrc"), "[ar:The Lanterns]\n[00:01.00]First light").unwrap();
        std::fs::write(beside("c.lrc"), "[ti:Nothing else]\n").unwrap();
        std::fs::write(beside("c.txt"), "Slow water\nNo time").unwrap();
        let tagged = |id: &str| SongLyrics {
            id: id.into(),
            title: id.into(),
            artist: "The Lanterns".into(),
            lines: lines_of("Tag words"),
        };
        let tracks = ["a", "b", "c", "d"].map(|id| track(folder.path(), id));
        let read = || {
            let mut songs = Vec::new();
            each_song(&tracks, vec![tagged("a"), tagged("b")], &kept, |song| songs.push(song)).unwrap();
            songs
        };
        let songs = read();
        assert_eq!(songs.len(), 3);
        assert_eq!(words(&songs, "a"), [(Some(1000), "First light".into())]);
        assert_eq!(words(&songs, "b"), [(None, "Tag words".into())]);
        assert_eq!(
            words(&songs, "c"),
            [(None, "Slow water".into()), (None, "No time".into())]
        );

        std::fs::set_permissions(beside("a.lrc"), std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(words(&read(), "a"), [(Some(1000), "First light".into())]);
        std::fs::remove_file(beside("a.lrc")).unwrap();
        assert_eq!(words(&read(), "a"), [(None, "Tag words".into())]);
        let left: i64 = Connection::open(&kept)
            .unwrap()
            .query_row("select count(*) from sidecars", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 2);
    }

    #[test]
    fn a_file_in_any_encoding_is_read() {
        assert_eq!(decoded(b"\xef\xbb\xbfcaf\xc3\xa9"), "café");
        assert_eq!(decoded(b"\xff\xfeh\x00i\x00"), "hi");
        assert_eq!(decoded(b"\xfe\xff\x00h\x00i"), "hi");
        assert_eq!(decoded(b"caf\xe9"), "caf\u{fffd}");
    }
}
