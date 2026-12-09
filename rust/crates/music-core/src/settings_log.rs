//! Setting changes in the log, as "name: from → to", so a report can be read against
//! what was set at the time. Port of `SettingsLog.swift` and `Usage.swift`.
//!
//! A slider sends a change for every step it is dragged through, so a setting is written
//! once it has been left alone for a moment, from where it started to where it ended,
//! and not at all if it ended where it started.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::diagnostics::Diagnostics;

/// Settings changes waiting for their moment to be written.
#[derive(Default)]
pub struct SettingsLog {
    pending: Mutex<HashMap<String, (String, String)>>,
}

impl SettingsLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a change; call `flush` (after a moment of quiet) to write the pending
    /// ones. The debounce the Swift side runs as a cancelled Task is the caller's
    /// business here: it calls `flush` when it decides the slider has settled.
    pub fn changed(&self, name: &str, from: &str, to: &str) {
        let mut pending = self.pending.lock().unwrap();
        let from = pending
            .get(name)
            .map(|(from, _)| from.clone())
            .unwrap_or_else(|| from.to_string());
        pending.insert(name.into(), (from, to.to_string()));
    }

    /// Each stored field of a settings struct that differs, by its name: for the
    /// streaming policy, which is saved as one value. `fields` pairs each field's name
    /// with its before and after rendering.
    pub fn changed_fields(&self, prefix: &str, fields: &[(String, String, String)]) {
        for (label, was, now) in fields {
            if was != now {
                self.changed(&format!("{prefix} {label}"), was, now);
            }
        }
    }

    /// The settled changes, as log lines. Takes them; a second flush with nothing
    /// pending writes nothing. Sorted by name, as Swift sorts the dictionary keys.
    pub fn flush(&self, diagnostics: &Diagnostics) {
        let mut changes: Vec<(String, String)> = {
            let mut pending = self.pending.lock().unwrap();
            let changes: Vec<(String, String)> = pending
                .iter()
                .filter(|(_, (from, to))| from != to)
                .map(|(name, (from, to))| (name.clone(), format!("{from} → {to}")))
                .collect();
            pending.clear();
            changes
        };
        changes.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, change) in changes {
            diagnostics.record("settings", &format!("{name}: {change}"));
        }
    }
}

static SHARED: std::sync::OnceLock<Arc<(SettingsLog, Mutex<u64>)>> = std::sync::OnceLock::new();

/// A setting changed, logged 1.5 s after the last change to any setting, as Swift's
/// `SettingsLog.changed` does: a slider dragged through forty steps is one line.
pub fn changed(name: &str, from: &str, to: &str) {
    let shared = SHARED
        .get_or_init(|| Arc::new((SettingsLog::new(), Mutex::new(0))))
        .clone();
    shared.0.changed(name, from, to);
    let ticket = {
        let mut generation = shared.1.lock().unwrap();
        *generation += 1;
        *generation
    };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if *shared.1.lock().unwrap() != ticket {
            return;
        }
        let mut lines = Vec::new();
        {
            let mut pending = shared.0.pending.lock().unwrap();
            for (name, (from, to)) in pending.drain() {
                if from != to {
                    lines.push((name, format!("{from} → {to}")));
                }
            }
        }
        lines.sort();
        for (name, change) in lines {
            crate::diagnostics::record_shared("settings", &format!("{name}: {change}"));
        }
    });
}

pub fn changed_bool(name: &str, from: bool, to: bool) {
    changed(name, if from { "on" } else { "off" }, if to { "on" } else { "off" });
}

/// What gets used, counted on this device: each page opened, each of the player's modes,
/// and a few things done outside a page. Send Logs carries the counts, so a feature
/// nobody opens shows up as one, and what to cut can be read off them rather than
/// guessed. Small, so read at launch and written whole a few seconds after the last
/// count.
pub struct Usage {
    url: std::path::PathBuf,
    state: Mutex<Stored>,
    /// The debounce the Swift side runs as a cancelled Task.
    dirty: Mutex<bool>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    since: f64,
    counts: HashMap<String, i64>,
}

const APPLE_EPOCH: f64 = 978_307_200.0;

impl Usage {
    pub fn new(directory: &std::path::Path) -> Self {
        let url = directory.join("usage.json");
        let stored = std::fs::read(&url)
            .ok()
            .and_then(|data| serde_json::from_slice::<Stored>(&data).ok())
            .unwrap_or(Stored {
                since: chrono::Utc::now().timestamp() as f64 - APPLE_EPOCH,
                counts: HashMap::new(),
            });
        Self {
            url,
            state: Mutex::new(stored),
            dirty: Mutex::new(false),
        }
    }

    pub fn note(&self, what: &str, diagnostics: &Diagnostics) {
        // In the log as well as counted: what was open when something went wrong.
        diagnostics.record("opened", what);
        self.state
            .lock()
            .unwrap()
            .counts
            .entry(what.to_string())
            .and_modify(|c| *c += 1)
            .or_insert(1);
        *self.dirty.lock().unwrap() = true;
    }

    /// Writes the counts, if any were noted since the last write. The Swift side
    /// debounces three seconds; the caller decides the moment (UI thread stays free).
    pub fn save_if_dirty(&self) {
        if !std::mem::take(&mut *self.dirty.lock().unwrap()) {
            return;
        }
        let state = self.state.lock().unwrap();
        if let Ok(data) = serde_json::to_string(&*state) {
            let _ = std::fs::write(&self.url, data);
        }
    }

    /// Most used first, then by name.
    pub fn ranked(&self) -> Vec<(String, i64)> {
        let state = self.state.lock().unwrap();
        let mut counts: Vec<(String, i64)> = state.counts.iter().map(|(k, v)| (k.clone(), *v)).collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_written_once_it_settles() {
        let folder = std::env::temp_dir().join(format!("settings-log-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let diagnostics = Diagnostics::new(&folder);
        let log = SettingsLog::new();
        // A slider dragged through: from the start, to the end.
        log.changed("Volume", "50%", "51%");
        log.changed("Volume", "50%", "75%");
        log.flush(&diagnostics);
        let recent = diagnostics.recent();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].area, "settings");
        assert_eq!(recent[0].message, "Volume: 50% → 75%");
        // Nothing pending: nothing written.
        log.flush(&diagnostics);
        assert_eq!(diagnostics.recent().len(), 1);
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn usage_counts_and_ranks() {
        let folder = std::env::temp_dir().join(format!("usage-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let diagnostics = Diagnostics::new(&folder);
        let usage = Usage::new(&folder);
        usage.note("album", &diagnostics);
        usage.note("search", &diagnostics);
        usage.note("search", &diagnostics);
        let ranked = usage.ranked();
        assert_eq!(ranked[0], ("search".into(), 2));
        assert_eq!(ranked[1], ("album".into(), 1));
        usage.save_if_dirty();
        let reopened = Usage::new(&folder);
        assert_eq!(reopened.ranked()[0].1, 2);
        std::fs::remove_dir_all(&folder).ok();
    }
}
