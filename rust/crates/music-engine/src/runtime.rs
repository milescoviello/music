//! Everything that changes playback happens on this one thread, in turn, so a listener called on it must not block.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use music_core::models::Song;
use music_core::slot::Slot;
use music_player::output::PlayerEvent;
use serde::Serialize;

use crate::controller::{Job as ControllerJob, PlayTrouble, PlaybackController};
use crate::models::RepeatMode;

pub type Job = Box<dyn FnOnce(&mut Engine) + Send>;

pub struct Engine {
    pub playback: PlaybackController,
    quit: bool,
}

impl Engine {
    pub fn quit(&mut self) {
        self.quit = true;
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    pub current: Option<Song>,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub is_mixing: bool,
    pub is_time_moving: bool,
    pub elapsed: f64,
    pub duration: f64,
    pub speed: f32,
    pub position: usize,
    pub count: usize,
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
    pub play_generation: u64,
    pub is_self_extending: bool,
    pub is_streaming: bool,
    pub is_opening: bool,
    pub last_saved_at: Option<f64>,
    #[serde(skip)]
    pub playing_format: Option<music_player::output::PlayingFormat>,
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
            is_mixing: p.is_playing && p.output().is_beat_matching(),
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueView {
    pub position: usize,
    pub count: usize,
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

type Listener = Arc<dyn Fn(&PlaybackSnapshot) + Send + Sync>;

#[derive(Clone)]
pub struct EngineHandle {
    jobs: Sender<Job>,
    listeners: Arc<Mutex<Vec<Listener>>>,
    latest: Arc<Mutex<PlaybackSnapshot>>,
}

impl EngineHandle {
    pub fn send(&self, job: impl FnOnce(&mut Engine) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    pub fn ask<R: Send + 'static>(&self, job: impl FnOnce(&mut Engine) -> R + Send + 'static) -> Option<R> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(move |engine| {
            let _ = tx.send(job(engine));
        });
        rx.recv_timeout(Duration::from_secs(10)).ok()
    }

    pub fn subscribe(&self, listener: impl Fn(&PlaybackSnapshot) + Send + Sync + 'static) {
        let current = self.latest.lock().unwrap().clone();
        listener(&current);
        self.listeners.lock().unwrap().push(Arc::new(listener));
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.latest.lock().unwrap().clone()
    }

    pub fn quit(&self) {
        self.send(|engine| engine.quit());
    }
}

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
    let listeners = listeners.lock().unwrap().clone();
    for listener in listeners {
        listener(&snapshot);
    }
    if let Some(sink) = SINK.get() {
        sink(&snapshot);
    }
}

type SnapshotSink = Arc<dyn Fn(&PlaybackSnapshot) + Send + Sync + 'static>;

static SINK: Slot<SnapshotSink> = Slot::new();

pub fn set_snapshot_sink(new_sink: Option<SnapshotSink>) {
    SINK.set(new_sink);
}

impl Engine {
    pub fn new(playback: PlaybackController) -> Self {
        Engine { playback, quit: false }
    }
}
