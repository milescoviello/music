use std::path::PathBuf;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use serde_yaml_ng::Value as Yaml;

use super::Milliseconds;
use super::lrclib::{Recording, TOLERANCE_SECONDS, searched, spellings};
use crate::fetch::Fetch;
use crate::reply::Refused;
use crate::times::now;

const RETRY_AFTER: f64 = 30.0 * 86_400.0;
const MOST_LINES: usize = 2000;
const A_DAY: Milliseconds = 24 * 3_600_000;

const SCHEMA: &str = "
create table if not exists words (id text primary key, at real not null, lines text);
create table if not exists manual (id text primary key, at real not null, lines text not null);
create table if not exists line_timing (id text primary key, at real not null, source text not null);
";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Word {
    start: Milliseconds,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<Milliseconds>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimedLine {
    start: Milliseconds,
    end: Milliseconds,
    text: String,
    words: Vec<Word>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineSource {
    Manual,
    Lrclib,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Sources {
    lines: Option<String>,
    words: Option<&'static str>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LyricsFile {
    lines: Option<Vec<FileLine>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FileLine {
    start_ms: Option<f64>,
    end_ms: Option<f64>,
    text: Yaml,
    words: Option<Vec<FileWord>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FileWord {
    start_ms: Option<f64>,
    text: Yaml,
}

/// YAML reads a line that is only a year, or "true", as something other than text.
fn text(value: &Yaml) -> String {
    match value {
        Yaml::String(text) => text.clone(),
        Yaml::Number(number) => number.to_string(),
        Yaml::Bool(value) => value.to_string(),
        _ => String::new(),
    }
}

fn parsed(file: &str) -> Vec<TimedLine> {
    let file: LyricsFile = serde_yaml_ng::from_str(file).unwrap_or_default();
    let lines = file.lines.into_iter().flatten();
    lines
        .filter_map(|line| {
            let words: Vec<Word> = line
                .words
                .into_iter()
                .flatten()
                .filter_map(|word| {
                    Some(Word {
                        start: word.start_ms? as i64,
                        text: text(&word.text),
                        end: None,
                    })
                })
                .collect();
            let last = words.last()?.start;
            Some(TimedLine {
                start: line.start_ms? as i64,
                end: line.end_ms.filter(|end| *end != 0.0).map_or(last, |end| end as i64),
                text: text(&line.text),
                words,
                source: None,
            })
        })
        .collect()
}

pub struct WordTimings {
    path: PathBuf,
    fetch: Fetch,
}

impl WordTimings {
    pub fn open(path: PathBuf, fetch: Fetch) -> rusqlite::Result<WordTimings> {
        let timings = WordTimings { path, fetch };
        timings.connection()?.execute_batch(SCHEMA)?;
        Ok(timings)
    }

    fn connection(&self) -> rusqlite::Result<Connection> {
        let connection = Connection::open(&self.path)?;
        connection.busy_timeout(Duration::from_secs(10))?;
        Ok(connection)
    }

    pub fn save_manual(&self, id: &str, lines: Vec<TimedLine>) -> Result<(), Refused> {
        let marked: Vec<TimedLine> = lines
            .into_iter()
            .map(|line| TimedLine {
                source: Some("manual"),
                ..line
            })
            .collect();
        self.connection()?.execute(
            "insert or replace into manual (id, at, lines) values (?, ?, ?)",
            params![id, now(), written(&marked)?],
        )?;
        Ok(())
    }

    /// Lines timed by hand are marked, so the aligner leaves them alone.
    pub fn set_line_source(&self, id: &str, source: Option<LineSource>) -> rusqlite::Result<()> {
        let connection = self.connection()?;
        let Some(source) = source else {
            connection.execute("delete from line_timing where id = ?", [id])?;
            return Ok(());
        };
        let source = match source {
            LineSource::Manual => "manual",
            LineSource::Lrclib => "lrclib",
        };
        connection.execute(
            "insert or replace into line_timing (id, at, source) values (?, ?, ?)",
            params![id, now(), source],
        )?;
        Ok(())
    }

    pub fn sources(&self, id: &str) -> rusqlite::Result<Sources> {
        let connection = self.connection()?;
        let has = |query: &str| connection.prepare(query)?.exists([id]);
        let lines = connection
            .query_row("select source from line_timing where id = ?", [id], |row| row.get(0))
            .optional()?;
        let words = if has("select 1 from manual where id = ?")? {
            Some("manual")
        } else if has("select 1 from words where id = ? and lines is not null")? {
            Some("lrclib")
        } else {
            None
        };
        Ok(Sources { lines, words })
    }

    pub fn answer(&self, id: &str, title: &str, artist: &str, seconds: f64) -> Result<Option<Box<RawValue>>, Refused> {
        let connection = self.connection()?;
        let manual: Option<String> = connection
            .query_row("select lines from manual where id = ?", [id], |row| row.get(0))
            .optional()?;
        if let Some(lines) = manual {
            return Ok(Some(raw(lines)?));
        }
        let kept: Option<(f64, Option<String>)> = connection
            .query_row("select at, lines from words where id = ?", [id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        match kept {
            Some((_, Some(lines))) => return Ok(Some(raw(lines)?)),
            Some((at, None)) if now() - at < RETRY_AFTER => return Ok(None),
            _ => {}
        }
        let found = self.find(title, artist, seconds)?;
        let lines = found.map(|lines| written(&lines)).transpose()?;
        connection.execute(
            "insert or replace into words (id, at, lines) values (?, ?, ?)",
            params![id, now(), lines],
        )?;
        lines.map(raw).transpose()
    }

    fn find(&self, title: &str, artist: &str, seconds: f64) -> Result<Option<Vec<TimedLine>>, Refused> {
        for title in spellings(title) {
            let mut near: Vec<Recording> = searched(&self.fetch, &title, artist)?;
            near.retain(|recording| {
                recording.has_word_sync == Some(true)
                    && (seconds == 0.0 || (recording.duration.unwrap_or(0.0) - seconds).abs() <= TOLERANCE_SECONDS)
            });
            near.sort_by(|a, b| a.apart(seconds).total_cmp(&b.apart(seconds)));
            let timed = near.iter().filter_map(|recording| recording.lyricsfile.as_deref());
            if let Some(lines) = timed.map(parsed).find(|lines| !lines.is_empty()) {
                return Ok(Some(lines));
            }
        }
        Ok(None)
    }
}

fn written(lines: &[TimedLine]) -> Result<String, Refused> {
    serde_json::to_string(lines).map_err(|e| Refused::new(500, e.to_string()))
}

fn raw(lines: String) -> Result<Box<RawValue>, Refused> {
    RawValue::from_string(lines).map_err(|e| Refused::new(500, e.to_string()))
}

pub fn checked(lines: &Value) -> Result<Vec<TimedLine>, Refused> {
    let refused = |why: &str| Refused::new(400, why);
    let time = |value: &Value| {
        value
            .as_i64()
            .filter(|time| (0..=A_DAY).contains(time))
            .ok_or_else(|| refused("times must be whole milliseconds"))
    };
    let word = |word: &Value| {
        let text = word["text"]
            .as_str()
            .ok_or_else(|| refused("each word needs text and a start"))?;
        Ok(Word {
            start: time(&word["start"])?,
            text: text.into(),
            end: Some(&word["end"]).filter(|end| !end.is_null()).map(time).transpose()?,
        })
    };
    let lines = lines
        .as_array()
        .filter(|lines| !lines.is_empty() && lines.len() <= MOST_LINES)
        .ok_or_else(|| refused("lines must be a list of up to 2000 lines"))?;
    let mut kept = Vec::with_capacity(lines.len());
    for line in lines {
        let (Some(text), Some(words)) = (line["text"].as_str(), line["words"].as_array()) else {
            return Err(refused("each line needs text and words"));
        };
        let words: Vec<Word> = words.iter().map(word).collect::<Result<_, Refused>>()?;
        if !words.is_empty() {
            kept.push(TimedLine {
                start: time(&line["start"])?,
                end: time(&line["end"])?,
                text: text.into(),
                words,
                source: None,
            });
        }
    }
    if kept.is_empty() {
        return Err(refused("no timed words"));
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    const FILE: &str = "\
version: '1.0'
lines:
- text: First light
  start_ms: 1000
  end_ms: 2500
  words:
  - text: 'First '
    start_ms: 1000
  - text: light
    start_ms: 1600
- text: 1999
  start_ms: 3000
  words:
  - {text: 1999, start_ms: 3000}
- text: No words
  start_ms: 5000
";

    fn timings(folder: &tempfile::TempDir, answers: Value) -> (WordTimings, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let fetch: Fetch = Arc::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(answers.clone())
        });
        let path = folder.path().join("word-timings.db");
        (WordTimings::open(path, fetch).unwrap(), asked)
    }

    fn record(seconds: f64, file: &str) -> Value {
        json!({"duration": seconds, "hasWordSync": true, "lyricsfile": file})
    }

    #[test]
    fn words_are_asked_for_once_and_matched_by_length() {
        let folder = tempfile::tempdir().unwrap();
        let answers = json!([
            record(180.0, "lines: []"),
            record(201.0, "lines: ["),
            record(202.0, FILE)
        ]);
        let (timings, asked) = timings(&folder, answers);
        let expected = r#"[{"start":1000,"end":2500,"text":"First light","words":[{"start":1000,"text":"First "},{"start":1600,"text":"light"}]},{"start":3000,"end":3000,"text":"1999","words":[{"start":3000,"text":"1999"}]}]"#;
        for _ in 0..2 {
            let found = timings
                .answer("a", "Glass Harbor", "The Lanterns", 200.0)
                .unwrap()
                .unwrap();
            assert_eq!(found.get(), expected);
        }
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        assert!(timings.answer("b", "Song (Live)", "Band", 90.0).unwrap().is_none());
        assert!(timings.answer("b", "Song (Live)", "Band", 90.0).unwrap().is_none());
        assert_eq!(asked.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn words_timed_by_hand_come_first_and_say_so() {
        let folder = tempfile::tempdir().unwrap();
        let (timings, _) = timings(&folder, json!([record(200.0, FILE)]));
        let words = |id: &str| timings.answer(id, "Glass Harbor", "The Lanterns", 200.0).unwrap();
        let sources = |id: &str| {
            let sources = timings.sources(id).unwrap();
            (sources.lines, sources.words)
        };
        assert_eq!(sources("a"), (None, None));
        words("a");
        assert_eq!(sources("a"), (None, Some("lrclib")));
        let lines = json!([{"start": 0, "end": 900, "text": "Hi", "words": [{"start": 0, "end": 800, "text": "Hi"}]}]);
        timings.save_manual("a", checked(&lines).unwrap()).unwrap();
        timings.set_line_source("a", Some(LineSource::Manual)).unwrap();
        let found: Value = serde_json::from_str(words("a").unwrap().get()).unwrap();
        assert_eq!(
            (&found[0]["source"], &found[0]["words"][0]["end"]),
            (&json!("manual"), &json!(800))
        );
        assert_eq!(sources("a"), (Some("manual".into()), Some("manual")));
        timings.set_line_source("a", Some(LineSource::Lrclib)).unwrap();
        assert_eq!(sources("a").0.as_deref(), Some("lrclib"));
        timings.set_line_source("a", None).unwrap();
        assert_eq!(sources("a").0, None);
    }

    #[test]
    fn lines_timed_by_hand_are_checked() {
        let line = |start: Value, words: Value| json!([{"start": start, "end": 9, "text": "x", "words": words}]);
        let word = json!([{"start": 1, "text": "x"}]);
        assert_eq!(checked(&line(json!(1), word.clone())).unwrap().len(), 1);
        for wrong in [
            json!([]),
            json!("x"),
            json!([{"text": "x"}]),
            line(json!(1.5), word.clone()),
            line(json!(-1), word.clone()),
            line(json!(true), word.clone()),
            line(json!(1), json!([])),
            line(json!(1), json!([{"start": 90_000_000, "text": "x"}])),
            line(json!(1), json!([{"start": 1}])),
        ] {
            assert_eq!(checked(&wrong).unwrap_err().status, 400, "{wrong}");
        }
    }
}
