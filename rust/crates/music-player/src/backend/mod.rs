//! Where the mixer's samples go: the one stream to the sound system.
//!
//! Pull-driven everywhere. The sound system asks for audio when its buffer has room, on its
//! own thread, and the render callback fills exactly what was asked for -- which is how the
//! mixer gets to decide every sample, and so how gapless joins and fades are exact rather
//! than timed.
//!
//! - **PulseAudio** on Linux (PipeWire serves the same API), as the Swift desktop did:
//!   `PULSE_SINK`/`PULSE_SERVER` route it, the stream is named "Music" with the music role,
//!   and the sound server's cork requests (a call) reach the app.
//! - **CoreAudio** on the phone, through cpal; the Swift side owns the audio session.
//! - **Null**: `MUSIC_AUDIO=null` (test copies) -- no sound system at all; the mixer is
//!   pulled at real-time pace and the samples dropped, so tracks play through silently in
//!   their own time.
//! - **Manual**: tests pull frames themselves, so every join and fade is checked exactly.

use std::sync::{Arc, Mutex};

#[cfg(target_vendor = "apple")]
pub mod apple;
pub mod null;
#[cfg(all(target_os = "linux", feature = "system-output"))]
pub mod pulse;

/// Fills `frames` interleaved stereo frames.
pub type RenderFn = Box<dyn FnMut(&mut [f32], usize) + Send>;

/// The device the music is on: a stable id (for per-output EQ) and the name people see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
}

pub trait Backend: Send + Sync {
    /// Frames per second the stream runs at: the sound server's own rate, so the only
    /// resampling is the decoder's, once per track.
    fn rate(&self) -> u32;
    fn set_render(&self, render: RenderFn);
    /// Plays or pauses the stream. Pausing keeps what is buffered for the resume.
    fn set_playing(&self, playing: bool);
    /// Runs `body` with the render callback held off, for changes that must land between
    /// two buffers -- and, with `flush`, for those that must be heard at once (a skip, a
    /// seek): what is buffered ahead is dropped.
    fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut());
    /// Seconds between a sample being written now and being heard.
    fn latency(&self) -> f64;
    /// The stream's own volume, 0...1, as the desktop's mixer shows it.
    fn set_volume(&self, _level: f64) {}
    /// What the sound server asks of the music: `true` to stand aside (a call), `false` to
    /// carry on.
    fn set_on_cork(&self, _callback: Box<dyn Fn(bool) + Send + Sync>) {}
    /// Told whenever the stream lands on a device.
    fn set_on_output(&self, _callback: Box<dyn Fn(OutputDevice) + Send + Sync>) {}
    /// The device the music was on has gone -- headphones out, a headset off: pause rather
    /// than carry on aloud.
    fn set_on_lost(&self, _callback: Box<dyn Fn() + Send + Sync>) {}
    /// The stream's volume changed elsewhere (the panel's mixer), 0...1.
    fn set_on_volume(&self, _callback: Box<dyn Fn(f64) + Send + Sync>) {}
    /// Builds the output stream again, playing if it was: the system's audio services
    /// restarted (the phone's media services reset), and the stream from before is dead.
    fn restart(&self) {}
}

/// The output for this process: Null when `MUSIC_AUDIO=null`, else the platform's.
pub fn system() -> Arc<dyn Backend> {
    if std::env::var("MUSIC_AUDIO").as_deref() == Ok("null") {
        return Arc::new(null::NullBackend::new(48_000));
    }
    #[cfg(all(target_os = "linux", feature = "system-output"))]
    {
        if let Some(pulse) = pulse::PulseBackend::connect() {
            return Arc::new(pulse);
        }
        crate::log::record("audio", "no sound server: playing silently");
        Arc::new(null::NullBackend::new(48_000))
    }
    #[cfg(target_vendor = "apple")]
    {
        match apple::AppleBackend::new() {
            Some(b) => Arc::new(b),
            None => Arc::new(null::NullBackend::new(48_000)),
        }
    }
    #[cfg(not(any(all(target_os = "linux", feature = "system-output"), target_vendor = "apple")))]
    {
        Arc::new(null::NullBackend::new(48_000))
    }
}

/// For tests: nothing runs on its own; `pull` renders on demand.
pub struct ManualBackend {
    rate: u32,
    render: Mutex<Option<RenderFn>>,
    playing: Mutex<bool>,
    pub flushes: Mutex<usize>,
}

impl ManualBackend {
    pub fn new(rate: u32) -> Self {
        ManualBackend {
            rate,
            render: Mutex::new(None),
            playing: Mutex::new(false),
            flushes: Mutex::new(0),
        }
    }

    pub fn is_playing(&self) -> bool {
        *self.playing.lock().unwrap()
    }

    /// Renders `frames` interleaved stereo frames, as the sound system would ask for them;
    /// silence while paused.
    pub fn pull(&self, frames: usize) -> Vec<f32> {
        let mut out = vec![0f32; frames * 2];
        if self.is_playing()
            && let Some(render) = self.render.lock().unwrap().as_mut()
        {
            render(&mut out, frames);
        }
        out
    }
}

impl Backend for ManualBackend {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn set_render(&self, render: RenderFn) {
        *self.render.lock().unwrap() = Some(render);
    }

    fn set_playing(&self, playing: bool) {
        *self.playing.lock().unwrap() = playing;
    }

    fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut()) {
        let _held = self.render.lock().unwrap();
        body();
        if flush {
            *self.flushes.lock().unwrap() += 1;
        }
    }

    fn latency(&self) -> f64 {
        0.0
    }
}
