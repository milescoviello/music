use std::sync::Arc;
use std::time::SystemTime;

use music_core::models::Song;

use crate::beatmatch::Plan as BeatPlan;
use crate::dsp::{DspChain, DspStore};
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
    fn sound_settings(&self) -> Option<Arc<DspStore>> {
        None
    }
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    Advanced(Option<String>),
    Unreachable(String),
    FailedMidTrack(String, f64),
    CouldNotOpen(String, bool),
    /// Roughly 4 Hz. The flag is false while stalled: a buffering track earns no listening time.
    Tick(f64, bool),
    MediaServicesReset,
}

/// A request that died, with the phone asleep in the middle of it or a network that dropped, leaves a
/// track that neither opens nor fails, and playing it waits for ever.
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
    fn is_beat_matching(&self) -> bool {
        false
    }
    /// For the log: a stall at 0:00 on a file already on the phone is not a slow network.
    fn waiting_reason(&self) -> Option<String> {
        None
    }
    /// False when nothing is loaded or the current track failed: resuming then is silence.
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
