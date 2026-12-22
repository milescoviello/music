use std::sync::Arc;
use std::time::SystemTime;

use music_core::models::Song;

use crate::beatmatch::Plan as BeatPlan;
use crate::dsp::DspChain;
use crate::sample_buffer::SampleBuffer;
use crate::track::MediaLocation;

#[derive(Debug, Clone, PartialEq)]
pub struct Fade {
    pub overlap: f64,
    pub beats: Option<BeatPlan>,
    pub plain_because: Option<String>,
}

pub trait Policy: Send + Sync {
    fn locate(&self, song: &Song) -> Option<MediaLocation>;
    fn make_chain(&self, song: &Song) -> Option<DspChain>;
    fn transition(&self, from: &Song, to: &Song) -> Option<Fade>;
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    Advanced(Option<String>),
    Unreachable(String),
    FailedMidTrack(String, f64),
    CouldNotOpen(String, bool),
    /// Roughly 4 Hz. `is_moving` is false while stalled, so the play tracker does not
    /// credit listening time to a buffering track.
    Tick(f64, bool),
    MediaServicesReset,
}

/// The current track while it has still not opened, and when it was asked for; `None`
/// once it has, or with nothing loaded. A request that died — the phone asleep in the
/// middle of it, a network that dropped — leaves a track that neither opens nor fails,
/// and playing it waits for ever.
#[derive(Debug, Clone, PartialEq)]
pub struct Unopened {
    pub song_id: String,
    pub since: SystemTime,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayingFormat {
    pub source: crate::decode::SourceFormat,
    pub converted: bool,
    pub output_rate: u32,
    pub latency: f64,
    pub crossfading: bool,
    pub fade_planned: Option<crate::mixer::FadePlan>,
    pub speed: f64,
    pub volume: f32,
}

pub trait AudioOutput: Send {
    fn elapsed(&self) -> f64;
    fn duration(&self) -> f64;
    fn is_buffering(&self) -> bool;
    /// Why, while `is_buffering`, in the platform's own words; `None` when it does not
    /// say. For the log: a stall at 0:00 on a file already on the phone is not a slow
    /// network, and without this the log could not tell what it was.
    fn waiting_reason(&self) -> Option<String> {
        None
    }
    /// Whether there is a current track to resume. False when nothing is loaded or the
    /// current track failed to load; resuming then is silence, so the controller loads
    /// it again instead.
    fn holds_current(&self) -> bool;
    fn unopened(&self) -> Option<Unopened> {
        None
    }
    fn reused_waiting(&self) -> bool {
        false
    }
    fn start_report(&self) -> Option<String> {
        None
    }

    fn playing_format(&self) -> Option<PlayingFormat> {
        None
    }

    /// For the sleep-timer fade. Multiplies with any crossfade ramp, never replaces it.
    fn set_volume(&mut self, volume: f32);
    fn set_rate(&mut self, rate: f32);

    fn load(&mut self, window: &[Song], start_at: f64);
    fn update_upcoming(&mut self, songs: &[Song]);
    fn refresh_transitions(&mut self);
    fn source_changed(&mut self, song_id: &str);

    fn play(&mut self);
    fn pause(&mut self);
    fn seek(&mut self, seconds: f64);
    fn stop(&mut self);

    fn replace_players(&mut self);

    fn set_spectrum_sink(&mut self, sink: Option<Arc<std::sync::Mutex<SampleBuffer>>>);
}
