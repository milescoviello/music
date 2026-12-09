//! The video's own machine: what to open, when the sound stands in for the pictures, and
//! what the screen reads of it. (Swift: `VideoEngine` in `VideoEngine.swift`.)
//!
//! The service relays the two streams; [`VideoPlayer::resolve`] asks for them at the
//! chosen quality (no lock held across the ask, so the screen keeps reading while one is
//! being resolved), and [`VideoPlayer::open`] opens the session at the time asked for.
//! The driver -- the engine's video service -- polls [`VideoPlayer::tick`] and reads
//! [`VideoPlayer::progress`]; Swift's `onProgress`/`onEnd`/`onFailure` callbacks become
//! those reads.

use music_core::video::{VideoClient, VideoQuality};

use crate::video::{Frame, VideoSession};

/// What the screen reads of the video: how far in, how long, and whether it is moving or
/// waiting on the network.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub elapsed: f64,
    pub duration: f64,
    pub is_playing: bool,
    pub is_waiting: bool,
}

/// What one [`VideoPlayer::tick`] found: a failure to show, or the end.
#[derive(Default)]
pub struct Tick {
    pub failure: Option<String>,
    pub ended: bool,
}

/// The streams a video resolves to: the video's address, the song's, and the length.
pub type Resolved = (String, String, f64);

#[derive(Default)]
pub struct VideoPlayer {
    video_id: Option<String>,
    quality: VideoQuality,
    wants_playing: bool,
    duration: f64,
    finished: bool,
    opening: bool,
    /// Why the video stopped, for its screen.
    failure: Option<String>,
    session: Option<VideoSession>,
    generation: u64,
    volume: f32,
}

impl VideoPlayer {
    pub fn new() -> Self {
        Self {
            volume: 1.0,
            ..Default::default()
        }
    }

    /// The Streaming settings' video quality: the tallest, or the height chosen.
    pub fn quality(&self) -> VideoQuality {
        self.quality
    }

    pub fn set_quality(&mut self, quality: VideoQuality) {
        self.quality = quality;
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume;
    }

    /// The streams at the chosen quality, as addresses the session can open. The token
    /// rides on each; a failure is the service's, in words to show.
    pub async fn resolve(video_id: &str, quality: VideoQuality, client: &VideoClient) -> Result<Resolved, String> {
        let streams = client
            .streams(video_id, quality)
            .await
            .map_err(|_| "The video service couldn't open this video.".to_string())?;
        let video = client
            .media_url(&streams.video, &[])
            .ok_or_else(|| "The video service couldn't open this video.".to_string())?;
        let audio = client
            .media_url(&streams.audio, &[])
            .ok_or_else(|| "The video service couldn't open this video.".to_string())?;
        Ok((video.to_string(), audio.to_string(), streams.duration))
    }

    /// Open the resolved streams at the time asked for, showing pictures if a surface is.
    /// The old session stops; a late answer for an older open is dropped.
    pub fn open(&mut self, video_id: &str, streams: Resolved, at: f64, playing: bool, pictures: bool) {
        self.generation += 1;
        if let Some(session) = self.session.take() {
            session.stop();
        }
        self.video_id = Some(video_id.to_string());
        self.wants_playing = playing;
        self.duration = streams.2;
        self.finished = false;
        self.opening = true;
        self.failure = None;
        let mut session = VideoSession::new(&streams.0, &streams.1, at, playing, pictures, self.volume);
        session.start();
        self.session = Some(session);
    }

    /// Asked to play: the session picks it up. (Playing again after it ended is an open
    /// from the top, which the driver does.)
    pub fn play(&mut self) {
        self.wants_playing = true;
        if let Some(session) = self.session.as_ref() {
            session.set_playing(true);
        }
    }

    pub fn pause(&mut self) {
        self.wants_playing = false;
        if let Some(session) = self.session.as_ref() {
            session.set_playing(false);
        }
    }

    pub fn stop(&mut self) {
        self.generation += 1;
        if let Some(session) = self.session.take() {
            session.stop();
        }
        self.video_id = None;
        self.opening = false;
        self.finished = false;
        self.wants_playing = false;
    }

    /// Whether a video stands in for the song.
    pub fn is_open(&self) -> bool {
        self.video_id.is_some()
    }

    /// What the screen reads: how far in, how long, whether it is moving or waiting.
    pub fn progress(&self) -> Progress {
        let now = self.session.as_ref().map(|session| session.clock()).unwrap_or(0.0);
        let elapsed = now.max(0.0).min(if self.duration > 0.0 { self.duration } else { now });
        Progress {
            elapsed,
            duration: self.duration,
            is_playing: self.wants_playing,
            is_waiting: self.opening
                || (self.wants_playing
                    && self
                        .session
                        .as_ref()
                        .map(|session| session.is_waiting())
                        .unwrap_or(false)),
        }
    }

    /// The driver's every-few-hundred-milliseconds read: the failure, the end, and the
    /// pictures dropped while no surface is showing.
    pub fn tick(&mut self) -> Tick {
        let mut tick = Tick::default();
        if let Some(failure) = self.failure.take() {
            tick.failure = Some(failure);
            return tick;
        }
        let Some(session) = self.session.as_ref() else {
            return tick;
        };
        if let Some(failure) = session.failure() {
            self.stop();
            tick.failure = Some(failure);
            return tick;
        }
        session.set_volume(self.volume);
        if session.is_open() {
            self.opening = false;
        }
        if session.has_ended() && !self.finished {
            self.finished = true;
            self.wants_playing = false;
            session.set_playing(false);
            tick.ended = true;
        }
        tick
    }

    /// Pictures wanted again after none were: the session goes back to the time heard
    /// now. (The driver counts the surfaces; this only passes it on.)
    pub fn set_wants_pictures(&mut self, value: bool) {
        if let Some(session) = self.session.as_ref() {
            session.set_wants_pictures(value);
        }
    }

    /// From a surface's frame callback: the picture due now, if it changed.
    pub fn take_frame(&self) -> Option<Frame> {
        self.session.as_ref().and_then(|session| session.take_due())
    }

    /// The pictures dropped while no surface is showing.
    pub fn drop_due(&mut self) {
        if let Some(session) = self.session.as_ref() {
            session.drop_due();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_open_to_start_with() {
        let player = VideoPlayer::new();
        assert!(!player.is_open());
        let progress = player.progress();
        assert_eq!(progress.elapsed, 0.0);
        assert!(!progress.is_playing);
        assert!(!progress.is_waiting);
    }

    #[test]
    fn stopping_clears_everything() {
        let mut player = VideoPlayer::new();
        player.stop();
        assert!(!player.is_open());
        let progress = player.progress();
        assert!(!progress.is_playing);
        assert!(!progress.is_waiting);
    }
}
