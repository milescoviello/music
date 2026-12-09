//! A rolling log of what the app did and what went wrong, readable on the device and
//! sent whole by Send Logs. Port of `App/Core/Diagnostics.swift`.
//!
//! This exists because of how this app is developed: there is no Mac, no simulator and
//! no debugger attached, so when something fails the only evidence is whatever the device
//! can show for itself. It keeps what happened around a failure: network changes,
//! launches, what played and from where, stalls, interruptions. Never any credentials.
//!
//! Kept as JSON Lines, one entry appended per line. The file is cut back to the newest
//! `limit` once it holds `slack` more than that.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// Swift's `Date` is seconds since 2001-01-01 in its JSON; the log keeps that shape so
/// a line written by either app reads in the other.
const APPLE_EPOCH: i64 = 978_307_200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// Seconds since 2001-01-01, as Swift's JSONEncoder writes a Date.
    pub at: f64,
    pub area: String,
    pub message: String,
}

impl Line {
    pub fn new(at: chrono::DateTime<chrono::Utc>, area: &str, message: String) -> Self {
        // Sub-second precision is kept: `lines(after:)` compares strictly newer, and
        // lines recorded in the same second must still sort apart.
        let unix = at.timestamp() as f64 + at.timestamp_subsec_nanos() as f64 / 1e9;
        Self {
            at: unix - APPLE_EPOCH as f64,
            area: area.into(),
            message,
        }
    }

    pub fn time(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        // Swift's Date carries sub-second precision, and `lines(after:)` compares
        // strictly newer, so the fraction is kept, not rounded away.
        let whole = (self.at + APPLE_EPOCH as f64).floor() as i64;
        let nanos = ((self.at + APPLE_EPOCH as f64 - whole as f64) * 1e9).round() as u32;
        chrono::DateTime::from_timestamp(whole, nanos)
    }
}

pub struct Diagnostics {
    url: PathBuf,
    legacy_url: PathBuf,
    limit: usize,
    slack: usize,
    state: Mutex<State>,
}

struct State {
    /// Newest first.
    lines: Vec<Line>,
    /// Entries in the file, which runs oldest first.
    on_disk: usize,
    did_load: bool,
}

impl Diagnostics {
    pub fn new(directory: &Path) -> Self {
        Self::with_limit(directory, 10_000, 2_000)
    }

    pub fn with_limit(directory: &Path, limit: usize, slack: usize) -> Self {
        Self {
            url: directory.join("diagnostics.jsonl"),
            legacy_url: directory.join("diagnostics.json"),
            limit,
            slack,
            state: Mutex::new(State {
                lines: Vec::new(),
                on_disk: 0,
                did_load: false,
            }),
        }
    }

    pub fn record(&self, area: &str, message: &str) {
        if let Some(forward) = FORWARD.get() {
            forward(area, &redact(message));
            return;
        }
        let line = Line::new(chrono::Utc::now(), area, redact(message));
        let mut state = self.state.lock().unwrap();
        Self::load_once(&self.url, &self.legacy_url, self.limit, &mut state);
        state.lines.insert(0, line.clone());
        if state.lines.len() > self.limit {
            state.lines.truncate(self.limit);
        }
        if state.on_disk >= self.limit + self.slack {
            // Cut back: the whole log, newest lines oldest first, in place of the file.
            Self::rewrite(&self.url, &state.lines);
            state.on_disk = state.lines.len();
        } else {
            Self::append(&self.url, &line);
            state.on_disk += 1;
        }
    }

    /// Newest first.
    pub fn recent(&self) -> Vec<Line> {
        let mut state = self.state.lock().unwrap();
        Self::load_once(&self.url, &self.legacy_url, self.limit, &mut state);
        state.lines.clone()
    }

    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        state.lines = Vec::new();
        state.on_disk = 0;
        let _ = std::fs::remove_file(&self.url);
    }

    /// Plain text, oldest first, for sharing or reading aloud: the newest lines that fit
    /// in `bytes`, which keeps a Send Logs report under what the server takes.
    pub fn export(&self, bytes: usize) -> String {
        let lines = self.recent();
        let mut budget = bytes as i64;
        let mut kept: Vec<&Line> = Vec::new();
        for line in &lines {
            budget -= line.message.len() as i64 + line.area.len() as i64 + 20;
            if budget < 0 {
                break;
            }
            kept.push(line);
        }
        Self::text(kept.into_iter().rev())
    }

    /// Oldest first: every line logged after `date` (all of them without one), as many as
    /// fit in `bytes`, oldest kept first so that what does not fit goes in the next
    /// piece.
    pub fn lines_after(&self, date: Option<chrono::DateTime<chrono::Utc>>, bytes: usize) -> Vec<Line> {
        let lines = self.recent();
        // Newest first in memory: the run of lines newer than `date`, turned oldest first.
        let mut newer: Vec<Line> = lines
            .iter()
            .take_while(|line| match date {
                Some(mark) => line.time().is_some_and(|t| t > mark),
                None => true,
            })
            .cloned()
            .collect();
        newer.reverse();
        let mut budget = bytes as i64;
        let mut kept: Vec<Line> = Vec::new();
        for line in newer {
            budget -= line.message.len() as i64 + line.area.len() as i64 + 20;
            // At least one, or a single huge line would hold everything after it back.
            if budget < 0 && !kept.is_empty() {
                break;
            }
            kept.push(line);
        }
        kept
    }

    /// "12-04 08:15:02  [area]  message", a line each, in the order given, in the device's
    /// own zone, as the phone writes its log.
    pub fn text(lines: impl IntoIterator<Item = impl std::borrow::Borrow<Line>>) -> String {
        Self::text_in(lines, crate::log_report::default_zone())
    }

    pub fn text_in(lines: impl IntoIterator<Item = impl std::borrow::Borrow<Line>>, zone: chrono_tz::Tz) -> String {
        lines
            .into_iter()
            .map(|line| {
                let line = line.borrow();
                let when = line
                    .time()
                    .map(|t| t.with_timezone(&zone).format("%m-%d %H:%M:%S").to_string())
                    .unwrap_or_else(|| "?".into());
                format!("{when}  [{}]  {}", line.area, line.message)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn load_once(url: &Path, legacy: &Path, limit: usize, state: &mut State) {
        if state.did_load {
            return;
        }
        state.did_load = true;
        if let Ok(text) = std::fs::read_to_string(url) {
            let stored: Vec<Line> = text
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect();
            state.on_disk = stored.len();
            let mut lines: Vec<Line> = stored.into_iter().rev().collect();
            if lines.len() > limit {
                lines.truncate(limit);
            }
            state.lines = lines;
        }
        if let Ok(data) = std::fs::read(legacy) {
            // All older than anything in the new file.
            if let Ok(mut older) = serde_json::from_slice::<Vec<Line>>(&data) {
                state.lines.append(&mut older);
                if state.lines.len() > limit {
                    state.lines.truncate(limit);
                }
            }
            Self::rewrite(url, &state.lines);
            let _ = std::fs::remove_file(legacy);
        }
        if state.lines.len() > limit {
            state.lines.truncate(limit);
        }
    }

    fn append(url: &Path, line: &Line) {
        let Ok(mut encoded) = serde_json::to_string(line) else {
            return;
        };
        encoded.push('\n');
        use std::io::Write;
        // A missing file is created; a file that went is rewritten from memory on the
        // next cut-back.
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).create(true).open(url) {
            let _ = file.write_all(encoded.as_bytes());
        }
    }

    /// The log as it is in memory, in place of the file: newest lines oldest first.
    fn rewrite(url: &Path, lines: &[Line]) {
        let mut data = String::new();
        for line in lines.iter().rev() {
            if let Ok(encoded) = serde_json::to_string(line) {
                data.push_str(&encoded);
                data.push('\n');
            }
        }
        let _ = std::fs::write(url, data);
    }
}

/// Strips the query string from any URL in a message. Subsonic puts the username and an
/// auth token in every request, so an unredacted URL in a shareable log would hand them
/// out.
pub fn redact(message: &str) -> String {
    static QUERY: OnceLock<regex::Regex> = OnceLock::new();
    let query = QUERY.get_or_init(|| regex::Regex::new(r"\?\S*").unwrap());
    query.replace_all(message, "?…").to_string()
}

/// "0.4s", "42s", "2m10s", "1h03m".
pub fn duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "?".into();
    }
    if seconds < 10.0 {
        return format!("{seconds:.1}s");
    }
    let whole = seconds.round() as i64;
    if whole < 60 {
        return format!("{whole}s");
    }
    if whole < 3600 {
        return format!("{}m{:02}s", whole / 60, whole % 60);
    }
    format!("{}h{:02}m", whole / 3600, whole / 60 % 60)
}

static SHARED: OnceLock<std::sync::Arc<Diagnostics>> = OnceLock::new();

/// What takes a line (area, message) instead of the file.
type Forward = Box<dyn Fn(&str, &str) + Send + Sync>;

static FORWARD: OnceLock<Forward> = OnceLock::new();

/// Where the log's lines go instead of the file: on the phone the Swift side keeps the log,
/// shows it and sends it, and rewrites its file from what it holds, so lines appended beside
/// it were never seen and were wiped. Set once, before the engine starts.
pub fn forward_to(forward: impl Fn(&str, &str) + Send + Sync + 'static) {
    let _ = FORWARD.set(Box::new(forward));
}

/// The app's log, for code with no handle on the app (Swift: `Diagnostics.shared`). The
/// first set wins; recording before it is set goes nowhere.
pub fn set_shared(diagnostics: std::sync::Arc<Diagnostics>) {
    let _ = SHARED.set(diagnostics);
}

pub fn record_shared(area: &str, message: &str) {
    if let Some(d) = SHARED.get() {
        d.record(area, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_written_in_the_zone_given() {
        let at = chrono::DateTime::parse_from_rfc3339("2026-12-09T17:39:15Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let line = Line::new(at, "app", "launched".into());
        assert_eq!(
            Diagnostics::text_in([line], chrono_tz::Tz::America__Los_Angeles),
            "12-09 09:39:15  [app]  launched"
        );
    }

    fn temp_folder(name: &str) -> PathBuf {
        let url = std::env::temp_dir().join(format!("diagnostics-{name}-{}", uuid()));
        std::fs::create_dir_all(&url).unwrap();
        url
    }

    fn uuid() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        format!("{:?}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos())
    }

    fn lines_in(folder: &Path) -> Vec<String> {
        std::fs::read_to_string(folder.join("diagnostics.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    #[test]
    fn what_is_recorded_is_there_after_a_launch() {
        let folder = temp_folder("launch");
        let first = Diagnostics::new(&folder);
        first.record("network", "now wifi");
        first.record("cache", "failed");

        let relaunched = Diagnostics::new(&folder).recent();
        let messages: Vec<&str> = relaunched.iter().map(|l| l.message.as_str()).collect();
        assert_eq!(messages, ["failed", "now wifi"]);
        assert_eq!(lines_in(&folder).len(), 2);
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn the_file_is_cut_back_to_the_newest() {
        let folder = temp_folder("cut");
        let log = Diagnostics::with_limit(&folder, 3, 2);
        for index in 1..=10 {
            log.record("test", &index.to_string());
        }
        let messages: Vec<String> = log.recent().iter().map(|l| l.message.clone()).collect();
        assert_eq!(messages, ["10", "9", "8"]);
        assert!(lines_in(&folder).len() <= 5);
        let relaunched = Diagnostics::with_limit(&folder, 3, 2).recent();
        let messages: Vec<String> = relaunched.iter().map(|l| l.message.clone()).collect();
        assert_eq!(messages, ["10", "9", "8"]);
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn the_old_log_is_carried_over() {
        let folder = temp_folder("legacy");
        let older = vec![
            Line {
                at: 200.0 - APPLE_EPOCH as f64,
                area: "cache".into(),
                message: "newer".into(),
            },
            Line {
                at: 100.0 - APPLE_EPOCH as f64,
                area: "cache".into(),
                message: "older".into(),
            },
        ];
        std::fs::write(folder.join("diagnostics.json"), serde_json::to_string(&older).unwrap()).unwrap();

        let log = Diagnostics::new(&folder);
        log.record("app", "launched");
        let messages: Vec<String> = log.recent().iter().map(|l| l.message.clone()).collect();
        assert_eq!(messages, ["launched", "newer", "older"]);
        assert!(!folder.join("diagnostics.json").exists());
        let again: Vec<String> = Diagnostics::new(&folder)
            .recent()
            .iter()
            .map(|l| l.message.clone())
            .collect();
        assert_eq!(again, ["launched", "newer", "older"]);
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn clearing_empties_the_file_too() {
        let folder = temp_folder("clear");
        let log = Diagnostics::new(&folder);
        log.record("test", "one");
        log.clear();
        log.record("test", "two");
        let messages: Vec<String> = Diagnostics::new(&folder)
            .recent()
            .iter()
            .map(|l| l.message.clone())
            .collect();
        assert_eq!(messages, ["two"]);
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn what_is_new_since_a_mark() {
        let folder = temp_folder("mark");
        let log = Diagnostics::new(&folder);
        for index in 1..=5 {
            log.record("test", &index.to_string());
        }
        let all = log.lines_after(None, 600_000);
        let messages: Vec<String> = all.iter().map(|l| l.message.clone()).collect();
        assert_eq!(messages, ["1", "2", "3", "4", "5"]);
        assert_eq!(
            log.lines_after(all[2].time(), 600_000)
                .iter()
                .map(|l| l.message.clone())
                .collect::<Vec<_>>(),
            ["4", "5"]
        );
        assert!(log.lines_after(all[4].time(), 600_000).is_empty());
        // A small piece: the oldest first, the rest for the next one.
        assert_eq!(
            log.lines_after(None, 50)
                .iter()
                .map(|l| l.message.clone())
                .collect::<Vec<_>>(),
            ["1", "2"]
        );
        // Never nothing while there is something, however small the piece.
        assert_eq!(
            log.lines_after(None, 1)
                .iter()
                .map(|l| l.message.clone())
                .collect::<Vec<_>>(),
            ["1"]
        );
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn send_logs_takes_the_newest_that_fit() {
        let folder = temp_folder("send");
        let log = Diagnostics::new(&folder);
        for index in 1..=5 {
            log.record("test", &index.to_string());
        }
        let text = log.export(75);
        assert!(text.ends_with("[test]  5"), "{text}");
        assert!(!text.contains("[test]  1"), "{text}");
        assert_eq!(text.lines().count(), 3);
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn no_token_in_a_url() {
        let folder = temp_folder("redact");
        let log = Diagnostics::new(&folder);
        log.record(
            "stream",
            "http://server/rest/stream.view?u=someone&t=secret&s=salt failed",
        );
        assert_eq!(log.recent()[0].message, "http://server/rest/stream.view?… failed");
        assert!(!lines_in(&folder).join("").contains("secret"));
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn how_long() {
        assert_eq!(duration(0.42), "0.4s");
        assert_eq!(duration(42.0), "42s");
        assert_eq!(duration(130.0), "2m10s");
        assert_eq!(duration(936.0), "15m36s");
        assert_eq!(duration(3780.0), "1h03m");
        assert_eq!(duration(-1.0), "?");
    }
}
