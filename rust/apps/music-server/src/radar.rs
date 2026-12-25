use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::{Days, Local, NaiveDate};
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::fetch::{Bytes, Fetch};
use crate::kept::replace;
use crate::library::live;
use crate::names::pattern;
use crate::refreshed::Refreshed;

const GOOD_FOR: f64 = 20.0 * 3600.0;
const DAYS_BACK: u64 = 365;
const DAYS_AHEAD: u64 = 60;
const MOST_ITEMS: usize = 80;
const MOST_PLAYED: usize = 40;
const LAST_PLAYED: usize = 20;
/// MusicBrainz asks for at most one request a second.
const BETWEEN_REQUESTS: Duration = Duration::from_millis(1100);
const MISSING_FOR: Duration = Duration::from_secs(86_400);
const NOT_NEW_MUSIC: [&str; 8] = [
    "Compilation",
    "DJ-mix",
    "Mixtape/Street",
    "Remix",
    "Live",
    "Demo",
    "Interview",
    "Spokenword",
];

static EDITION: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\s*[(\[][^)\]]*(deluxe|edition|remaster|expanded|version|explicit)[^)\]]*[)\]]"));
static SINGLE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+-\s+(single|ep)$"));
static NOT_LETTERS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^\p{L}\p{N}]+"));
static RELEASE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"));

pub fn comparable(name: &str) -> String {
    let mut name = name.nfkc().collect::<String>().to_lowercase();
    for noise in [&EDITION, &SINGLE, &NOT_LETTERS] {
        name = noise.replace_all(&name, "").into_owned();
    }
    name
}

pub struct Artist {
    pub name: String,
    id: Option<String>,
    plays: i64,
    albums: HashSet<String>,
}

pub fn artists(library: &Connection) -> rusqlite::Result<Vec<Artist>> {
    let mut found: Vec<(String, String, Option<String>, i64)> = Vec::new();
    for (order, most) in [("play_count", MOST_PLAYED), ("play_date", LAST_PLAYED)] {
        let mut statement = library.prepare(&format!(
            "select a.id, coalesce(a.name, ''), a.mbz_artist_id, an.play_count from artist a
             join annotation an on an.item_id = a.id and an.item_type = 'artist'
             where an.play_count > 0 order by an.{order} desc limit {most}"
        ))?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
        for row in rows {
            found.push(row?);
        }
    }
    let mut albums = library.prepare("select name from album where album_artist_id = ? or album_artist = ?")?;
    let mut seen = HashSet::new();
    found.retain(|(_, name, _, _)| !name.is_empty() && seen.insert(comparable(name)));
    found
        .into_iter()
        .map(|(id, name, tagged, plays)| {
            let albums = albums
                .query_map([&id, &name], |row| row.get::<_, Option<String>>(0))?
                .map(|album| album.map(|album| comparable(&album.unwrap_or_default())))
                .collect::<rusqlite::Result<_>>()?;
            Ok(Artist {
                name,
                id: tagged.filter(|id| !id.is_empty()),
                plays,
                albums,
            })
        })
        .collect()
}

/// A year alone is too vague to call new.
fn released(date: &str) -> Option<NaiveDate> {
    let whole = if date.len() == 7 {
        format!("{date}-01")
    } else {
        date.to_string()
    };
    NaiveDate::parse_from_str(&whole, "%Y-%m-%d").ok()
}

pub struct MusicBrainz {
    fetch: Fetch,
    between: Duration,
    last: Mutex<Option<Instant>>,
}

impl MusicBrainz {
    pub fn new(fetch: Fetch) -> MusicBrainz {
        MusicBrainz {
            fetch,
            between: BETWEEN_REQUESTS,
            last: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub fn at_once(fetch: Fetch) -> MusicBrainz {
        MusicBrainz {
            between: Duration::ZERO,
            ..MusicBrainz::new(fetch)
        }
    }

    /// It answers 503 when it is busy, which passes.
    pub fn ask_patiently(&self, call: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        for wait in [2, 4, 6] {
            match self.ask(call, query) {
                Ok(answer) => return Ok(answer),
                Err(_) => std::thread::sleep(Duration::from_secs(wait)),
            }
        }
        self.ask(call, query)
    }

    pub fn ask(&self, call: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        {
            let mut last = self.last.lock().unwrap_or_else(|p| p.into_inner());
            let waited = last.map_or(self.between, |last| last.elapsed());
            std::thread::sleep(self.between.saturating_sub(waited));
            *last = Some(Instant::now());
        }
        let query = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(query)
            .append_pair("fmt", "json")
            .finish();
        (self.fetch)(&format!("https://musicbrainz.org/ws/2/{call}?{query}")).map_err(|failed| failed.message)
    }
}

pub struct Radar {
    library: PathBuf,
    covers: PathBuf,
    musicbrainz: Arc<MusicBrainz>,
    images: Bytes,
    list: Refreshed,
}

impl Radar {
    pub fn new(data: &Path, library: PathBuf, musicbrainz: Arc<MusicBrainz>, images: Bytes) -> Radar {
        Radar {
            library,
            covers: data.join("radar-covers"),
            musicbrainz,
            images,
            list: Refreshed::new(data.join("radar.json"), GOOD_FOR),
        }
    }

    pub fn answer(self: &Arc<Radar>) -> Value {
        if self.list.starts() {
            let radar = self.clone();
            std::thread::spawn(move || radar.list.finish(radar.build(Local::now().date_naive())));
        }
        self.list.answer(|_| true)
    }

    fn id_of(&self, artist: &Artist) -> Result<Option<String>, String> {
        if artist.id.is_some() {
            return Ok(artist.id.clone());
        }
        let query = format!("artist:\"{}\"", artist.name);
        let found = self.musicbrainz.ask("artist", &[("query", &query), ("limit", "3")])?;
        let artists = found["artists"].as_array().into_iter().flatten();
        let is_them = |found: &&Value| {
            let is_sure = found["score"].as_i64().unwrap_or(0) >= 95;
            is_sure && comparable(found["name"].as_str().unwrap_or("")) == comparable(&artist.name)
        };
        Ok(artists
            .into_iter()
            .find(is_them)
            .and_then(|found| found["id"].as_str())
            .map(String::from))
    }

    fn build(&self, today: NaiveDate) -> Result<Vec<Value>, String> {
        let artists = live(&self.library)
            .and_then(|library| artists(&library))
            .map_err(|e| e.to_string())?;
        let earliest = today.checked_sub_days(Days::new(DAYS_BACK)).unwrap_or(today);
        let latest = today.checked_add_days(Days::new(DAYS_AHEAD)).unwrap_or(today);
        let mut items: Vec<(NaiveDate, i64, Value)> = Vec::new();
        for artist in artists {
            let groups = self.id_of(&artist).and_then(|id| {
                let Some(id) = id else {
                    return Ok(Value::Null);
                };
                let query = [("artist", &*id), ("type", "album|ep|single"), ("limit", "100")];
                self.musicbrainz.ask("release-group", &query)
            });
            let groups = groups.unwrap_or_else(|why| {
                eprintln!("music-server: radar: {why}");
                Value::Null
            });
            for group in groups["release-groups"].as_array().into_iter().flatten() {
                let date = released(group["first-release-date"].as_str().unwrap_or(""));
                let Some(date) = date.filter(|date| (earliest..=latest).contains(date)) else {
                    continue;
                };
                let kinds = group["secondary-types"].as_array().into_iter().flatten();
                let is_other = kinds
                    .filter_map(Value::as_str)
                    .any(|kind| NOT_NEW_MUSIC.contains(&kind));
                let title = group["title"].as_str().unwrap_or("");
                let Some(id) = group["id"].as_str().filter(|_| !is_other) else {
                    continue;
                };
                if artist.albums.contains(&comparable(title)) {
                    continue;
                }
                let item = json!({"id": id, "artist": artist.name, "title": title,
                    "type": group["primary-type"].as_str().unwrap_or("Release"), "date": date.to_string(),
                    "upcoming": date > today, "cover": cover_address(id), "coverPath": format!("v1/radar/{id}/cover"),
                    "plays": artist.plays});
                items.push((date, artist.plays, item));
            }
        }
        items.sort_by_key(|(date, plays, _)| std::cmp::Reverse((*date, *plays)));
        Ok(items.into_iter().map(|(_, _, item)| item).take(MOST_ITEMS).collect())
    }

    /// The archive sends its pictures from an address some networks will not reach, and the apps
    /// already reach this server wherever they are.
    pub fn cover(&self, id: &str) -> std::io::Result<Option<Vec<u8>>> {
        if !RELEASE.is_match(id) {
            return Ok(None);
        }
        let (image, missing) = (
            self.covers.join(format!("{id}.jpg")),
            self.covers.join(format!("{id}.none")),
        );
        if image.exists() {
            return std::fs::read(image).map(Some);
        }
        let asked = missing.metadata().and_then(|file| file.modified()).ok();
        if asked.is_some_and(|asked| asked.elapsed().is_ok_and(|since| since < MISSING_FOR)) {
            return Ok(None);
        }
        std::fs::create_dir_all(&self.covers)?;
        let fetched = (self.images)(&cover_address(id)).ok();
        let Some((_, bytes)) = fetched.filter(|(kind, bytes)| kind.starts_with("image/") && !bytes.is_empty()) else {
            std::fs::write(missing, "")?;
            return Ok(None);
        };
        replace(&image, &bytes)?;
        Ok(Some(bytes))
    }
}

fn cover_address(id: &str) -> String {
    format!("https://coverartarchive.org/release-group/{id}/front-250")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::fetch::Failed;

    fn library(folder: &Path) -> PathBuf {
        let path = folder.join("library.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "create table artist (id text, name text, mbz_artist_id text);
                create table annotation (item_id text, item_type text, play_count int, play_date text);
                create table album (name text, album_artist text, album_artist_id text);
                insert into artist values ('a1', 'Mira Vale', 'mb-a1'), ('a2', 'Volt Hour', '');
                insert into annotation values ('a1', 'artist', 120, '2026-11-03'), ('a2', 'artist', 3, '2026-11-02');
                insert into album values ('Glass Harbor', 'Mira Vale', 'a1');",
            )
            .unwrap();
        path
    }

    fn radar(folder: &Path, asked: Arc<AtomicUsize>) -> Radar {
        let fetch: Fetch = Arc::new(|url| {
            Ok(if url.contains("/artist?") {
                json!({"artists": [{"id": "no", "name": "Volt Hours", "score": 100}, {"id": "mb-a2", "name": "VOLT hour",
                    "score": 97}]})
            } else if url.contains("mb-a2") {
                json!({"release-groups": [{"id": "g7", "title": "Low Voltage", "first-release-date": "2026-10-10"}]})
            } else {
                assert!(url.contains("artist=mb-a1"));
                json!({"release-groups": [
                    {"id": "g1", "title": "Old", "primary-type": "Album", "first-release-date": "2025-04-04"},
                    {"id": "g2", "title": "Glass Harbor (Deluxe Edition)", "first-release-date": "2026-09-01"},
                    {"id": "g3", "title": "Quiet Orbit", "primary-type": "Single", "first-release-date": "2026-10-10"},
                    {"id": "g4", "title": "Live", "secondary-types": ["Live"], "first-release-date": "2026-08-01"},
                    {"id": "g5", "title": "Early Static", "first-release-date": "2026"},
                    {"id": "g6", "title": "Coming Soon", "primary-type": "EP", "first-release-date": "2026-12"}]})
            })
        });
        let images: Bytes = Arc::new(move |url| {
            asked.fetch_add(1, Ordering::Relaxed);
            if url.contains("group/1") {
                return Ok(("image/jpeg".into(), b"jpeg".to_vec()));
            }
            Err(Failed {
                status: Some(404),
                message: "no".into(),
            })
        });
        Radar::new(folder, library(folder), Arc::new(MusicBrainz::at_once(fetch)), images)
    }

    #[test]
    fn only_new_releases_the_library_lacks_are_shown() {
        let folder = tempfile::tempdir().unwrap();
        let radar = radar(folder.path(), Arc::default());
        let items = radar.build(NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()).unwrap();
        let titles: Vec<&str> = items.iter().filter_map(|item| item["title"].as_str()).collect();
        assert_eq!(titles, ["Coming Soon", "Quiet Orbit", "Low Voltage"]);
        assert_eq!(
            items[0],
            json!({"id": "g6", "artist": "Mira Vale", "title": "Coming Soon", "type": "EP", "date": "2026-12-01",
                "upcoming": true, "cover": "https://coverartarchive.org/release-group/g6/front-250",
                "coverPath": "v1/radar/g6/cover", "plays": 120})
        );
    }

    #[test]
    fn covers_are_kept_and_a_missing_one_is_remembered() {
        let folder = tempfile::tempdir().unwrap();
        let asked = Arc::new(AtomicUsize::new(0));
        let radar = radar(folder.path(), asked.clone());
        let (good, bad) = (
            "123915e0-65c6-4d3e-a150-e1c4914f6f31",
            "ff346c66-de17-4a5e-b6df-100880ee0d35",
        );
        for _ in 0..2 {
            assert_eq!(radar.cover(good).unwrap().as_deref(), Some(&b"jpeg"[..]));
            assert_eq!(radar.cover(bad).unwrap(), None);
        }
        assert_eq!(asked.load(Ordering::Relaxed), 2);
        assert_eq!(radar.cover("../../etc/passwd").unwrap(), None);
    }
}
