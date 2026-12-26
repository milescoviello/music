use std::sync::{Arc, Mutex};

use super::ahead::{AheadOutput, AheadSink};
use super::{Backend, CanMakeFn, OutputDevice, RenderFn};
use crate::sample_buffer::SampleBuffer;

pub struct SwitchedOutput {
    live: Arc<dyn Backend>,
    ahead: AheadOutput,
    render: Arc<Mutex<Option<RenderFn>>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    is_ahead: bool,
    /// Between a switch and the player starting over, neither output knows how far behind it was.
    latency_at_switch: Option<f64>,
}

impl SwitchedOutput {
    pub fn new(live: Arc<dyn Backend>) -> SwitchedOutput {
        SwitchedOutput {
            ahead: AheadOutput::new(live.rate()),
            live,
            render: Arc::default(),
            state: Mutex::default(),
        }
    }

    fn is_ahead(&self) -> bool {
        self.state.lock().unwrap().is_ahead
    }

    fn shared_render(&self) -> RenderFn {
        let render = self.render.clone();
        Box::new(move |samples, frames| match render.lock().unwrap().as_mut() {
            Some(render) => render(samples, frames),
            None => samples.fill(0.0),
        })
    }
}

impl Backend for SwitchedOutput {
    fn rate(&self) -> u32 {
        self.live.rate()
    }

    fn set_ahead_sink(&self, sink: Arc<dyn AheadSink>) {
        self.ahead.set_sink(sink);
    }

    fn send_ahead(&self, on: bool) -> bool {
        let on = on && self.ahead.has_sink();
        let mut state = self.state.lock().unwrap();
        if state.is_ahead == on {
            return false;
        }
        let latency = if on { self.live.latency() } else { self.ahead.latency() };
        state.latency_at_switch = Some(latency);
        state.is_ahead = on;
        self.live.set_playing(false);
        self.ahead.set_playing(false);
        true
    }

    fn is_sending_ahead(&self) -> bool {
        self.is_ahead()
    }

    fn set_render(&self, render: RenderFn) {
        *self.render.lock().unwrap() = Some(render);
        self.live.set_render(self.shared_render());
        self.ahead.set_render(self.shared_render());
    }

    fn set_can_make(&self, can_make: CanMakeFn) {
        self.ahead.set_can_make(can_make);
    }

    fn set_spectrum(&self, spectrum: Option<Arc<Mutex<SampleBuffer>>>) {
        self.ahead.set_spectrum(spectrum);
    }

    fn set_gain(&self, gain: f32) -> bool {
        self.ahead.set_gain(gain);
        self.is_ahead()
    }

    fn set_playing(&self, playing: bool) {
        if self.is_ahead() {
            self.ahead.set_playing(playing);
        } else {
            self.live.set_playing(playing);
        }
    }

    fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut()) {
        if self.is_ahead() {
            self.ahead.with_rendering_held(flush, body);
        } else {
            self.live.with_rendering_held(flush, body);
        }
        if flush {
            self.state.lock().unwrap().latency_at_switch = None;
        }
    }

    fn latency(&self) -> f64 {
        let state = self.state.lock().unwrap();
        match state.latency_at_switch {
            Some(latency) => latency,
            None if state.is_ahead => self.ahead.latency(),
            None => self.live.latency(),
        }
    }

    fn set_volume(&self, level: f64) {
        self.live.set_volume(level);
    }

    fn set_on_cork(&self, callback: Box<dyn Fn(bool) + Send + Sync>) {
        self.live.set_on_cork(callback);
    }

    fn set_on_output(&self, callback: Box<dyn Fn(OutputDevice) + Send + Sync>) {
        self.live.set_on_output(callback);
    }

    fn set_on_lost(&self, callback: Box<dyn Fn() + Send + Sync>) {
        self.live.set_on_lost(callback);
    }

    fn set_on_volume(&self, callback: Box<dyn Fn(f64) + Send + Sync>) {
        self.live.set_on_volume(callback);
    }

    fn restart(&self) {
        self.live.restart();
    }
}
