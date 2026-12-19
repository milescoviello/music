//! The line between the queue logic in the engine's `PlaybackController` and the player
//! behind it. (Swift: `AudioOutput` protocol, `AudioOutput.swift`.)
//!
//! One Rust player serves both apps, so there is one output shape: the getters and verbs
//! the controller calls, the controller's answers as a [`Policy`], and everything the
//! output has to say as one [`PlayerEvent`] enum pushed into a channel the controller
//! drains — Swift's `MainActor` callbacks, made explicit.

use std::sync::Arc;
use std::time::SystemTime;

use music_core::models::Song;

use crate::beatmatch::Plan as BeatPlan;
use crate::dsp::DspChain;
use crate::sample_buffer::SampleBuffer;
use crate::track::MediaLocation;

/// How a transition should sound: seconds of crossfade, or `None` for gapless. With
/// `beats`, a beat-matched start for it — the fade the engine's `BeatMatch` planned, or
/// `None` to leave it a plain fade. One answer per transition, where Swift asked
/// `transition` and then `beatMatch` in sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct Fade {
    pub overlap: f64,
    pub beats: Option<BeatPlan>,
}

/// The controller's answers to the questions the player asks about each track.
pub trait Policy: Send + Sync {
    /// Where to find a song's bytes. `None` when it cannot be played from here.
    fn locate(&self, song: &Song) -> Option<MediaLocation>;
    /// The processing chain for one track — its own gain, the shared EQ and limiter.
    fn make_chain(&self, song: &Song) -> Option<DspChain>;
    /// How a transition should sound: seconds of crossfade, or `None` for gapless.
    fn transition(&self, from: &Song, to: &Song) -> Option<Fade>;
}

/// What the output tells the controller. (Swift: the `on*` closures.)
#[derive(Debug, Clone)]
pub enum PlayerEvent {
    /// The output moved on by itself. The song now playing, or `None` when it ran off
    /// the end of the window and the controller has to decide what is next.
    Advanced(Option<String>),
    /// The current track could not be fetched: the server did not answer. The output
    /// holds the track rather than moving on, and the controller decides when to retry.
    Unreachable(String),
    /// A streamed track gave out partway, and the output moved past it: the id, and
    /// where it stopped.
    FailedMidTrack(String, f64),
    /// A track could not be opened at all. `moved_on` when the output went past it by
    /// itself, as the desktop's does; otherwise it holds it.
    CouldNotOpen(String, bool),
    /// Roughly 4 Hz. `is_moving` is false while stalled, so the play tracker does not
    /// credit listening time to a buffering track.
    Tick(f64, bool),
    /// The system's media services restarted underneath the players.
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

/// How the playing track reaches the speaker, as the output knows it: what the file held,
/// the rate the stream runs at, and what is acting on the samples now.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayingFormat {
    pub source: crate::decode::SourceFormat,
    /// The server's conversion is playing, the song's own bytes having failed to open.
    pub converted: bool,
    pub output_rate: u32,
    /// Seconds between a sample being written and being heard.
    pub latency: f64,
    /// The previous track is still fading out under this one.
    pub crossfading: bool,
    /// A fade into the next track is planned, and how long.
    pub fade_planned: Option<f64>,
    /// Playback speed, pitch preserved; 1 is normal.
    pub speed: f64,
    /// The sleep timer's fade, 1 when there is none.
    pub volume: f32,
}

/// The one output: what the controller drives, and what it reads back.
pub trait AudioOutput: Send {
    /// Seconds into the current track.
    fn elapsed(&self) -> f64;
    /// Seconds, or 0 when not yet known.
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
    /// The current track while it has still not opened, and when it was asked for.
    fn unopened(&self) -> Option<Unopened> {
        None
    }
    /// Whether the last `load` found its first song already made and waiting — the next
    /// track, buffered — and moved to it rather than building it again. For the log.
    fn reused_waiting(&self) -> bool {
        false
    }
    /// How the playing track got to sound, counted back from now: when it was made,
    /// ready, processed and started. For the log's line on a slow start.
    fn start_report(&self) -> Option<String> {
        None
    }

    /// How the playing track reaches the speaker, once it has opened.
    fn playing_format(&self) -> Option<PlayingFormat> {
        None
    }

    /// For the sleep-timer fade. Multiplies with any crossfade ramp, never replaces it.
    fn set_volume(&mut self, volume: f32);
    /// Playback speed, pitch preserved. 1 is normal.
    fn set_rate(&mut self, rate: f32);

    /// Loads the current track plus the preload window, seeked to `start_at`.
    fn load(&mut self, window: &[Song], start_at: f64);
    /// Replaces the upcoming part of the window without disturbing what is playing.
    fn update_upcoming(&mut self, songs: &[Song]);
    /// Re-asks every transition: the tracks either side of one were just measured.
    fn refresh_transitions(&mut self);
    /// Rebuilds any not-yet-playing item for a song whose bytes are now elsewhere.
    fn source_changed(&mut self, song_id: &str);

    fn play(&mut self);
    fn pause(&mut self);
    fn seek(&mut self, seconds: f64);
    fn stop(&mut self);

    /// Builds the players again after a media services reset.
    fn replace_players(&mut self);

    /// Where to deliver PCM for the visualiser.
    fn set_spectrum_sink(&mut self, sink: Option<Arc<std::sync::Mutex<SampleBuffer>>>);
}
