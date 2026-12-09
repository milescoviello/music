//! The log, sent to the server by itself (12-04: "auto send logs always every set time like
//! 15 min"), on the phone and the laptops alike: every 15 minutes, whatever was logged since
//! the last time, under a line saying what the app was doing. The server keeps one file a
//! day for each device (`data/logs/auto/<device>/<date>.log`), so what happened can be read
//! there without anyone pressing Send Logs. The first piece after a launch carries the whole
//! report (settings, downloads and all). What could not be sent goes with the next piece.
//! (Swift: `App/Core/AutoLogs.swift`.)

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use music_core::diagnostics::Diagnostics;
use music_core::log_report::LogReport;

use crate::app::App;

pub const EVERY: Duration = Duration::from_secs(15 * 60);
const MARK_KEY: &str = "autoLogs.sentThrough";

pub struct AutoLogs {
    app: Arc<App>,
    version: String,
    sending: AtomicBool,
    report_sent: AtomicBool,
}

impl AutoLogs {
    /// Which device, for the server's folder: the platform (and on Linux the machine) and
    /// the start of this install's id, so the two laptops never share a file.
    pub fn source(app: &App) -> String {
        let id = app.remote_id();
        format!("{}-{}", LogReport::source(), id.chars().take(4).collect::<String>())
    }

    /// A test copy keeps to itself, unless told to send (`MUSIC_AUTO_LOGS=1`).
    pub fn is_on(app: &App) -> bool {
        !app.is_test_copy() || std::env::var("MUSIC_AUTO_LOGS").ok().as_deref() == Some("1")
    }

    /// Starts the loop: the launch's own lines first, twenty seconds in, then every
    /// fifteen minutes.
    pub fn start(app: &Arc<App>, version: &str) -> Arc<Self> {
        let logs = Arc::new(Self {
            app: app.clone(),
            version: version.to_string(),
            sending: AtomicBool::new(false),
            report_sent: AtomicBool::new(false),
        });
        if Self::is_on(app) {
            let running = logs.clone();
            app.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_secs(20)).await;
                loop {
                    running.send("every 15 minutes").await;
                    tokio::time::sleep(EVERY).await;
                }
            });
        }
        logs
    }

    /// Now, as well as on the clock.
    pub async fn send(&self, reason: &str) {
        if !Self::is_on(&self.app) || self.sending.swap(true, Ordering::SeqCst) {
            return;
        }
        self.send_pieces(reason).await;
        self.sending.store(false, Ordering::SeqCst);
    }

    async fn send_pieces(&self, reason: &str) {
        let client = music_core::sonic::SonicClient::new(self.app.sonic.configuration());
        let source = Self::source(&self.app);
        let mut since = self.app.settings.double(MARK_KEY);
        // Only what was logged before this send began. Each piece sent logs its own
        // request, which made the next piece.
        let through = chrono::Utc::now();
        // At most ten pieces at a time: days offline go over the next few sends.
        for piece in 0..10 {
            let after = since.and_then(|unix| {
                let whole = unix.floor() as i64;
                chrono::DateTime::from_timestamp(whole, ((unix - whole as f64) * 1e9).round() as u32)
            });
            let lines: Vec<_> = self
                .app
                .diagnostics
                .lines_after(after, 600_000)
                .into_iter()
                .filter(|line| line.time().is_none_or(|t| t <= through))
                .collect();
            if piece > 0 && lines.is_empty() {
                break;
            }
            let mut text = self.header(if piece == 0 { reason } else { "continued" });
            if lines.is_empty() {
                text.push_str("  (nothing new)\n");
            } else {
                text.push_str(&Diagnostics::text(&lines));
                text.push('\n');
            }
            if client.send_auto_logs(&text, &source).await.is_err() {
                // Kept for the next piece; the failed request is in the log already.
                return;
            }
            if piece == 0 {
                self.report_sent.store(true, Ordering::SeqCst);
            }
            let Some(last) = lines.last().and_then(|l| l.time()) else {
                break;
            };
            let unix = last.timestamp() as f64 + last.timestamp_subsec_nanos() as f64 / 1e9;
            since = Some(unix);
            self.app.settings.set(MARK_KEY, unix);
        }
    }

    /// "=== 12-04 08:15:02 · every 15 minutes · 0.1.489 on Linux 6.x ===" and what the app
    /// is doing; after a launch, the whole report.
    fn header(&self, reason: &str) -> String {
        let zone = music_core::log_report::default_zone();
        let when = chrono::Utc::now().with_timezone(&zone).format("%m-%d %H:%M:%S");
        let mut text = format!(
            "\n=== {when} · {reason} · {} on {} ===\n",
            self.version,
            LogReport::current_system()
        );
        // A piece after the first of one send: what the app is doing was said already.
        if reason == "continued" {
            return text;
        }
        let report = self.app.log_report(&self.version, "");
        if !self.report_sent.load(Ordering::SeqCst) {
            // Everything but the log, which follows.
            let whole = report.text(zone);
            let cut = whole.find("\nLog, oldest first:").unwrap_or(whole.len());
            text.push_str(&whole[..cut]);
            text.push('\n');
        } else {
            for section in report
                .sections
                .iter()
                .filter(|s| s.title == "Playback" || s.title == "Connection")
            {
                let rows: Vec<String> = section
                    .rows
                    .iter()
                    .map(|r| format!("  {}: {}", r.label, r.value))
                    .collect();
                text.push_str(&rows.join("\n"));
                text.push('\n');
            }
        }
        text
    }
}
