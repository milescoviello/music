use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::events::Bus;
use crate::library::live;
use crate::service::Service;

const LIBRARY_EVERY: Duration = Duration::from_secs(8);
const REQUESTS_EVERY: Duration = Duration::from_secs(20);
const MOST_TOLD: usize = 50;

type Told = (&'static str, Value);
type Thing = (String, String);

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Mark {
    is_starred: bool,
    rating: i64,
}

#[derive(Debug, Clone, PartialEq)]
struct Playlist {
    name: String,
    songs: i64,
    updated: Option<String>,
}

#[derive(Debug, Default)]
struct Seen {
    marks: BTreeMap<Thing, Mark>,
    playlists: BTreeMap<String, Playlist>,
    last_play: i64,
    last_album: String,
    scans: Vec<String>,
}

impl Seen {
    fn read(library: &Connection) -> rusqlite::Result<Seen> {
        let marks = library
            .prepare("select item_type, item_id, starred, rating from annotation where starred or rating > 0")?
            .query_map([], |row| {
                let mark = Mark {
                    is_starred: row.get::<_, Option<bool>>(2)?.unwrap_or(false),
                    rating: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
                };
                Ok(((row.get(0)?, row.get(1)?), mark))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let playlists = library
            .prepare("select id, name, song_count, updated_at from playlist")?
            .query_map([], |row| {
                let playlist = Playlist {
                    name: row.get(1)?,
                    songs: row.get(2)?,
                    updated: row.get(3)?,
                };
                Ok((row.get(0)?, playlist))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let one = |query: &str| library.query_row(query, [], |row| row.get(0));
        Ok(Seen {
            marks,
            playlists,
            last_play: library.query_row("select coalesce(max(id), 0) from scrobbles", [], |row| row.get(0))?,
            last_album: one("select coalesce(max(created_at), '') from album")?,
            scans: library
                .prepare("select last_scan_at from library order by id")?
                .query_map([], |row| Ok(row.get::<_, Option<String>>(0)?.unwrap_or_default()))?
                .collect::<rusqlite::Result<_>>()?,
        })
    }
}

fn described(library: &Connection, (kind, id): &Thing) -> rusqlite::Result<Value> {
    let kind = if kind == "media_file" { "song" } else { kind };
    let mut thing = json!({"kind": kind, "id": id});
    let (query, names): (_, &[&str]) = match kind {
        "song" => (
            "select title, artist, album from media_file where id = ?",
            &["title", "artist", "album"],
        ),
        "album" => ("select name, album_artist from album where id = ?", &["name", "artist"]),
        "artist" => ("select name from artist where id = ?", &["name"]),
        _ => return Ok(thing),
    };
    let found: Option<Vec<Option<String>>> = library
        .query_row(query, [id], |row| (0..names.len()).map(|at| row.get(at)).collect())
        .optional()?;
    for (name, value) in names.iter().zip(found.into_iter().flatten()) {
        thing[*name] = json!(value);
    }
    Ok(thing)
}

fn keys<'a, K: Ord, V>(before: &'a BTreeMap<K, V>, after: &'a BTreeMap<K, V>) -> BTreeSet<&'a K> {
    before.keys().chain(after.keys()).collect()
}

fn marked(library: &Connection, before: &Seen, after: &Seen) -> rusqlite::Result<Vec<Told>> {
    let mut told = Vec::new();
    for thing in keys(&before.marks, &after.marks) {
        let mark = |seen: &Seen| seen.marks.get(thing).copied().unwrap_or_default();
        let (was, is) = (mark(before), mark(after));
        if was == is {
            continue;
        }
        let mut thing = described(library, thing)?;
        if was.is_starred != is.is_starred {
            let kind = if is.is_starred {
                "library.starred"
            } else {
                "library.unstarred"
            };
            told.push((kind, thing.clone()));
        }
        if was.rating != is.rating {
            thing["rating"] = json!(is.rating);
            thing["was"] = json!(was.rating);
            told.push(("library.rated", thing));
        }
    }
    Ok(told)
}

fn listed(before: &Seen, after: &Seen) -> Vec<Told> {
    let changed = |id: &&String| before.playlists.get(*id) != after.playlists.get(*id);
    keys(&before.playlists, &after.playlists)
        .into_iter()
        .filter(changed)
        .filter_map(|id| match (before.playlists.get(id), after.playlists.get(id)) {
            (None, Some(is)) => Some((
                "playlist.created",
                json!({"id": id, "name": is.name, "songs": is.songs}),
            )),
            (Some(was), None) => Some(("playlist.deleted", json!({"id": id, "name": was.name}))),
            (Some(was), Some(is)) => Some((
                "playlist.changed",
                json!({"id": id, "name": is.name, "songs": is.songs, "was": {"name": was.name, "songs": was.songs}}),
            )),
            (None, None) => None,
        })
        .collect()
}

fn played(library: &Connection, after: i64) -> rusqlite::Result<Vec<Told>> {
    let query = "select m.id, m.title, m.artist, m.album, m.duration, s.submission_time
         from scrobbles s join media_file m on m.id = s.media_file_id where s.id > ? order by s.id limit ?";
    library
        .prepare(query)?
        .query_map((after, MOST_TOLD), |row| {
            let text = |at: usize| row.get::<_, Option<String>>(at);
            let song = json!({"id": text(0)?, "title": text(1)?, "artist": text(2)?, "album": text(3)?,
                              "duration": row.get::<_, Option<f64>>(4)?});
            Ok(("listen.recorded", json!({"song": song, "at": row.get::<_, i64>(5)?})))
        })?
        .collect()
}

fn arrived(library: &Connection, after: &str) -> rusqlite::Result<Vec<Told>> {
    let query = "select id, name, album_artist, max_year, song_count from album
         where created_at > ? order by created_at limit ?";
    library
        .prepare(query)?
        .query_map((after, MOST_TOLD), |row| {
            let (id, name, artist): (String, Option<String>, Option<String>) = (row.get(0)?, row.get(1)?, row.get(2)?);
            let (year, songs): (Option<i64>, Option<i64>) = (row.get(3)?, row.get(4)?);
            let album = json!({"id": id, "name": name, "artist": artist, "year": year, "songs": songs});
            Ok(("library.album_added", album))
        })?
        .collect()
}

pub struct LibraryWatch {
    path: PathBuf,
    seen: Option<Seen>,
}

impl LibraryWatch {
    pub fn new(path: &Path) -> LibraryWatch {
        LibraryWatch {
            path: path.into(),
            seen: None,
        }
    }

    fn look(&mut self) -> rusqlite::Result<Vec<Told>> {
        let library = live(&self.path)?;
        let is = Seen::read(&library)?;
        let mut told = Vec::new();
        if let Some(was) = &self.seen {
            told = marked(&library, was, &is)?;
            told.extend(listed(was, &is));
            if is.last_play > was.last_play {
                told.extend(played(&library, was.last_play)?);
            }
            if is.last_album > was.last_album {
                told.extend(arrived(&library, &was.last_album)?);
            }
            if is.scans != was.scans {
                told.push(("library.scan_finished", json!({"at": is.scans.iter().max()})));
            }
        }
        self.seen = Some(is);
        Ok(told)
    }

    pub fn run_forever(mut self, bus: &Bus) {
        loop {
            match self.look() {
                Ok(told) => tell(bus, told),
                Err(error) => eprintln!("music-server: could not read the library's changes: {error}"),
            }
            std::thread::sleep(LIBRARY_EVERY);
        }
    }
}

fn tell(bus: &Bus, told: Vec<Told>) {
    for (kind, data) in told {
        bus.emit(kind, data);
    }
}

#[derive(Default)]
struct RequestStates(Option<HashMap<String, String>>);

impl RequestStates {
    fn look(&mut self, answer: &Value) -> Vec<Told> {
        let mut states = HashMap::new();
        let mut told = Vec::new();
        for request in answer["items"].as_array().into_iter().flatten() {
            let Some(id) = request["id"].as_str() else {
                continue;
            };
            let state = request["state"].as_str().unwrap_or("");
            states.insert(id.to_string(), state.to_string());
            let Some(before) = &self.0 else {
                continue;
            };
            let was = before.get(id);
            if was.is_some_and(|was| was == state) {
                continue;
            }
            let kind = match state {
                "done" => "request.done",
                "failed" => "request.failed",
                _ => "request.changed",
            };
            let data = json!({"id": id, "kind": request["kind"], "artist": request["artist"], "title": request["title"],
                              "state": state, "was": was});
            told.push((kind, data));
        }
        self.0 = Some(states);
        told
    }
}

pub fn watch_requests(service: &Arc<Service>, bus: &Bus) {
    let mut states = RequestStates::default();
    loop {
        let reply = service.requests.forward("requests", None);
        if reply.status == 200
            && let Ok(answer) = serde_json::from_slice(&reply.body)
        {
            tell(bus, states.look(&answer));
        }
        std::thread::sleep(REQUESTS_EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(path: &Path) -> Connection {
        let library = Connection::open(path).unwrap();
        library
            .execute_batch(
                "create table annotation (item_id text, item_type text, rating int, starred bool);
                 create table playlist (id text, name text, song_count int, updated_at text);
                 create table scrobbles (id integer primary key, media_file_id text, submission_time int);
                 create table media_file (id text, title text, artist text, album text, duration real);
                 create table album (id text, name text, album_artist text, max_year int, song_count int, created_at text);
                 create table artist (id text, name text);
                 create table library (id integer, last_scan_at text);
                 insert into media_file values ('s1', 'Song A', 'Test Artist', 'Album A', 200.5);
                 insert into album values ('a1', 'Album A', 'Test Artist', 2020, 2, '2026-01-01');
                 insert into playlist values ('p1', 'Mix', 3, '1'), ('p2', 'Old', 1, '1');
                 insert into annotation values ('s1', 'media_file', 3, 0);
                 insert into library values (1, '2026-01-01');",
            )
            .unwrap();
        library
    }

    #[test]
    fn every_change_in_the_library_is_told_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("library.db");
        let library = library(&path);
        let mut watch = LibraryWatch::new(&path);
        assert!(watch.look().unwrap().is_empty());
        assert!(watch.look().unwrap().is_empty());
        library
            .execute_batch(
                "update annotation set starred = 1, rating = 5;
                 insert into annotation values ('a1', 'album', 0, 1);
                 update playlist set song_count = 4, updated_at = '2' where id = 'p1';
                 delete from playlist where id = 'p2';
                 insert into playlist values ('p3', 'New', 0, '2');
                 insert into scrobbles values (7, 's1', 1790000000);
                 insert into album values ('a2', 'Album B', 'Test Artist', 2021, 9, '2026-02-01');
                 update library set last_scan_at = '2026-02-01';",
            )
            .unwrap();
        let song = json!({"kind": "song", "id": "s1", "title": "Song A", "artist": "Test Artist", "album": "Album A"});
        let mut rated = song.clone();
        rated["rating"] = json!(5);
        rated["was"] = json!(3);
        assert_eq!(
            watch.look().unwrap(),
            [
                (
                    "library.starred",
                    json!({"kind": "album", "id": "a1", "name": "Album A", "artist": "Test Artist"})
                ),
                ("library.starred", song),
                ("library.rated", rated),
                (
                    "playlist.changed",
                    json!({"id": "p1", "name": "Mix", "songs": 4, "was": {"name": "Mix", "songs": 3}})
                ),
                ("playlist.deleted", json!({"id": "p2", "name": "Old"})),
                ("playlist.created", json!({"id": "p3", "name": "New", "songs": 0})),
                (
                    "listen.recorded",
                    json!({"song": {"id": "s1", "title": "Song A", "artist": "Test Artist", "album": "Album A",
                                    "duration": 200.5}, "at": 1790000000})
                ),
                (
                    "library.album_added",
                    json!({"id": "a2", "name": "Album B", "artist": "Test Artist", "year": 2021, "songs": 9})
                ),
                ("library.scan_finished", json!({"at": "2026-02-01"})),
            ]
        );
        library.execute_batch("delete from annotation").unwrap();
        let kinds: Vec<&str> = watch.look().unwrap().into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(kinds, ["library.unstarred", "library.unstarred", "library.rated"]);
    }

    #[test]
    fn a_request_that_moves_on_is_told() {
        let mut states = RequestStates::default();
        let requests = |a: &str, more: bool| {
            let mut items =
                vec![json!({"id": "r1", "kind": "album", "artist": "Test Artist", "title": "Album A", "state": a})];
            if more {
                items.push(json!({"id": "r2", "state": "queued"}));
            }
            json!({"items": items})
        };
        assert!(states.look(&requests("searching", false)).is_empty());
        assert!(states.look(&requests("searching", false)).is_empty());
        let told = states.look(&requests("done", true));
        assert_eq!((told[0].0, &told[0].1["was"]), ("request.done", &json!("searching")));
        assert_eq!((told[1].0, &told[1].1["was"]), ("request.changed", &Value::Null));
        assert_eq!(states.look(&requests("failed", true))[0].0, "request.failed");
    }
}
