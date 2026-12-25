mod model;
mod packages;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use self::packages::Packages;
use crate::kept::replace;
use crate::names::casefold;
use crate::reply::{Refused, Reply};

const MOST_LINES: usize = 400;
/// Few enough that the model finishes them on a slow machine.
const LINES_AT_ONCE: usize = 12;
const FAILURE_KEPT: Duration = Duration::from_secs(600);

type Ask = Arc<dyn Fn(&str, &[String]) -> Result<Vec<String>, String> + Send + Sync>;
type Draft = Arc<dyn Fn(&str, &[String]) -> Result<Option<Vec<String>>, String> + Send + Sync>;

struct Work {
    key: String,
    language: String,
    lines: Vec<String>,
}

#[derive(Default)]
struct Waiting {
    pending: HashSet<String>,
    failed: HashMap<String, (Instant, String)>,
}

pub struct Translations {
    folder: PathBuf,
    songs: PathBuf,
    draft: Draft,
    work: Sender<Work>,
    waiting: Arc<Mutex<Waiting>>,
}

#[derive(Deserialize)]
struct WholeSong {
    source: Vec<String>,
    english: Vec<Option<String>>,
    notes: Option<Vec<Option<String>>>,
    engine: Option<String>,
    language: Option<String>,
}

pub struct Asked<'a> {
    pub language: &'a str,
    pub lines: &'a [String],
    pub song: Option<&'a str>,
    /// For the apps keeping every downloaded song's lyrics, which would otherwise set the model going
    /// on hundreds of songs nobody has opened.
    pub made_only: bool,
}

fn locked(waiting: &Mutex<Waiting>) -> MutexGuard<'_, Waiting> {
    waiting.lock().unwrap_or_else(|p| p.into_inner())
}

fn key(language: &str, lines: &[String]) -> String {
    let quoted = |text: &str| Value::from(text).to_string();
    let lines: Vec<String> = lines.iter().map(|line| quoted(line)).collect();
    let text = format!("[{}, [{}]]", quoted(language), lines.join(", "));
    sha1_smol::Sha1::from(text).digest().to_string()
}

fn comparable(line: &str) -> String {
    casefold(line)
        .chars()
        .filter(|letter| letter.is_alphanumeric())
        .collect()
}

fn read_lines(path: &Path) -> Result<Option<Vec<String>>, Refused> {
    match std::fs::read(path) {
        Ok(text) => serde_json::from_slice(&text)
            .map(Some)
            .map_err(|e| Refused::new(500, format!("{}: {e}", path.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_lines(path: &Path, lines: &[String]) -> std::io::Result<()> {
    replace(path, json!(lines).to_string().as_bytes())
}

impl Translations {
    pub fn new(data: &Path, ollama: &str, model: &str) -> std::io::Result<Translations> {
        let packages = Arc::new(Packages::new(data.join("argos")));
        let model = model::Model::new(ollama, model);
        Translations::with(
            data,
            Arc::new(move |language, lines| packages.translate(language, lines)),
            Arc::new(move |language, lines| model.translate(language, lines)),
            wait_for_quiet,
        )
    }

    fn with(data: &Path, draft: Draft, ask: Ask, wait: fn()) -> std::io::Result<Translations> {
        let (work, queue) = channel();
        let translations = Translations {
            folder: data.join("translations"),
            songs: data.join("song-translations"),
            draft,
            work,
            waiting: Arc::default(),
        };
        std::fs::create_dir_all(&translations.folder)?;
        std::fs::create_dir_all(&translations.songs)?;
        let (folder, waiting) = (translations.folder.clone(), translations.waiting.clone());
        std::thread::spawn(move || work_through(&queue, &folder, &waiting, &ask, wait));
        Ok(translations)
    }

    fn whole_song(&self, song: &str) -> Option<WholeSong> {
        let is_a_name = !song.is_empty() && !song.contains('/') && !song.starts_with('.');
        let text = std::fs::read(self.songs.join(format!("{song}.json"))).ok()?;
        serde_json::from_slice(&text).ok().filter(|_| is_a_name)
    }

    pub fn language_of(&self, song: &str) -> Option<String> {
        self.whole_song(song)?.language
    }

    /// By the lines' words, so the app can ask for only the lines it needs, in any order and with
    /// choruses repeated.
    fn in_the_song(&self, song: &str, lines: &[String]) -> Option<Value> {
        let made = self.whole_song(song)?;
        let notes = made.notes.unwrap_or_default();
        let mut by_words: HashMap<String, (Option<&str>, Option<&str>)> = HashMap::new();
        for (at, (line, english)) in made.source.iter().zip(&made.english).enumerate() {
            let note = notes.get(at).and_then(|note| note.as_deref());
            by_words.entry(comparable(line)).or_insert((english.as_deref(), note));
        }
        let mut answers = Vec::with_capacity(lines.len());
        let mut noted = Vec::with_capacity(lines.len());
        for line in lines {
            let words = comparable(line);
            let (english, note) = if words.is_empty() {
                (None, None)
            } else {
                *by_words.get(&words)?
            };
            answers.push(english.filter(|english| !english.is_empty()).unwrap_or(line));
            noted.push(note.filter(|note| !note.is_empty()));
        }
        let engine = made.engine.unwrap_or_else(|| "song".into());
        let mut answer = json!({"lines": answers, "engine": engine});
        if noted.iter().any(Option::is_some) {
            answer["notes"] = json!(noted);
        }
        Some(answer)
    }

    pub fn answer(&self, asked: Asked) -> Result<Reply, Refused> {
        let Asked { language, lines, .. } = asked;
        if lines.is_empty() || lines.len() > MOST_LINES {
            return Err(Refused::new(400, "between 1 and 400 lines of text"));
        }
        if let Some(found) = asked.song.and_then(|song| self.in_the_song(song, lines)) {
            return Ok(Reply::json(200, &found));
        }
        let key = key(language, lines);
        if let Some(lines) = read_lines(&self.folder.join(format!("{key}.json")))? {
            return Ok(Reply::json(200, &json!({"lines": lines})));
        }
        if asked.made_only {
            return Err(Refused::new(404, "no translation made yet"));
        }
        let path = self.folder.join(format!("{key}.draft.json"));
        let mut draft = read_lines(&path)?;
        if draft.is_none() {
            draft = (self.draft)(language, lines).unwrap_or_else(|error| {
                eprintln!("music-server: could not draft a translation: {error}");
                None
            });
            if let Some(lines) = &draft {
                write_lines(&path, lines)?;
            }
        }
        if let Some((_, why)) = self.recent_failure(&key).filter(|_| draft.is_none()) {
            return Err(Refused::new(503, why));
        }
        self.enqueue(key, language, lines);
        Ok(match draft {
            Some(lines) => Reply::json(200, &json!({"lines": lines, "draft": true})),
            None => Reply::json(202, &json!({"status": "translating"})),
        })
    }

    fn recent_failure(&self, key: &str) -> Option<(Instant, String)> {
        let failure = locked(&self.waiting).failed.get(key).cloned();
        failure.filter(|(at, _)| at.elapsed() < FAILURE_KEPT)
    }

    fn enqueue(&self, key: String, language: &str, lines: &[String]) {
        if self.recent_failure(&key).is_some() || !locked(&self.waiting).pending.insert(key.clone()) {
            return;
        }
        let work = Work {
            key,
            language: language.into(),
            lines: lines.to_vec(),
        };
        if self.work.send(work).is_err() {
            eprintln!("music-server: the translations have stopped");
        }
    }
}

/// On a busy machine the model runs on the processor, a word every few seconds, and takes it from
/// everything else.
fn wait_for_quiet() {
    let cores = std::thread::available_parallelism().map_or(4.0, |cores| cores.get() as f64);
    let load = || -> Option<f64> {
        let text = std::fs::read_to_string("/proc/loadavg").ok()?;
        text.split(' ').next()?.parse().ok()
    };
    while load().is_some_and(|load| load >= cores / 2.0) {
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn work_through(queue: &Receiver<Work>, folder: &Path, waiting: &Mutex<Waiting>, ask: &Ask, wait: fn()) {
    while let Ok(work) = queue.recv() {
        wait();
        let started = Instant::now();
        let made = work
            .lines
            .chunks(LINES_AT_ONCE)
            .map(|lines| ask(&work.language, lines))
            .collect::<Result<Vec<_>, String>>()
            .and_then(|lines| {
                let path = folder.join(format!("{}.json", work.key));
                write_lines(&path, &lines.concat()).map_err(|e| e.to_string())
            });
        let mut waiting = locked(waiting);
        match made {
            Ok(()) => {
                _ = std::fs::remove_file(folder.join(format!("{}.draft.json", work.key)));
                let took = started.elapsed().as_secs();
                eprintln!("music-server: translated {} lines in {took} s", work.lines.len());
            }
            Err(why) => {
                eprintln!("music-server: could not translate {} lines: {why}", work.lines.len());
                waiting.failed.insert(work.key.clone(), (Instant::now(), why));
            }
        }
        waiting.pending.remove(&work.key);
    }
}

#[cfg(test)]
mod tests;
