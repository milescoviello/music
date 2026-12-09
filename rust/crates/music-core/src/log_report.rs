//! What Send Logs sends: what the app was doing and what has gone wrong, as one plain-text
//! report, kept on the server so a bug can be looked into without the device in hand.
//!
//! Built from values rather than from the app's state, so it is tested on its own; the
//! engine fills it in. Like the failure log it carries, it never holds the password, the
//! auth token or a request's query. (Swift: `LogReport`, `UnsentLogs`.)

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use crate::sonic::{SonicError, SonicErrorKind};

/// The device's zone, as Swift's `.current`: `TZ`, else the system's own (`/etc/timezone`,
/// else where `/etc/localtime` links to), else UTC. A desktop session seldom sets `TZ`, and
/// its log was in UTC beside the phone's local time.
pub fn default_zone() -> Tz {
    let named = std::fs::read_to_string("/etc/timezone").ok();
    let linked = std::fs::read_link("/etc/localtime").ok();
    zone_from(std::env::var("TZ").ok().as_deref(), named.as_deref(), linked.as_deref())
}

/// The zone from `TZ`, the timezone file's name, or the localtime link's target, in that order.
pub fn zone_from(tz: Option<&str>, timezone_file: Option<&str>, localtime_link: Option<&Path>) -> Tz {
    let from_link = localtime_link.and_then(|link| {
        let text = link.to_string_lossy();
        text.split_once("zoneinfo/").map(|(_, name)| name.to_string())
    });
    [
        tz.map(str::to_string),
        timezone_file.map(|name| name.trim().to_string()),
        from_link,
    ]
    .into_iter()
    .flatten()
    .find_map(|name| name.trim_start_matches(':').parse::<Tz>().ok())
    .unwrap_or(Tz::UTC)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub value: String,
}

impl Row {
    pub fn new(label: &str, value: &str) -> Self {
        Self {
            label: label.to_string(),
            value: value.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub rows: Vec<Row>,
}

impl Section {
    pub fn new(title: &str, rows: Vec<Row>) -> Self {
        Self {
            title: title.to_string(),
            rows,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogReport {
    pub sent_at: DateTime<Utc>,
    /// The build, as Settings shows it.
    pub app: String,
    pub system: String,
    /// What the person sending it says went wrong.
    pub note: String,
    pub sections: Vec<Section>,
    /// `Diagnostics.export()`: the log, oldest first.
    pub log: String,
}

impl LogReport {
    /// The name the server keeps it under: the platform, and on Linux which machine.
    pub fn source() -> String {
        let host = std::fs::read_to_string("/etc/hostname")
            .ok()
            .or_else(|| std::env::var("HOSTNAME").ok())
            .unwrap_or_default();
        let host = host.trim().split('.').next().unwrap_or("").to_string();
        if host.is_empty() {
            "linux-unknown".to_string()
        } else {
            format!("linux-{host}")
        }
    }

    /// The platform and its version, as one line.
    pub fn current_system() -> String {
        let version = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| {
                text.lines().find(|line| line.starts_with("PRETTY_NAME=")).map(|line| {
                    line.trim_start_matches("PRETTY_NAME=")
                        .trim_matches(|c| c == '"' || c == '\'')
                        .to_string()
                })
            })
            .unwrap_or_default();
        if version.is_empty() {
            "Linux".to_string()
        } else {
            format!("Linux {version}")
        }
    }

    /// The report as it is sent. Times are the device's own, with its zone named once at
    /// the top; the failure log's times are in the same zone.
    pub fn text(&self, zone: Tz) -> String {
        let sent = self
            .sent_at
            .with_timezone(&zone)
            .format("%Y-%m-%d %H:%M:%S %Z")
            .to_string();
        let utc = self.sent_at.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut lines = vec![
            "Music logs".to_string(),
            format!("Sent: {sent} ({utc})"),
            format!("App: {}", self.app),
            format!("System: {}", self.system),
        ];
        let trimmed = self.note.trim();
        if !trimmed.is_empty() {
            lines.push(String::new());
            lines.push("What went wrong:".to_string());
            for line in trimmed.lines() {
                lines.push(format!("  {line}"));
            }
        }
        for section in self.sections.iter().filter(|section| !section.rows.is_empty()) {
            lines.push(String::new());
            lines.push(format!("{}:", section.title));
            for row in &section.rows {
                lines.push(format!("  {}: {}", row.label, row.value));
            }
        }
        lines.push(String::new());
        lines.push("Log, oldest first:".to_string());
        if self.log.is_empty() {
            lines.push("  Nothing logged yet.".to_string());
        } else {
            lines.push(self.log.clone());
        }
        let mut text = lines.join("\n");
        text.push('\n');
        text
    }

    /// Why a report didn't arrive, in words: `SonicError` on its own reads as "error 2".
    pub fn failure(error: &SonicError) -> String {
        match &error.kind {
            SonicErrorKind::Status(404) => {
                "The sonic service on the server needs updating before it can take logs.".to_string()
            }
            SonicErrorKind::Status(401) => {
                "The sonic service wants a token. Set it in Sonic Analysis settings.".to_string()
            }
            SonicErrorKind::Status(413) => "The report is too big for the server.".to_string(),
            SonicErrorKind::Status(code) => format!("The sonic service answered {code}."),
            SonicErrorKind::BadURL => {
                "The sonic service's address isn't valid. Check it in Sonic Analysis settings.".to_string()
            }
            SonicErrorKind::Refused(said) => format!("The sonic service said: {said}"),
            SonicErrorKind::NotFound | SonicErrorKind::Transport(_) => error.to_string(),
        }
    }

    /// "1:05", "1:02:03": a position in a track.
    pub fn clock(seconds: f64) -> String {
        if !seconds.is_finite() || seconds < 0.0 {
            return "?".to_string();
        }
        let whole = seconds as i64;
        let (hours, minutes, rest) = (whole / 3600, whole / 60 % 60, whole % 60);
        if hours > 0 {
            format!("{hours}:{minutes:02}:{rest:02}")
        } else {
            format!("{minutes}:{rest:02}")
        }
    }
}

/// Reports that could not be sent, kept on the device until they can be.
///
/// Logs are most often wanted exactly when the connection is the problem, which is when
/// Send Logs used to fail and leave a "share instead" button. Now a failed send is kept
/// here and sent, oldest first, the next time the outbox is flushed: on launch, on coming
/// back to the app, and when the network changes.
pub struct UnsentLogs {
    root: PathBuf,
}

impl UnsentLogs {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    pub fn directory(&self) -> PathBuf {
        self.root.join("unsent-logs")
    }

    pub fn keep(&self, text: &str) {
        let _ = std::fs::create_dir_all(self.directory());
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let _ = std::fs::write(self.directory().join(format!("{millis}.txt")), text);
    }

    pub fn waiting(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(self.directory()) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().map(|ext| ext == "txt").unwrap_or(false))
            .collect();
        files.sort();
        files
    }

    pub fn count(&self) -> usize {
        self.waiting().len()
    }

    pub fn remove(&self, path: &Path) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod zone_tests {
    use super::*;

    #[test]
    fn the_zone_comes_from_tz_then_the_timezone_file_then_the_localtime_link() {
        let link = Path::new("/usr/share/zoneinfo/America/Los_Angeles");
        assert_eq!(
            zone_from(Some("Europe/Paris"), Some("Asia/Tokyo\n"), Some(link)),
            Tz::Europe__Paris
        );
        assert_eq!(zone_from(None, Some("Asia/Tokyo\n"), Some(link)), Tz::Asia__Tokyo);
        assert_eq!(zone_from(None, None, Some(link)), Tz::America__Los_Angeles);
        assert_eq!(zone_from(Some("not a zone"), None, None), Tz::UTC);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use chrono_tz::America;

    /// 2026-11-02 18:14:03 UTC: 10:14:03 in Pacific, the day after the clocks went back.
    fn report(note: &str, sections: Vec<Section>, log: &str) -> LogReport {
        LogReport {
            sent_at: Utc.timestamp_opt(1_793_643_243, 0).unwrap(),
            app: "0.1.0 · build 412 · 2d23852".to_string(),
            system: "iOS 26.1".to_string(),
            note: note.to_string(),
            sections,
            log: log.to_string(),
        }
    }

    #[test]
    fn the_report_reads_top_to_bottom() {
        let pacific = America::Los_Angeles;
        let text = report(
            "The second play didn't count",
            vec![Section::new("Playback", vec![Row::new("Song", "A — B (s1)")])],
            "11-02 10:01:00  [scrobble]  timed out",
        )
        .text(pacific);
        assert_eq!(
            text,
            "Music logs\n\
             Sent: 2026-11-02 10:14:03 PST (2026-11-02T18:14:03Z)\n\
             App: 0.1.0 · build 412 · 2d23852\n\
             System: iOS 26.1\n\
             \n\
             What went wrong:\n\
             \x20 The second play didn't count\n\
             \n\
             Playback:\n\
             \x20 Song: A — B (s1)\n\
             \n\
             Log, oldest first:\n\
             11-02 10:01:00  [scrobble]  timed out\n"
        );
    }

    #[test]
    fn what_is_empty_is_left_out() {
        let text = report("  \n ", vec![Section::new("Sync", vec![])], "").text(America::Los_Angeles);
        assert!(!text.contains("What went wrong"));
        assert!(!text.contains("Sync:"));
        assert!(text.ends_with("Log, oldest first:\n  Nothing logged yet.\n"));
    }

    #[test]
    fn a_note_of_several_lines_stays_together() {
        let text = report("Skipped at 2:30\nthen stopped", vec![], "").text(America::Los_Angeles);
        assert!(text.contains("What went wrong:\n  Skipped at 2:30\n  then stopped\n"));
    }

    #[test]
    fn positions() {
        assert_eq!(LogReport::clock(0.0), "0:00");
        assert_eq!(LogReport::clock(65.9), "1:05");
        assert_eq!(LogReport::clock(3723.0), "1:02:03");
        assert_eq!(LogReport::clock(f64::NAN), "?");
        assert_eq!(LogReport::clock(-1.0), "?");
    }

    #[test]
    fn why_it_did_not_arrive_is_words() {
        assert!(LogReport::failure(&SonicError::status(404)).contains("needs updating"));
        assert_eq!(
            LogReport::failure(&SonicError::status(500)),
            "The sonic service answered 500."
        );
    }

    #[test]
    fn kept_reports_wait_in_order() {
        let dir = std::env::temp_dir().join(format!("unsent-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let unsent = UnsentLogs::new(&dir);
        assert_eq!(unsent.count(), 0);
        unsent.keep("first");
        std::thread::sleep(std::time::Duration::from_millis(2));
        unsent.keep("second");
        let waiting = unsent.waiting();
        assert_eq!(waiting.len(), 2);
        assert_eq!(std::fs::read_to_string(&waiting[0]).unwrap(), "first");
        assert_eq!(std::fs::read_to_string(&waiting[1]).unwrap(), "second");
        unsent.remove(&waiting[0]);
        assert_eq!(unsent.count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
