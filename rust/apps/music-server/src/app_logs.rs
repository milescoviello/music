use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use axum::http::Method;
use chrono::{DateTime, Local, Utc};
use serde_json::json;

use crate::keys::random_hex;
use crate::reply::{Answer, Refused, Reply};
use crate::service::Service;
use crate::v1::Asked;

pub const MOST_BYTES: usize = 1_000_000;
const REPORTS_KEPT: usize = 100;
const DAYS_KEPT: usize = 30;
const DAY_BYTES_KEPT: u64 = 1_000_000_000;
const MOST_NAME: usize = 32;

fn source_name(raw: &str) -> String {
    let mut name = String::new();
    for letter in raw.to_lowercase().chars() {
        if letter.is_ascii_lowercase() || letter.is_ascii_digit() {
            name.push(letter);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name: String = name.trim_matches('-').chars().take(MOST_NAME).collect();
    if name.is_empty() { "app".into() } else { name }
}

fn files(folder: &Path, suffix: &str) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == suffix) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn keep_report(folder: &Path, text: &str, source: &str, at: DateTime<Utc>) -> std::io::Result<String> {
    std::fs::create_dir_all(folder)?;
    let stamp = at.format("%Y%m%d-%H%M%SZ");
    let name = format!("{stamp}-{}-{}.txt", source_name(source), random_hex::<3>());
    let partial = folder.join(format!(".{name}.part"));
    std::fs::write(&partial, text)?;
    std::fs::rename(partial, folder.join(&name))?;
    let reports = files(folder, "txt")?;
    for old in &reports[..reports.len().saturating_sub(REPORTS_KEPT)] {
        std::fs::remove_file(old)?;
    }
    Ok(name)
}

fn date(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn keep_days(folder: &Path, most_days: usize, most_bytes: u64) -> std::io::Result<()> {
    let mut days = Vec::new();
    for device in std::fs::read_dir(folder)? {
        let device = device?.path();
        if device.is_dir() {
            days.extend(files(&device, "log")?);
        }
    }
    days.sort_by_key(|path| date(path));
    let dates: BTreeSet<String> = days.iter().map(|path| date(path)).collect();
    let oldest = dates.iter().rev().nth(most_days - 1).cloned().unwrap_or_default();
    let mut total = 0;
    for path in days.iter().rev() {
        total += path.metadata()?.len();
        if date(path) < oldest || total > most_bytes {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn add_to_day(folder: &Path, text: &str, source: &str, today: &str) -> std::io::Result<String> {
    let name = format!("{}/{today}.log", source_name(source));
    let path = folder.join(&name);
    if let Some(device) = path.parent() {
        std::fs::create_dir_all(device)?;
    }
    let end = if text.ends_with('\n') { "" } else { "\n" };
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(format!("{text}{end}").as_bytes())?;
    keep_days(folder, DAYS_KEPT, DAY_BYTES_KEPT)?;
    Ok(name)
}

pub fn answer(service: &Service, asked: &Asked) -> Option<Answer> {
    let is_a_report = match (asked.method, asked.path) {
        (&Method::POST, ["logs"]) => true,
        (&Method::POST, ["logs", "auto"]) => false,
        _ => return None,
    };
    if asked.body.is_empty() {
        return Some(Err(Refused::new(400, "empty")));
    }
    let source = asked
        .headers
        .get("x-log-source")
        .and_then(|source| source.to_str().ok());
    let (source, text) = (source.unwrap_or(""), String::from_utf8_lossy(asked.body));
    let folder = service.config.data.join("logs");
    let kept = if is_a_report {
        keep_report(&folder, &text, source, Utc::now())
    } else {
        let today = Local::now().format("%Y-%m-%d").to_string();
        add_to_day(&folder.join("auto"), &text, source, &today)
    };
    Some(match kept {
        Ok(name) => {
            if is_a_report {
                eprintln!("music-server: a report came in: {name}, {} bytes", asked.body.len());
            }
            Ok(Reply::json(201, &json!({"name": name})))
        }
        Err(error) => Err(Refused::new(500, format!("could not keep the logs: {error}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_safe_in_a_file_name_is_kept() {
        assert_eq!(source_name("Linux desktop"), "linux-desktop");
        assert_eq!(source_name("../../etc/passwd"), "etc-passwd");
        assert_eq!(source_name(""), "app");
        assert_eq!(source_name(&"x".repeat(100)).len(), 32);
    }

    #[test]
    fn the_newest_reports_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let logs = folder.path().join("logs");
        let at = |second: i64| DateTime::from_timestamp(1_790_000_000 + second, 0).unwrap();
        let first = keep_report(&logs, "one", "iPhone", at(0)).unwrap();
        assert!(first.starts_with("20260921-141320Z-iphone-") && first.ends_with(".txt"));
        assert_eq!(std::fs::read_to_string(logs.join(&first)).unwrap(), "one");
        for second in 1..=100 {
            keep_report(&logs, "more", "iPhone", at(second)).unwrap();
        }
        assert_eq!(std::fs::read_dir(&logs).unwrap().count(), 100);
        assert!(!logs.join(first).exists());
    }

    #[test]
    fn a_days_pieces_are_added_up() {
        let folder = tempfile::tempdir().unwrap();
        add_to_day(folder.path(), "one", "iPhone", "2026-03-01").unwrap();
        let name = add_to_day(folder.path(), "two\n", "iPhone", "2026-03-01").unwrap();
        assert_eq!(name, "iphone/2026-03-01.log");
        assert_eq!(std::fs::read_to_string(folder.path().join(name)).unwrap(), "one\ntwo\n");
    }

    #[test]
    fn the_oldest_days_go_first() {
        let folder = tempfile::tempdir().unwrap();
        for (device, day) in [
            ("a", "2026-03-01"),
            ("b", "2026-03-02"),
            ("a", "2026-03-03"),
            ("b", "2026-03-04"),
        ] {
            add_to_day(folder.path(), "12345678", device, day).unwrap();
        }
        let left = || {
            let mut left: Vec<String> = ["a", "b"]
                .iter()
                .flat_map(|device| files(&folder.path().join(device), "log").unwrap())
                .map(|path| date(&path))
                .collect();
            left.sort();
            left
        };
        keep_days(folder.path(), 3, 1000).unwrap();
        assert_eq!(left(), ["2026-03-02.log", "2026-03-03.log", "2026-03-04.log"]);
        keep_days(folder.path(), 30, 20).unwrap();
        assert_eq!(left(), ["2026-03-03.log", "2026-03-04.log"]);
    }
}
