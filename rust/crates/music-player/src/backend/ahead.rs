use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::Duration;

use super::{CanMakeFn, RenderFn};
use crate::sample_buffer::SampleBuffer;

pub const SECONDS_AHEAD: f64 = 10.0;
const LEAST_LEFT: f64 = 0.1;
const BLOCK: usize = 4_096;
const BLOCK_WHEN_DRY: usize = 480;
const BETWEEN_LOOKS: Duration = Duration::from_millis(20);

pub trait AheadSink: Send + Sync {
    fn wants_more(&self) -> bool;
    fn enqueue(&self, interleaved: &[f32], first_frame: i64, rate: u32);
    fn set_playing(&self, playing: bool);
    fn set_gain(&self, gain: f32);
    fn flush_until(&self, next_frame: i64, rate: u32);
    fn heard_frame(&self, rate: u32) -> i64;
}

struct State {
    sink: Option<Arc<dyn AheadSink>>,
    render: Option<RenderFn>,
    can_make: Option<CanMakeFn>,
    rate: u32,
    playing: bool,
    is_starting: bool,
    sent: i64,
    spectrum: Option<Arc<Mutex<SampleBuffer>>>,
    unheard: VecDeque<(f32, f32)>,
}

type Shared = (Mutex<State>, Condvar);

pub struct AheadOutput {
    shared: Arc<Shared>,
}

impl AheadOutput {
    pub fn new(rate: u32) -> AheadOutput {
        let state = State {
            sink: None,
            render: None,
            can_make: None,
            is_starting: true,
            rate,
            playing: false,
            sent: 0,
            spectrum: None,
            unheard: VecDeque::new(),
        };
        let shared = Arc::new((Mutex::new(state), Condvar::new()));
        let for_thread = Arc::downgrade(&shared);
        std::thread::Builder::new()
            .name("Music output ahead".into())
            .spawn(move || keep_ahead(&for_thread))
            .expect("a thread");
        AheadOutput { shared }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.shared.0.lock().unwrap()
    }

    pub fn set_sink(&self, sink: Arc<dyn AheadSink>) {
        self.state().sink = Some(sink);
    }

    pub fn has_sink(&self) -> bool {
        self.state().sink.is_some()
    }

    pub fn set_render(&self, render: RenderFn) {
        self.state().render = Some(render);
    }

    pub fn set_can_make(&self, can_make: CanMakeFn) {
        self.state().can_make = Some(can_make);
    }

    pub fn set_spectrum(&self, spectrum: Option<Arc<Mutex<SampleBuffer>>>) {
        self.state().spectrum = spectrum;
    }

    pub fn set_gain(&self, gain: f32) {
        if let Some(sink) = &self.state().sink {
            sink.set_gain(gain);
        }
    }

    pub fn set_playing(&self, playing: bool) {
        let mut state = self.state();
        state.playing = playing;
        if let Some(sink) = &state.sink {
            sink.set_playing(playing);
        }
        self.shared.1.notify_all();
    }

    pub fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut()) {
        let mut state = self.state();
        body();
        if flush {
            state.start_over();
        }
    }

    pub fn latency(&self) -> f64 {
        self.state().seconds_waiting().max(0.0)
    }
}

impl State {
    fn heard(&self) -> i64 {
        self.sink.as_ref().map_or(self.sent, |sink| sink.heard_frame(self.rate))
    }

    fn seconds_waiting(&self) -> f64 {
        (self.sent - self.heard()) as f64 / self.rate as f64
    }

    fn start_over(&mut self) {
        self.is_starting = true;
        self.unheard.clear();
        if let Some(sink) = &self.sink {
            sink.flush_until(self.sent, self.rate);
        }
    }

    fn send_one_block(&mut self, block: &mut [f32]) -> bool {
        let Some(sink) = self.sink.clone() else { return false };
        if self.seconds_waiting() < 0.0 {
            self.start_over();
        }
        let waiting = self.seconds_waiting();
        self.show_what_is_heard();
        if waiting >= SECONDS_AHEAD || !sink.wants_more() {
            return false;
        }
        // The sink's clock waits for the first block, so a start waits for the song; later the clock
        // runs on, and a song run dry has to leave silence.
        let frames = if self.can_make.as_ref().is_none_or(|can_make| can_make(BLOCK)) {
            BLOCK
        } else if waiting < LEAST_LEFT && !self.is_starting {
            BLOCK_WHEN_DRY
        } else {
            return false;
        };
        let Some(render) = self.render.as_mut() else {
            return false;
        };
        let block = &mut block[..frames * 2];
        render(block, frames);
        self.is_starting = false;
        for sample in block.iter_mut().filter(|sample| !sample.is_finite()) {
            *sample = 0.0;
        }
        sink.enqueue(block, self.sent, self.rate);
        self.sent += frames as i64;
        if self.spectrum.is_some() {
            self.unheard
                .extend(block.as_chunks::<2>().0.iter().map(|[left, right]| (*left, *right)));
        }
        true
    }

    fn show_what_is_heard(&mut self) {
        let Some(spectrum) = self.spectrum.clone() else { return };
        let still_to_come = (self.sent - self.heard()).max(0) as usize;
        let heard = self.unheard.len().saturating_sub(still_to_come);
        if heard > 0
            && let Ok(mut spectrum) = spectrum.try_lock()
        {
            let (left, right): (Vec<f32>, Vec<f32>) = self.unheard.drain(..heard).unzip();
            spectrum.sample_rate = self.rate as f64;
            spectrum.write_stereo(&left, &right);
        }
    }
}

fn keep_ahead(shared: &Weak<Shared>) {
    let mut block = vec![0.0; BLOCK * 2];
    while let Some(shared) = shared.upgrade() {
        let (lock, changed) = &*shared;
        let mut state = lock.lock().unwrap();
        if !state.playing {
            state = changed.wait_timeout(state, Duration::from_secs(1)).unwrap().0;
        }
        let has_sent = state.playing && state.send_one_block(&mut block);
        drop(state);
        if !has_sent {
            std::thread::sleep(BETWEEN_LOOKS);
        }
    }
}

#[cfg(test)]
mod tests;
