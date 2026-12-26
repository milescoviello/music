use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use music_player::backend::Backend;
use music_player::backend::ahead::AheadSink;

use crate::{app_slot, backend_slot, with_engine};

const SETTINGS_SETTLE: Duration = Duration::from_millis(400);

#[uniffi::export(with_foreign)]
pub trait SoundAhead: Send + Sync {
    fn wants_more(&self) -> bool;
    fn enqueue(&self, interleaved_stereo_f32_le: Vec<u8>, first_frame: i64, rate: u32);
    fn set_playing(&self, playing: bool);
    fn set_gain(&self, gain: f32);
    fn flush_until(&self, next_frame: i64, rate: u32);
    fn heard_frame(&self, rate: u32) -> i64;
}

struct PhoneSink(Arc<dyn SoundAhead>);

impl AheadSink for PhoneSink {
    fn wants_more(&self) -> bool {
        self.0.wants_more()
    }
    fn enqueue(&self, interleaved: &[f32], first_frame: i64, rate: u32) {
        let bytes = interleaved.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        self.0.enqueue(bytes, first_frame, rate);
    }
    fn set_playing(&self, playing: bool) {
        self.0.set_playing(playing);
    }
    fn set_gain(&self, gain: f32) {
        self.0.set_gain(gain);
    }
    fn flush_until(&self, next_frame: i64, rate: u32) {
        self.0.flush_until(next_frame, rate);
    }
    fn heard_frame(&self, rate: u32) -> i64 {
        self.0.heard_frame(rate)
    }
}

static SINK: Mutex<Option<Arc<dyn SoundAhead>>> = Mutex::new(None);
static IS_WANTED: AtomicBool = AtomicBool::new(false);
static SETTINGS_CHANGES: AtomicU64 = AtomicU64::new(0);

/// The route is known before the engine starts, so both wait here for it.
pub(crate) fn join(backend: &dyn Backend) {
    if let Some(sink) = SINK.lock().unwrap().clone() {
        backend.set_ahead_sink(Arc::new(PhoneSink(sink)));
    }
    backend.send_ahead(IS_WANTED.load(Ordering::SeqCst));
}

#[uniffi::export]
pub fn register_sound_ahead(sink: Arc<dyn SoundAhead>) {
    *SINK.lock().unwrap() = Some(sink);
}

#[uniffi::export]
pub fn send_sound_ahead(on: bool) {
    IS_WANTED.store(on, Ordering::SeqCst);
    with_engine(move |engine| {
        engine.send(move |engine| {
            let backend = backend_slot().lock().unwrap().clone();
            if backend.is_some_and(|backend| backend.send_ahead(on)) {
                engine.playback.output_switched();
            }
        })
    });
}

#[uniffi::export]
pub fn sound_sent_was_lost() {
    let backend = backend_slot().lock().unwrap().clone();
    if backend.is_some_and(|backend| backend.is_sending_ahead()) {
        with_engine(|engine| engine.send(|engine| engine.playback.output_switched()));
    }
}

/// Seconds of sound have the old settings in them already; made again once a slider stops moving.
pub(crate) fn settings_changed() {
    let Some(app) = app_slot().lock().unwrap().clone() else {
        return;
    };
    let change = SETTINGS_CHANGES.fetch_add(1, Ordering::SeqCst) + 1;
    app.runtime.spawn(async move {
        tokio::time::sleep(SETTINGS_SETTLE).await;
        if SETTINGS_CHANGES.load(Ordering::SeqCst) == change {
            sound_sent_was_lost();
        }
    });
}
