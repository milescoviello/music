//! Keeps the play queue the same here and on the other devices: Subsonic keeps one queue
//! per user, which every client of this account reads. Never adopted back from our own
//! save (each device saves under its own name), and only sent when the list or the track
//! playing changed. The fallback for handoff when the device the music was on cannot be
//! asked directly. (Swift: `QueueSync`.)

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::app::App;
use crate::dates::{Date, REF_EPOCH};
use crate::queue::PlaybackQueue;
use music_core::models::Song;
use music_core::server_date::ServerDate;

#[derive(Debug, Clone, PartialEq)]
struct Upload {
    list_id: String,
    current_id: Option<String>,
}

#[derive(Default)]
struct State {
    last_pushed: Option<Upload>,
    last_pushed_seconds: Option<i64>,
    last_pushed_at: Option<SystemTime>,
    hold_until: Option<Instant>,
}

/// The queue another device saved on the server, for `Handoff` to weigh against this
/// device's own and the paired devices'. (Swift: `QueueSync.Remote`.)
#[derive(Debug, Clone)]
pub struct Remote {
    pub songs: Vec<Song>,
    pub current_id: Option<String>,
    pub position_seconds: f64,
    pub changed_by: String,
    pub changed_at: Date,
}

#[derive(Default)]
pub struct QueueSync {
    state: Mutex<State>,
    ticket: AtomicU64,
    /// True while the home server has the place already (Swift: `isPlaceShared`, set from
    /// the `ServerLink`): there the shared queue goes up at every change, and the
    /// once-a-minute save would only wake the radio.
    place_shared: AtomicBool,
}

/// "Laptop" for a queue saved as "Music (Laptop)"; another app's name as it is.
pub fn device_name(changed_by: &str) -> String {
    let prefix = format!("{} (", music_core::subsonic::CLIENT_NAME);
    match changed_by.strip_prefix(&prefix).and_then(|r| r.strip_suffix(')')) {
        Some(name) => name.to_string(),
        None if changed_by.is_empty() => "another device".into(),
        None => changed_by.to_string(),
    }
}

impl QueueSync {
    /// What this device saves the queue as: "Music (Laptop)".
    pub fn upload_name(app: &App) -> String {
        format!("{} ({})", music_core::subsonic::CLIENT_NAME, app.device_name())
    }

    pub fn last_pushed_at(&self) -> Option<SystemTime> {
        self.state.lock().unwrap().last_pushed_at
    }

    pub fn reset(&self) {
        self.ticket.fetch_add(1, Ordering::SeqCst);
        *self.state.lock().unwrap() = State::default();
    }

    fn allowed(app: &App, queue: &PlaybackQueue) -> bool {
        !queue.order.is_empty()
            && !app.is_test_copy()
            && !app.is_server_silent()
            && app.phase() == crate::app::Phase::Ready
    }

    /// On the transitions that matter -- track change, pause -- when the list or the track
    /// changed since the last upload. Debounced three seconds.
    pub fn push(app: &Arc<App>, queue: &PlaybackQueue, elapsed: f64) {
        if !Self::allowed(app, queue) {
            return;
        }
        let me = &app.queue_sync;
        let upload = Upload {
            list_id: queue.list_id(),
            current_id: queue.current().map(|s| s.id.clone()),
        };
        {
            let state = me.state.lock().unwrap();
            if state.hold_until.is_some_and(|h| Instant::now() < h) || state.last_pushed.as_ref() == Some(&upload) {
                return;
            }
        }
        Self::schedule(app, queue, elapsed, upload);
    }

    /// The position too, if it moved since the last upload: for quitting or handing off.
    pub fn push_now(app: &Arc<App>, queue: &PlaybackQueue, elapsed: f64) {
        if !Self::allowed(app, queue) {
            return;
        }
        let me = &app.queue_sync;
        let upload = Upload {
            list_id: queue.list_id(),
            current_id: queue.current().map(|s| s.id.clone()),
        };
        {
            let state = me.state.lock().unwrap();
            if state.hold_until.is_some_and(|h| Instant::now() < h) {
                return;
            }
            if state.last_pushed.as_ref() == Some(&upload) && state.last_pushed_seconds == Some(elapsed as i64) {
                return;
            }
        }
        Self::schedule(app, queue, elapsed, upload);
    }

    /// True while the home server has the place already: the once-a-minute save is then
    /// only a radio wake (Swift: `isPlaceShared`).
    pub fn set_place_shared(&self, shared: bool) {
        self.place_shared.store(shared, Ordering::SeqCst);
    }

    /// While playing: the place once a minute, not for a queue so long each upload is a
    /// large request, and not while the home server has the place already.
    pub fn push_place(app: &Arc<App>, queue: &PlaybackQueue, elapsed: f64) {
        if app.network() == crate::context::Network::Offline
            || queue.order.len() > 2_000
            || app.queue_sync.place_shared.load(Ordering::SeqCst)
        {
            return;
        }
        let recent = app
            .queue_sync
            .state
            .lock()
            .unwrap()
            .last_pushed_at
            .is_some_and(|at| at.elapsed().map(|d| d < Duration::from_secs(60)).unwrap_or(false));
        if !recent {
            Self::push_now(app, queue, elapsed);
        }
    }

    /// No uploads for `seconds`: the queue has just been handed to another device.
    pub fn hold_uploads(&self, seconds: f64) {
        self.ticket.fetch_add(1, Ordering::SeqCst);
        self.state.lock().unwrap().hold_until = Some(Instant::now() + Duration::from_secs_f64(seconds));
    }

    /// The queue on the server if another device saved it, whenever that was: for
    /// `Handoff` to weigh against this device's own and the paired devices'. Nil if it
    /// takes longer than `timeout`, which a press of play cannot wait out, nil if it is
    /// this device's own save or has no songs. (Swift: `QueueSync.newest(within:)`.)
    pub async fn newest(app: &Arc<App>, timeout: Duration) -> Option<Remote> {
        let own = Self::upload_name(app);
        let client = app.client.read().unwrap().clone_for_tasks();
        match tokio::time::timeout(timeout, client.saved_queue()).await {
            Ok(Ok(saved)) => {
                let songs = saved.entry?;
                if songs.is_empty() {
                    return None;
                }
                let changed_at = ServerDate::parse(saved.changed.as_deref())?;
                let changed_by = saved.changed_by.unwrap_or_default();
                if changed_by == own {
                    return None;
                }
                Some(Remote {
                    songs,
                    current_id: saved.current,
                    position_seconds: saved.position.unwrap_or(0) as f64 / 1000.0,
                    changed_by,
                    changed_at: Date(
                        changed_at.timestamp() as f64 + changed_at.timestamp_subsec_millis() as f64 / 1000.0
                            - REF_EPOCH,
                    ),
                })
            }
            _ => None,
        }
    }

    fn schedule(app: &Arc<App>, queue: &PlaybackQueue, elapsed: f64, upload: Upload) {
        let ticket = app.queue_sync.ticket.fetch_add(1, Ordering::SeqCst) + 1;
        let ids: Vec<String> = queue
            .order
            .iter()
            .filter_map(|i| queue.tracks.get(*i).map(|s| s.id.clone()))
            .collect();
        if ids.is_empty() {
            return;
        }
        let app = app.clone();
        app.runtime.spawn({
            let app = app.clone();
            async move {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if app.queue_sync.ticket.load(Ordering::SeqCst) != ticket {
                    return;
                }
                let client = app.client.read().unwrap().clone_for_tasks();
                let name = Self::upload_name(&app);
                // A failed sync is not worth surfacing: the queue is kept on disk, and the
                // next transition retries.
                if client
                    .save_queue(&ids, upload.current_id.as_deref(), (elapsed * 1000.0) as i64, &name)
                    .await
                    .is_ok()
                {
                    let mut state = app.queue_sync.state.lock().unwrap();
                    state.last_pushed = Some(upload);
                    state.last_pushed_seconds = Some(elapsed as i64);
                    state.last_pushed_at = Some(SystemTime::now());
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names() {
        assert_eq!(device_name("Music (Laptop)"), "Laptop");
        assert_eq!(device_name("Music (iPhone)"), "iPhone");
        // Another app's save, as it is; an empty one is still a device.
        assert_eq!(device_name("Feishin"), "Feishin");
        assert_eq!(device_name(""), "another device");
    }

    #[test]
    fn upload_name_names_this_device() {
        let app = crate::app::App::new();
        assert_eq!(QueueSync::upload_name(&app), format!("Music ({})", app.device_name()));
    }
}
