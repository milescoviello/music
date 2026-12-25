use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::lrclib::{Found, Named, find, has_file, write_beside};
use super::{beside, in_tags, normalised};
use crate::config::Config;
use crate::fetch::Fetch;
use crate::kept::replace;
use crate::library::{self, Snapshot, Track};
use crate::times::now;

const SHORTEST_SECONDS: f64 = 30.0;
/// Longer is a mix or a whole concert, which LRCLIB does not time.
const LONGEST_SECONDS: f64 = 20.0 * 60.0;
const RETRY_AFTER: f64 = 30.0 * 86_400.0;
const FAILURES_TO_STOP: usize = 20;

#[derive(Serialize, Deserialize)]
struct Tried {
    at: f64,
    result: String,
}

fn named(track: &Track) -> Named<'_> {
    Named {
        title: &track.title,
        artist: &track.artist,
        album: &track.album,
        seconds: track.duration,
    }
}

/// One request a recording, not a file: a song in both music folders is asked about once and written
/// beside both copies.
fn recordings<'a>(tracks: &'a [Track], with_lyrics: &HashSet<String>) -> Vec<Vec<&'a Track>> {
    let mut places: HashMap<(String, String, i64), usize> = HashMap::new();
    let mut recordings: Vec<Vec<&Track>> = Vec::new();
    for track in tracks {
        if with_lyrics.contains(&track.id) || !(SHORTEST_SECONDS..=LONGEST_SECONDS).contains(&track.duration) {
            continue;
        }
        let slot = (
            normalised(&track.title),
            normalised(&track.artist),
            track.duration.round_ties_even() as i64,
        );
        let place = *places.entry(slot).or_insert(recordings.len());
        match recordings.get_mut(place) {
            Some(copies) => copies.push(track),
            None => recordings.push(vec![track]),
        }
    }
    recordings
}

pub struct Filling<'a> {
    pub fetch: Fetch,
    pub limit: Option<usize>,
    pub between: Duration,
    pub kept: &'a Path,
}

impl Filling<'_> {
    pub fn run(
        &self,
        tracks: &[Track],
        with_lyrics: &HashSet<String>,
    ) -> Result<BTreeMap<&'static str, usize>, String> {
        let mut tried: BTreeMap<String, Tried> = std::fs::read(self.kept)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let mut wanted = recordings(tracks, with_lyrics);
        let missing = wanted.len();
        wanted.retain(|copies| {
            tried
                .get(&copies[0].id)
                .is_none_or(|last| now() - last.at > RETRY_AFTER)
        });
        wanted.truncate(self.limit.unwrap_or(usize::MAX));
        println!("{missing} songs have no lyrics; asking LRCLIB about {}", wanted.len());
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for (at, copies) in wanted.iter().enumerate() {
            let result = match find(&self.fetch, named(copies[0])) {
                Ok(found) => self.keep(copies, found, &mut counts),
                Err(refused) => {
                    let errors = counts.entry("errors").or_default();
                    *errors += 1;
                    eprintln!("{}: {}", copies[0].id, refused.message);
                    if *errors >= FAILURES_TO_STOP {
                        eprintln!("LRCLIB keeps failing; stopping here");
                        break;
                    }
                    std::thread::sleep(self.between * 5);
                    continue;
                }
            };
            *counts.entry(result).or_default() += 1;
            for track in copies {
                let result = result.to_string();
                tried.insert(track.id.clone(), Tried { at: now(), result });
            }
            if (at + 1) % 100 == 0 {
                self.save(&tried)?;
                println!("{} of {}: {counts:?}", at + 1, wanted.len());
            }
            std::thread::sleep(self.between);
        }
        self.save(&tried)?;
        Ok(counts)
    }

    fn save(&self, tried: &BTreeMap<String, Tried>) -> Result<(), String> {
        let text = serde_json::to_vec(tried).map_err(|e| e.to_string())?;
        replace(self.kept, &text).map_err(|e| format!("{}: {e}", self.kept.display()))
    }

    fn keep(&self, copies: &[&Track], found: Option<Found>, counts: &mut BTreeMap<&str, usize>) -> &'static str {
        let (text, is_timed) = match found {
            None => return "none",
            Some(Found::Instrumental) => return "instrumental",
            Some(Found::Lyrics { text, is_timed }) => (text, is_timed),
        };
        for track in copies {
            let path = Path::new(&track.path);
            let written = has_file(path).and_then(|has| {
                if !has {
                    write_beside(path, &text, named(track))?;
                }
                Ok(())
            });
            if let Err(error) = written {
                *counts.entry("unwritable").or_default() += 1;
                eprintln!("{}: {error}", track.id);
            }
        }
        if is_timed { "timed" } else { "plain" }
    }
}

pub fn fill(config: &Config, fetch: Fetch, limit: Option<usize>, between: Duration) -> Result<(), String> {
    let text = |error: rusqlite::Error| error.to_string();
    let (tracks, tagged) = {
        let snapshot = Snapshot::of(&config.library_db)?;
        let tracks = library::read(&snapshot.connection, config).map_err(text)?;
        (tracks, in_tags(&snapshot.connection).map_err(text)?)
    };
    let mut with_lyrics = HashSet::new();
    beside::each_song(&tracks, tagged, &config.lyric_files(), |song| {
        with_lyrics.insert(song.id);
    })
    .map_err(text)?;
    let filling = Filling {
        fetch,
        limit,
        between,
        kept: &config.data.join("lyrics-fill.json"),
    };
    println!("done: {:?}", filling.run(&tracks, &with_lyrics)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::testing;

    #[test]
    fn one_question_a_recording_written_beside_every_copy_and_not_asked_again() {
        let folder = tempfile::tempdir().unwrap();
        let track = |id: &str, title: &str, duration: f64| Track {
            title: title.into(),
            duration,
            path: folder.path().join(format!("{id}.flac")).display().to_string(),
            ..testing::track(id)
        };
        let tracks = [
            track("a", "Glass Harbor", 200.0),
            track("b", "Glass Harbor!", 200.3),
            track("c", "Pale Orchid", 200.0),
            track("d", "Has Lyrics", 200.0),
            track("e", "Whole Concert", 7200.0),
            track("f", "Intro", 12.0),
        ];
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        let fetch: Fetch = Arc::new(move |url| {
            log.lock().unwrap().push(url.to_string());
            Ok(if url.contains("Glass") {
                json!({"duration": 200, "syncedLyrics": "[00:01.00]First light"})
            } else {
                json!([])
            })
        });
        let filling = Filling {
            fetch,
            limit: None,
            between: Duration::ZERO,
            kept: &folder.path().join("lyrics-fill.json"),
        };
        let run = || filling.run(&tracks, &["d".to_string()].into()).unwrap();
        assert_eq!(run(), BTreeMap::from([("timed", 1), ("none", 1)]));
        assert_eq!(asked.lock().unwrap().len(), 3);
        for id in ["a", "b"] {
            let text = std::fs::read_to_string(folder.path().join(format!("{id}.lrc"))).unwrap();
            assert!(text.contains("First light"));
        }
        assert!(!folder.path().join("c.lrc").exists());
        assert_eq!(run(), BTreeMap::new());
        assert_eq!(asked.lock().unwrap().len(), 3);
    }
}
