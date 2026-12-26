use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub mod ahead;
#[cfg(target_vendor = "apple")]
pub mod apple;
#[cfg(all(target_os = "linux", feature = "system-output"))]
pub mod direct;
#[cfg(all(target_os = "linux", feature = "system-output"))]
pub mod linux;
pub mod null;
#[cfg(all(test, target_os = "linux", feature = "system-output"))]
mod private_server;
#[cfg(all(target_os = "linux", feature = "system-output"))]
pub mod pulse;
pub mod switched;

use crate::sample_buffer::SampleBuffer;
use ahead::AheadSink;

pub type RenderFn = Box<dyn FnMut(&mut [f32], usize) + Send>;
pub type CanMakeFn = Box<dyn Fn(usize) -> bool + Send>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectReading {
    pub bits: Option<u32>,
    pub scales_samples: bool,
    pub refused: Option<String>,
}

pub trait Backend: Send + Sync {
    /// Frames per second the stream runs at: the sound server's own rate, so the only
    /// resampling is the decoder's, once per track.
    fn rate(&self) -> u32;
    fn rate_for(&self, _track: Option<u32>) -> u32 {
        self.rate()
    }
    fn open_for(&self, _track: Option<u32>) -> u32 {
        self.rate()
    }
    fn set_direct(&self, _device: Option<&str>, _level: Option<f64>) {}
    fn direct_reading(&self) -> Option<DirectReading> {
        None
    }
    fn set_ahead_sink(&self, _sink: Arc<dyn AheadSink>) {}
    fn send_ahead(&self, _on: bool) -> bool {
        false
    }
    fn is_sending_ahead(&self) -> bool {
        false
    }
    fn set_can_make(&self, _can_make: CanMakeFn) {}
    fn set_spectrum(&self, _spectrum: Option<Arc<Mutex<SampleBuffer>>>) {}
    fn set_gain(&self, _gain: f32) -> bool {
        false
    }
    fn set_render(&self, render: RenderFn);
    fn set_playing(&self, playing: bool);
    /// Runs `body` with the render callback held off, for changes that must land between
    /// two buffers -- and, with `flush`, for those that must be heard at once (a skip, a
    /// seek): what is buffered ahead is dropped.
    fn with_rendering_held(&self, flush: bool, body: &mut dyn FnMut());
    fn latency(&self) -> f64;
    fn set_volume(&self, _level: f64) {}
    fn set_on_cork(&self, _callback: Box<dyn Fn(bool) + Send + Sync>) {}
    fn set_on_output(&self, _callback: Box<dyn Fn(OutputDevice) + Send + Sync>) {}
    fn set_on_lost(&self, _callback: Box<dyn Fn() + Send + Sync>) {}
    fn set_on_volume(&self, _callback: Box<dyn Fn(f64) + Send + Sync>) {}
    /// Builds the output stream again, playing if it was: the system's audio services
    /// restarted (the phone's media services reset), and the stream from before is dead.
    fn restart(&self) {}
}

pub fn system() -> Arc<dyn Backend> {
    if std::env::var("MUSIC_AUDIO").as_deref() == Ok("null") {
        return Arc::new(null::NullBackend::new(48_000));
    }
    #[cfg(all(target_os = "linux", feature = "system-output"))]
    {
        if let Some(output) = linux::LinuxOutput::connect() {
            return Arc::new(output);
        }
        crate::log::record("audio", "no sound server: playing silently");
        Arc::new(null::NullBackend::new(48_000))
    }
    #[cfg(target_vendor = "apple")]
    {
        match apple::AppleBackend::new() {
            Some(live) => Arc::new(switched::SwitchedOutput::new(Arc::new(live))),
            None => Arc::new(null::NullBackend::new(48_000)),
        }
    }
    #[cfg(not(any(all(target_os = "linux", feature = "system-output"), target_vendor = "apple")))]
    {
        Arc::new(null::NullBackend::new(48_000))
    }
}

pub struct ManualBackend {
    rate: AtomicU32,
    follows_tracks: bool,
    render: Mutex<Option<RenderFn>>,
    playing: Mutex<bool>,
    pub flushes: Mutex<usize>,
}

impl ManualBackend {
    pub fn new(rate: u32) -> Self {
        ManualBackend {
            rate: AtomicU32::new(rate),
            follows_tracks: false,
            render: Mutex::new(None),
            playing: Mutex::new(false),
            flushes: Mutex::new(0),
        }
    }

    pub fn following_tracks() -> Self {
        ManualBackend {
            follows_tracks: true,
            ..Self::new(48_000)
        }
    }

    pub fn is_playing(&self) -> bool {
        *self.playing.lock().unwrap()
    }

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
        self.rate.load(Ordering::SeqCst)
    }

    fn rate_for(&self, track: Option<u32>) -> u32 {
        track.filter(|_| self.follows_tracks).unwrap_or(self.rate())
    }

    fn open_for(&self, track: Option<u32>) -> u32 {
        self.rate.store(self.rate_for(track), Ordering::SeqCst);
        self.rate()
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
