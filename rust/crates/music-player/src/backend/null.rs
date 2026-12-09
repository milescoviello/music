//! `MUSIC_AUDIO=null`: no sound system at all. The mixer is asked for audio at the pace a
//! real one would ask, and what it gives is thrown away, so a track plays through in its own
//! time, silently. (Swift: `PulseOutput.startSilentClock`. Without it, a test engine with no
//! sound server "ended" each track at once: cli/BUGS.md ENGINE-1.)

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{Backend, RenderFn};

struct State {
    render: Option<RenderFn>,
    playing: bool,
}

pub struct NullBackend {
    rate: u32,
    state: Arc<(Mutex<State>, Condvar)>,
}

impl NullBackend {
    pub fn new(rate: u32) -> Self {
        let state = Arc::new((
            Mutex::new(State {
                render: None,
                playing: false,
            }),
            Condvar::new(),
        ));
        let clock = state.clone();
        let _ = std::thread::Builder::new()
            .name("Music silent output".into())
            .spawn(move || {
                // Half the 100 ms a real server asks for at a time.
                let chunk = Duration::from_millis(50);
                let frames = (rate as f64 * chunk.as_secs_f64()) as usize;
                let mut buffer = vec![0f32; frames * 2];
                let mut next = Instant::now();
                loop {
                    {
                        let (lock, changed) = &*clock;
                        let mut state = lock.lock().unwrap();
                        // Paused: sleep until played, using no time at all.
                        while !state.playing {
                            state = changed.wait(state).unwrap();
                            next = Instant::now();
                        }
                        if let Some(render) = state.render.as_mut() {
                            render(&mut buffer, frames);
                        }
                    }
                    next += chunk;
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else {
                        next = now;
                    }
                }
            });
        NullBackend { rate, state }
    }
}

impl Backend for NullBackend {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn set_render(&self, render: RenderFn) {
        self.state.0.lock().unwrap().render = Some(render);
    }

    fn set_playing(&self, playing: bool) {
        self.state.0.lock().unwrap().playing = playing;
        self.state.1.notify_all();
    }

    fn with_rendering_held(&self, _flush: bool, body: &mut dyn FnMut()) {
        let _held = self.state.0.lock().unwrap();
        body();
    }

    fn latency(&self) -> f64 {
        0.0
    }
}
