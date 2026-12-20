//! The player the remote server drives: the engine thread behind every call.
//!
//! The server lives on the app's async runtime; the controller lives on the engine
//! thread. Reads go through the runtime's deduplicated snapshot (or an `ask` for the
//! queue itself), writes are jobs -- so a command from the phone does exactly what the
//! app's own button does: Sweet Fades, Autoplay, the recently played shelf included.

use std::sync::{Arc, Mutex};

use crate::dates::Date;
use crate::models::Song;
use crate::queue::PlaybackQueue;
use crate::runtime::EngineHandle;
use crate::signal_path::SignalPath;
use crate::stations::Station;

use super::{RemoteState, server::Player};

pub struct EnginePlayer {
    engine: EngineHandle,
    /// The app's stream volume, mirrored so the phone's slider reads without a round trip
    /// -- and so the app's own slider keeps this mirror current.
    volume: Arc<Mutex<f64>>,
    set_volume: Arc<dyn Fn(f64) + Send + Sync>,
    signal_path: Option<Arc<dyn Fn() -> SignalPath + Send + Sync>>,
}

impl EnginePlayer {
    pub fn new(engine: EngineHandle, volume: Arc<Mutex<f64>>, set_volume: Arc<dyn Fn(f64) + Send + Sync>) -> Self {
        Self {
            engine,
            volume,
            set_volume,
            signal_path: None,
        }
    }

    /// Sends the signal path of what plays with each state (`App::signal_path`).
    pub fn with_signal_path(mut self, path: impl Fn() -> SignalPath + Send + Sync + 'static) -> Self {
        self.signal_path = Some(Arc::new(path));
        self
    }
}

impl Player for EnginePlayer {
    fn queue(&self) -> PlaybackQueue {
        self.engine.ask(|e| e.playback.queue().clone()).unwrap_or_default()
    }
    fn is_playing(&self) -> bool {
        self.engine.snapshot().is_playing
    }
    fn is_buffering(&self) -> bool {
        self.engine.snapshot().is_buffering
    }
    fn play(&self, handing_off: bool) {
        self.engine.send(move |e| e.playback.play(handing_off));
    }
    fn pause(&self) {
        self.engine.send(|e| e.playback.pause());
    }
    fn next(&self) {
        self.engine.send(|e| e.playback.next());
    }
    fn previous(&self) {
        self.engine.send(|e| e.playback.previous());
    }
    fn seek(&self, seconds: f64) {
        self.engine.send(move |e| e.playback.seek(seconds));
    }
    fn skip(&self, by: f64) {
        self.engine.send(move |e| e.playback.skip_by(by));
    }
    fn set_speed(&self, value: f32) {
        self.engine.send(move |e| e.playback.set_speed(value));
    }
    fn start_over(&self) {
        self.engine.send(|e| e.playback.start_over());
    }
    #[allow(clippy::too_many_arguments)]
    fn play_songs(
        &self,
        songs: Vec<Song>,
        index: usize,
        source: &str,
        shuffled: bool,
        start_at: f64,
        station: Option<Station>,
    ) {
        let source = source.to_string();
        self.engine.send(move |e| {
            e.playback
                .play_songs(songs, index, &source, shuffled, start_at, station)
        });
    }
    /// Loads without playing, as a queue picked up from another device is: the track the
    /// other device was on, at the place it had reached.
    fn adopt(&self, songs: Vec<Song>, current_id: &str, position_seconds: f64, source: &str, station: Option<Station>) {
        let index = songs.iter().position(|s| s.id == current_id).unwrap_or(0);
        let source = source.to_string();
        self.engine.send(move |e| {
            e.playback
                .adopt(songs, index, position_seconds, &source, station, false)
        });
    }
    fn play_next(&self, songs: Vec<Song>) {
        self.engine.send(move |e| e.playback.play_next(songs));
    }
    fn add_to_up_next(&self, songs: Vec<Song>) {
        self.engine.send(move |e| e.playback.add_to_up_next(songs));
    }
    fn append(&self, songs: Vec<Song>) {
        self.engine.send(move |e| e.playback.append(songs));
    }
    fn jump(&self, order_index: usize) {
        self.engine.send(move |e| e.playback.jump(order_index));
    }
    fn remove_from_queue(&self, order_index: usize) {
        self.engine.send(move |e| e.playback.remove_from_queue(order_index));
    }
    fn move_in_queue(&self, from: usize, to: usize) {
        self.engine.send(move |e| e.playback.move_in_queue(from, to));
    }
    fn clear_queue(&self) {
        self.engine.send(|e| e.playback.clear_queue());
    }
    fn toggle_shuffle(&self) {
        self.engine.send(|e| e.playback.toggle_shuffle());
    }
    fn cycle_repeat(&self) {
        self.engine.send(|e| e.playback.cycle_repeat());
    }
    fn volume(&self) -> f64 {
        *self.volume.lock().unwrap()
    }
    fn set_volume(&self, value: f64) {
        *self.volume.lock().unwrap() = value.clamp(0.0, 1.0);
        (self.set_volume)(value.clamp(0.0, 1.0));
    }
    /// What a player screen shows, as of the moment it was read.
    fn remote_state(&self) -> RemoteState {
        let s = self.engine.snapshot();
        RemoteState {
            song: s.current,
            is_playing: s.is_playing,
            is_buffering: s.is_buffering,
            elapsed: s.elapsed,
            duration: s.duration,
            speed: s.speed as f64,
            volume: *self.volume.lock().unwrap(),
            position: s.position,
            repeat_mode: s.repeat,
            can_add_to_up_next: s.can_add_to_up_next,
            media_time: None,
            at_uptime: None,
            rate: None,
            output_latency: None,
            signal_path: self.signal_path.as_ref().map(|path| path()),
        }
    }
    /// When this device's queue last changed or moved: who listened last.
    fn last_saved_at(&self) -> Option<Date> {
        self.engine.ask(|e| e.playback.last_saved_at).flatten()
    }
    /// Where a handoff is going: pause without telling the server, since the new device
    /// now owns the queue.
    fn release(&self, to: Option<&str>) {
        let to = to.map(str::to_string);
        self.engine.send(move |e| e.playback.release(to.as_deref()));
    }
    fn live(&self) -> super::server::Live {
        self.engine
            .ask(|e| {
                let queue = e.playback.queue();
                super::server::Live {
                    list: if queue.order.is_empty() {
                        String::new()
                    } else {
                        format!("v{}", e.playback.queue_version)
                    },
                    position: queue.position,
                    count: queue.order.len(),
                    elapsed_now: e.playback.elapsed_now(),
                    playing_elsewhere: e.playback.remote.is_some(),
                    is_time_moving: e.playback.is_time_moving(),
                }
            })
            .unwrap_or_default()
    }
    fn list_id(&self) -> String {
        self.engine
            .ask(|e| {
                let queue = e.playback.queue();
                if queue.order.is_empty() {
                    String::new()
                } else {
                    queue.list_id()
                }
            })
            .unwrap_or_default()
    }
    fn window(&self) -> super::RemoteQueue {
        self.engine
            .ask(|e| super::RemoteQueue::from_queue(e.playback.queue()))
            .unwrap_or_else(|| super::RemoteQueue {
                offset: 0,
                count: 0,
                songs: Vec::new(),
                source: String::new(),
                is_shuffled: false,
                station: None,
            })
    }
}
