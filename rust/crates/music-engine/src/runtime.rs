//! The engine's one thread. (Swift: the main actor.)
//!
//! Everything that changes playback happens here, in turn: commands from the UI or the
//! iPhone layer, events from the player, timers, and the answers of work done on workers.
//! The UI never touches the controller directly; it sends jobs and reads snapshots.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use music_core::models::Song;
use music_player::output::PlayerEvent;
use serde::Serialize;

use crate::controller::{Job as ControllerJob, PlayTrouble, PlaybackController};
use crate::models::RepeatMode;

/// Something to run on the engine thread.
pub type Job = Box<dyn FnOnce(&mut Engine) + Send>;

/// What the engine owns. Services join it as they are ported.
pub struct Engine {
    pub playback: PlaybackController,
    quit: bool,
}

impl Engine {
    pub fn quit(&mut self) {
        self.quit = true;
    }
}

/// What playback looks like now, for every screen: published after each change.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    pub current: Option<Song>,
    pub is_playing: bool,
    pub is_buffering: bool,
    /// The playhead is moving -- playing, or showing a followed place. What the lyrics
    /// screen checks before it draws the line.
    pub is_time_moving: bool,
    pub elapsed: f64,
    pub duration: f64,
    pub speed: f32,
    pub position: usize,
    pub count: usize,
    /// Changes whenever the queue does: what shows it fetches `QueueView` then.
    pub queue_version: u64,
    pub is_shuffled: bool,
    pub repeat: RepeatMode,
    pub source: String,
    pub can_go_next: bool,
    pub can_add_to_up_next: bool,
    pub unreachable: Option<String>,
    pub trouble: Option<PlayTrouble>,
    pub resumed_from: Option<f64>,
    pub up_next_count: usize,
    /// Counts every time something new is put on to play: what a station's batch reads
    /// before and after, to stand down if something else was put on in the wait.
    pub play_generation: u64,
    /// Whether the queue tops itself up (a station, or a mix that extends): the Autoplay
    /// carousel asks before offering to extend it.
    pub is_self_extending: bool,
    /// Whether what plays now comes over the network right now.
    pub is_streaming: bool,
    /// The current track while it has still not opened: what a handoff waits on before
    /// moving to the other device's place.
    pub is_opening: bool,
    /// When the local queue was last written to disk, in unix seconds: what QueueSync and
    /// Handoff compare a remote queue against.
    pub last_saved_at: Option<f64>,
    /// How the playing track reaches the speaker, once it has opened: the signal path's
    /// source, rates and what acts on the samples now (`SignalPath` is what screens show).
    #[serde(skip)]
    pub playing_format: Option<music_player::output::PlayingFormat>,
    /// Where the current song's bytes were found.
    #[serde(skip)]
    pub delivery: Option<crate::context::Delivery>,
}

impl PlaybackSnapshot {
    pub fn of(p: &PlaybackController) -> Self {
        let q = p.queue();
        PlaybackSnapshot {
            current: p.current_song.clone(),
            is_playing: p.is_playing,
            is_buffering: p.is_buffering,
            is_time_moving: p.is_time_moving(),
            elapsed: p.elapsed(),
            duration: p.duration,
            speed: p.speed,
            position: q.position,
            count: q.order.len(),
            queue_version: p.queue_version,
            is_shuffled: q.is_shuffled,
            repeat: q.repeat_mode,
            source: q.source_description.clone(),
            can_go_next: p.can_go_next(),
            can_add_to_up_next: p.can_add_to_up_next,
            unreachable: p.unreachable_song_id.clone(),
            trouble: p.play_trouble().cloned(),
            resumed_from: p.resume_notice.as_ref().map(|n| n.seconds),
            up_next_count: q.up_next_count(),
            play_generation: p.play_generation,
            is_self_extending: p.is_self_extending(),
            is_streaming: p.is_streaming(),
            is_opening: p.output().unopened().is_some(),
            last_saved_at: p.last_saved_at.map(|d| d.unix()),
            playing_format: p.output().playing_format(),
            delivery: p.current_delivery(),
        }
    }
}

/// The queue around the song playing, as the queue pane lists it: each song with its
/// place in the play order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueView {
    pub position: usize,
    pub count: usize,
    /// What already played, most recent first.
    pub earlier: Vec<(usize, Song)>,
    pub up_next: Vec<(usize, Song)>,
    pub source: String,
    pub base_count: Option<usize>,
}

impl QueueView {
    pub fn of(p: &PlaybackController, limit: usize) -> QueueView {
        let q = p.queue();
        let end = q.position.min(q.order.len());
        let earlier = (end.saturating_sub(limit)..end)
            .rev()
            .filter_map(|i| q.tracks.get(q.order[i]).map(|s| (i, s.clone())))
            .collect();
        let start = q.position + 1;
        let up_next = (start..q.order.len().min(start + limit))
            .filter_map(|i| q.tracks.get(q.order[i]).map(|s| (i, s.clone())))
            .collect();
        QueueView {
            position: q.position,
            count: q.order.len(),
            earlier,
            up_next,
            source: q.source_description.clone(),
            base_count: q.base_count,
        }
    }
}

type Listener = Box<dyn Fn(&PlaybackSnapshot) + Send>;

/// The way in from any thread: cheap to clone.
#[derive(Clone)]
pub struct EngineHandle {
    jobs: Sender<Job>,
    listeners: Arc<Mutex<Vec<Listener>>>,
    latest: Arc<Mutex<PlaybackSnapshot>>,
}

impl EngineHandle {
    /// Runs `job` on the engine thread, later.
    pub fn send(&self, job: impl FnOnce(&mut Engine) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// Runs `job` on the engine thread and waits for its answer. Not from the engine
    /// thread itself.
    pub fn ask<R: Send + 'static>(&self, job: impl FnOnce(&mut Engine) -> R + Send + 'static) -> Option<R> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(move |engine| {
            let _ = tx.send(job(engine));
        });
        rx.recv_timeout(Duration::from_secs(10)).ok()
    }

    /// Told every new snapshot, on the engine thread (hop to your own thread from there).
    pub fn subscribe(&self, listener: impl Fn(&PlaybackSnapshot) + Send + 'static) {
        let current = self.latest.lock().unwrap().clone();
        listener(&current);
        self.listeners.lock().unwrap().push(Box::new(listener));
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.latest.lock().unwrap().clone()
    }

    pub fn quit(&self) {
        self.send(|engine| engine.quit());
    }
}

/// Starts the engine thread. `make` builds the engine on it, given the channel the
/// controller sends its worker answers into.
pub fn start(
    player_events: Receiver<PlayerEvent>,
    make: impl FnOnce(std::sync::mpsc::Sender<ControllerJob>) -> Engine + Send + 'static,
) -> EngineHandle {
    let (jobs_tx, jobs_rx) = unbounded::<Job>();
    let listeners: Arc<Mutex<Vec<Listener>>> = Arc::new(Mutex::new(Vec::new()));
    let latest = Arc::new(Mutex::new(PlaybackSnapshot::default()));
    let handle = EngineHandle {
        jobs: jobs_tx,
        listeners: listeners.clone(),
        latest: latest.clone(),
    };
    std::thread::Builder::new()
        .name("Music engine".into())
        .spawn(move || {
            // The controller's own answers arrive on a std channel; a small bridge moves them
            // into the select.
            let (controller_tx, controller_rx) = std::sync::mpsc::channel::<ControllerJob>();
            let (bridged_tx, bridged_rx) = unbounded::<ControllerJob>();
            std::thread::Builder::new()
                .name("engine answers".into())
                .spawn(move || {
                    for job in controller_rx {
                        if bridged_tx.send(job).is_err() {
                            return;
                        }
                    }
                })
                .expect("a thread");
            let mut engine = make(controller_tx);
            publish(&engine, &listeners, &latest);
            while !engine.quit {
                let timeout = engine
                    .playback
                    .next_deadline()
                    .map(|at| at.saturating_duration_since(Instant::now()))
                    .unwrap_or(Duration::from_secs(3600));
                select! {
                    recv(jobs_rx) -> job => match job {
                        Ok(job) => job(&mut engine),
                        Err(_) => break,
                    },
                    recv(player_events) -> event => {
                        if let Ok(event) = event {
                            engine.playback.handle(event);
                        }
                    },
                    recv(bridged_rx) -> job => {
                        if let Ok(job) = job {
                            job(&mut engine.playback);
                        }
                    },
                    default(timeout) => {}
                }
                engine.playback.run_due_timers();
                publish(&engine, &listeners, &latest);
            }
            engine.playback.persist_now(false);
        })
        .expect("the engine thread");
    handle
}

fn publish(engine: &Engine, listeners: &Arc<Mutex<Vec<Listener>>>, latest: &Arc<Mutex<PlaybackSnapshot>>) {
    let snapshot = PlaybackSnapshot::of(&engine.playback);
    let mut last = latest.lock().unwrap();
    if *last == snapshot {
        return;
    }
    *last = snapshot.clone();
    drop(last);
    for listener in listeners.lock().unwrap().iter() {
        listener(&snapshot);
    }
    // The one place outside this thread that hears every changed snapshot: the UniFFI
    // bridge forwards it to the phone's playback listener. The dedup above is the only
    // one; a sink must not block.
    if let Some(sink) = sink().lock().unwrap().as_ref() {
        sink(&snapshot);
    }
}

/// The sink the bridge sets once, for every changed snapshot on every engine.
type SnapshotSink = Arc<dyn Fn(&PlaybackSnapshot) + Send + Sync + 'static>;

fn sink() -> &'static Mutex<Option<SnapshotSink>> {
    static SINK: std::sync::OnceLock<Mutex<Option<SnapshotSink>>> = std::sync::OnceLock::new();
    SINK.get_or_init(Default::default)
}

pub fn set_snapshot_sink(new_sink: Option<SnapshotSink>) {
    *sink().lock().unwrap() = new_sink;
}

impl Engine {
    pub fn new(playback: PlaybackController) -> Self {
        Engine { playback, quit: false }
    }
}
