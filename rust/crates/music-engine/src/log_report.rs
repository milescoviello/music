//! Send Logs, on both apps: the report from what the app knows now, and the sonic service
//! as where it goes, since that is the one service on the server the app already talks to
//! that is our own. (Swift: `AppState.logReport` / `sendOrKeepLogs` / `flushUnsentLogs`.)

use music_core::log_report::{LogReport, Row, Section, UnsentLogs};
use music_core::outbox::Kind;
use music_core::sonic::SonicError;

use crate::app::App;

/// The kind as the server's outbox files it under (Swift `Kind.rawValue`).
fn kind_raw(kind: Kind) -> &'static str {
    match kind {
        Kind::Scrobble => "scrobble",
        Kind::Star => "star",
        Kind::Unstar => "unstar",
        Kind::Rating => "rating",
        Kind::Bookmark => "bookmark",
        Kind::PlaylistAdd => "playlistAdd",
        Kind::PlaylistRemove => "playlistRemove",
    }
}

/// "22 Nov 2026 at 10:14:03", for a report's times.
fn log_time(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%d %b %Y at %H:%M:%S").to_string()
}

impl App {
    /// The report as Settings' Send Logs sends it. `version` is the build as Settings
    /// shows it, which each platform reads its own way.
    pub fn log_report(&self, version: &str, note: &str) -> LogReport {
        let snapshot = self.engine().map(|e| e.snapshot());

        // Playback: what is playing, and what went wrong with it.
        let mut playback: Vec<Row> = Vec::new();
        match snapshot.as_ref().filter(|s| s.current.is_some()) {
            Some(s) => {
                let song = s.current.as_ref().unwrap();
                let artist = song.artist.as_ref().map(|a| format!(" — {a}")).unwrap_or_default();
                playback.push(Row::new("Song", &format!("{}{artist} ({})", song.title, song.id)));
                let state = if s.is_buffering {
                    "Buffering"
                } else if s.is_playing {
                    "Playing"
                } else {
                    "Paused"
                };
                playback.push(Row::new(
                    "State",
                    &format!(
                        "{state} at {} of {}",
                        LogReport::clock(s.elapsed),
                        LogReport::clock(s.duration)
                    ),
                ));
                let order = if s.is_shuffled { "shuffled" } else { "in order" };
                let repeat = match s.repeat {
                    crate::models::RepeatMode::Off => "off",
                    crate::models::RepeatMode::All => "all",
                    crate::models::RepeatMode::One => "one",
                };
                playback.push(Row::new(
                    "Queue",
                    &format!("{} of {}, {order}, repeat {repeat}", s.position + 1, s.count),
                ));
                if !s.source.is_empty() {
                    playback.push(Row::new("From", &s.source));
                }
                if s.speed != 1.0 {
                    playback.push(Row::new("Speed", &format!("{}×", s.speed)));
                }
            }
            None => playback.push(Row::new("Song", "Nothing playing")),
        }
        if let Some(unreachable) = snapshot.as_ref().and_then(|s| s.unreachable.clone()) {
            playback.push(Row::new("Couldn't play", &unreachable));
        }
        if let Some(trouble) = snapshot.as_ref().and_then(|s| s.trouble.clone()) {
            let step = match trouble.step {
                crate::controller::TroubleStep::Retrying => "retrying",
                crate::controller::TroubleStep::Skipped => "skipped",
                crate::controller::TroubleStep::Stopped => "stopped",
            };
            playback.push(Row::new("Wouldn't play", &format!("{}, {step}", trouble.song_id)));
        }
        let remote = self
            .engine()
            .and_then(|e| e.ask(|engine| engine.playback.remote.is_some()))
            .unwrap_or(false);
        if remote {
            playback.push(Row::new("Playing to", "Another device"));
        }

        // Connection: the server, the network, and what the app is showing.
        let host = self
            .base_url()
            .and_then(|url| url::Url::parse(&url).ok())
            .map(|url| url.host_str().unwrap_or("the server").to_string())
            .unwrap_or_else(|| "Not signed in".to_string());
        let network = self.network();
        let network_line = if network == crate::context::Network::Offline {
            "Offline".to_string()
        } else {
            format!("Online ({network})")
        };
        let silent = self.server_silent_at().map(log_time);
        let sonic_status = self.sonic.status();
        let sonic_last = self.sonic.last_error();
        let connection = vec![
            Row::new("Server", &host),
            Row::new("Network", &network_line),
            Row::new(
                "Showing cached data",
                if self.is_showing_cached_data() { "Yes" } else { "No" },
            ),
            Row::new(
                "Server answering",
                &silent
                    .map(|s| format!("No, since {s}"))
                    .unwrap_or_else(|| "Yes".to_string()),
            ),
            Row::new(
                "Sonic",
                &match (&sonic_status, &sonic_last) {
                    (Some(status), _) => {
                        format!("{} of {} analysed", status.analysed, status.tracks)
                    }
                    (None, Some(error)) => format!("Not connected: {error}"),
                    (None, None) => "Not connected".to_string(),
                },
            ),
        ];

        // Sync: what is waiting to go up, and what is on this computer.
        let pending = self.outbox.summary();
        let mut kinds: Vec<(Kind, usize)> = pending.into_iter().collect();
        kinds.sort_by_key(|(kind, _)| kind_raw(*kind));
        let mut sync: Vec<Row> = kinds
            .iter()
            .map(|(kind, count)| Row::new(&format!("Waiting to send ({})", kind_raw(*kind)), &count.to_string()))
            .collect();
        let pushed = self
            .queue_sync
            .last_pushed_at()
            .map(chrono::DateTime::<chrono::Utc>::from)
            .map(log_time);
        sync.push(Row::new(
            "Queue uploaded",
            &pushed.unwrap_or_else(|| "Not yet".to_string()),
        ));
        {
            let mut store = self.downloads.lock().unwrap();
            let count = store.catalog().entries.len();
            sync.push(Row::new("Downloads", &count.to_string()));
        }
        let downloading = self.downloads_center.downloading();
        if !downloading.is_empty() {
            sync.push(Row::new("Downloading", &downloading.len().to_string()));
        }
        let stalled = {
            let mut store = self.downloads.lock().unwrap();
            store
                .catalog()
                .pending
                .keys()
                .filter(|id| !downloading.contains(id))
                .count()
        };
        if stalled > 0 {
            sync.push(Row::new("Stalled downloads", &stalled.to_string()));
        }
        // Which songs are waiting, how far, and whether a transfer is behind them.
        for (index, line) in self.waiting_lines().iter().enumerate() {
            sync.push(Row::new(&format!("Waiting {}", index + 1), line));
        }
        sync.push(Row::new("Daily mixes", &format!("{} built", self.mixes.mixes().len())));

        // The settings that change what playback and caching do.
        let policy = self.streaming_policy();
        let on = |flag: bool| if flag { "on" } else { "off" };
        let state = self.audio.state();
        let settings = vec![
            Row::new(
                "On Wi-Fi",
                &format!(
                    "{}, cache ahead {}",
                    policy.wifi_quality.label(),
                    policy.wifi_cache_ahead
                ),
            ),
            Row::new(
                "On cellular",
                &format!(
                    "{}, cache ahead {}",
                    policy.cellular_quality.label(),
                    policy.cellular_cache_ahead
                ),
            ),
            Row::new("Cache size", &format!("{} MB", policy.cache_megabytes)),
            Row::new("Prefer downloads", policy.prefer_downloads.label()),
            Row::new(
                "Sweet Fades",
                &format!(
                    "{}, beat-matched {}",
                    on(state.sweet_fades),
                    on(state.beat_matched_fades)
                ),
            ),
            Row::new("Loudness leveling", on(state.loudness_leveling)),
            Row::new(
                "Equalizer",
                &if state.equalizer {
                    format!("on, {}", state.preset_name)
                } else {
                    "off".to_string()
                },
            ),
            Row::new("Autoplay", on(self.autoplay.is_enabled())),
            Row::new("Made for You", &self.scope.mix_scope().log_name()),
            Row::new("Browsing", &self.scope.scope().log_name()),
        ];

        LogReport {
            sent_at: chrono::Utc::now(),
            app: version.to_string(),
            system: LogReport::current_system(),
            note: note.to_string(),
            sections: vec![
                Section::new("Playback", playback),
                Section::new("Connection", connection),
                Section::new("Sync", sync),
                Section::new("Settings", settings),
            ],
            // The failure log, oldest first, as much as fits.
            log: self.diagnostics.export(256 * 1024),
        }
    }

    /// The waiting downloads, oldest first, each one's title, how far it is, and whether a
    /// transfer is behind it. (Swift: `DownloadCenter.waitingSummary`; the transfer's own
    /// state is the sound server's, so what is here is the progress and the wait.)
    fn waiting_lines(&self) -> Vec<String> {
        use music_core::download_catalog::REFERENCE_OFFSET;
        let mut store = self.downloads.lock().unwrap();
        let mut pending: Vec<_> = store.catalog().pending.values().collect();
        pending.sort_by(|a, b| {
            a.added_at
                .0
                .partial_cmp(&b.added_at.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let now = chrono::Utc::now().timestamp() as f64 - REFERENCE_OFFSET;
        pending
            .iter()
            .take(8)
            .map(|entry| {
                let progress = self.downloads_center.progress_of(&entry.song.id);
                let progress = match progress {
                    Some(f) => format!("{}%", (f * 100.0) as i64),
                    None => "no progress".to_string(),
                };
                let age = ((now - entry.added_at.0) / 60.0).max(0.0) as i64;
                format!("{} — {progress}, waiting {age} min", entry.song.title)
            })
            .collect()
    }

    /// Sends `report`, or keeps it to send later. Returns the name the server filed it
    /// under, or nil when it was kept.
    pub async fn send_or_keep_logs(&self, report: &LogReport) -> Result<String, SonicError> {
        let unsent = UnsentLogs::new(&self.paths.root);
        match self.send_logs(report).await {
            Ok(name) => Ok(name),
            Err(error) => {
                unsent.keep(&report.text(music_core::log_report::default_zone()));
                self.diagnostics.record(
                    "logs",
                    &format!("could not send ({}): kept to send later", LogReport::failure(&error)),
                );
                Err(error)
            }
        }
    }

    /// The kept reports, oldest first, each marked as late. Stops at the first that fails:
    /// the rest would only fail the same way.
    pub async fn flush_unsent_logs(&self) {
        crate::log_report::flush_unsent_logs(&self.settings, &self.paths.root).await
    }

    /// The report, to the service as it is.
    async fn send_logs(&self, report: &LogReport) -> Result<String, SonicError> {
        self.send_logs_text(&report.text(music_core::log_report::default_zone()))
            .await
    }

    /// The text, to the service under its own source name.
    async fn send_logs_text(&self, text: &str) -> Result<String, SonicError> {
        let client = music_core::sonic::SonicClient::new(self.sonic.configuration());
        client
            .send_logs(text, &LogReport::source(), std::time::Duration::from_secs(20))
            .await
    }
}

/// The kept reports, oldest first, each marked as late. Stops at the first that fails:
/// the rest would only fail the same way. (Swift: `AppState.flushUnsentLogs`, called from
/// `flushOutbox` -- so a failed send goes up with the next flush.)
pub async fn flush_unsent_logs(settings: &music_core::settings::Settings, root: &std::path::Path) {
    let configuration = settings
        .json::<music_core::sonic::Configuration>(crate::sonic_service::CONFIGURATION_KEY)
        .unwrap_or_default();
    let client = music_core::sonic::SonicClient::new(configuration);
    let unsent = UnsentLogs::new(root);
    for file in unsent.waiting() {
        let Ok(text) = std::fs::read_to_string(&file) else {
            unsent.remove(&file);
            continue;
        };
        let late = format!(
            "Kept on the device and sent later, at {}.\n\n{}",
            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
            text
        );
        match client
            .send_logs(&late, &LogReport::source(), std::time::Duration::from_secs(20))
            .await
        {
            Ok(name) => {
                unsent.remove(&file);
                music_core::diagnostics::record_shared("logs", &format!("sent a kept report: {name}"));
            }
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kinds_read_as_the_server_files_them() {
        assert_eq!(kind_raw(Kind::Scrobble), "scrobble");
        assert_eq!(kind_raw(Kind::PlaylistAdd), "playlistAdd");
        assert_eq!(kind_raw(Kind::PlaylistRemove), "playlistRemove");
    }
}
