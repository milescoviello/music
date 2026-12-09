//! Stops playback after a while, or at the end of the current track (Swift
//! `SleepTimer`).
//!
//! Deliberately a wall-clock deadline rather than a countdown that gets decremented:
//! the app is suspended for most of the time the timer is running, so a tick-based
//! countdown would silently stall and the music would never stop. A stored `Date` is
//! correct however long the process was frozen.
//!
//! The fade matters more than it sounds: cutting audio dead at 30:00 will wake you up,
//! which defeats the entire purpose.

use std::sync::Arc;

use crate::dates::Date;
use crate::models::Song;

pub enum Mode {
    Off,
    At(Date),
    /// Stop when the track that is playing now finishes.
    EndOfTrack,
    /// Stop when the album playing runs out -- the next track is from another album,
    /// or there is no next track.
    EndOfAlbum(String),
}

impl Default for Mode {
    fn default() -> Self {
        Self::Off
    }
}

pub struct SleepTimer {
    mode: Mode,
    /// Set by whoever owns playback; the timer itself knows nothing about audio.
    on_fire: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for SleepTimer {
    fn default() -> Self {
        Self {
            mode: Mode::Off,
            on_fire: None,
        }
    }
}

impl SleepTimer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Plexamp's list.
    pub const MINUTE_OPTIONS: [i64; 5] = [5, 10, 15, 30, 60];

    pub fn set_on_fire(&mut self, on_fire: Arc<dyn Fn() + Send + Sync>) {
        self.on_fire = Some(on_fire);
    }

    pub fn is_armed(&self) -> bool {
        !matches!(self.mode, Mode::Off)
    }

    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// Nil when not armed. Recomputed on read rather than stored, so it stays right
    /// across suspension.
    pub fn remaining(&self) -> Option<f64> {
        match &self.mode {
            Mode::At(deadline) => Some((deadline.0 - Date::now().0).max(0.0)),
            _ => None,
        }
    }

    pub fn label(&self) -> Option<String> {
        match &self.mode {
            Mode::Off => None,
            Mode::EndOfTrack => Some("End of track".into()),
            Mode::EndOfAlbum(_) => Some("End of album".into()),
            Mode::At(_) => {
                let remaining = self.remaining()?;
                let minutes = (remaining / 60.0).floor() as i64 + if remaining % 60.0 > 0.0 { 1 } else { 0 };
                Some(if minutes <= 1 {
                    "1 min".into()
                } else {
                    format!("{} min", minutes)
                })
            }
        }
    }

    pub fn arm(&mut self, minutes: i64) {
        self.cancel();
        self.mode = Mode::At(Date::now().adding(minutes as f64 * 60.0));
    }

    /// The deadline passing: what the controller's tick calls. One fire, then off.
    pub fn check(&mut self, now: Date) -> bool {
        if let Mode::At(deadline) = self.mode {
            if now.0 >= deadline.0 {
                self.stop();
                if let Some(on_fire) = &self.on_fire {
                    on_fire();
                }
                return true;
            }
        }
        false
    }

    pub fn arm_end_of_track(&mut self) {
        self.cancel();
        self.mode = Mode::EndOfTrack;
    }

    pub fn arm_end_of_album(&mut self, album_id: &str) {
        self.cancel();
        self.mode = Mode::EndOfAlbum(album_id.into());
    }

    pub fn cancel(&mut self) {
        self.mode = Mode::Off;
    }

    /// Called by the player when a track finishes, with the one it is moving on to (nil
    /// at the end of the queue), so the two track-bound modes can act on the only event
    /// that defines them. True when one of them is done: the caller then stops at the
    /// start of `next` itself.
    ///
    /// Not through `on_fire`, which fades out over six seconds. That is right for a
    /// deadline in the middle of a song, and wrong at the end of one: by the time a track
    /// has finished the next one is already playing, so "End of track" played six seconds
    /// of the next song, fading, and left it paused six seconds in.
    pub fn track_did_finish(&mut self, next: Option<&Song>) -> bool {
        match &self.mode {
            Mode::EndOfTrack => {
                self.cancel();
                true
            }
            Mode::EndOfAlbum(album_id) => {
                if next.and_then(|s| s.album_id.as_deref()) == Some(album_id.as_str()) {
                    return false;
                }
                self.cancel();
                true
            }
            Mode::Off | Mode::At(_) => false,
        }
    }

    fn stop(&mut self) {
        self.mode = Mode::Off;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::song;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn song_with_album(id: &str, album: &str) -> Song {
        let mut s = song(id, id);
        s.album_id = Some(album.into());
        s
    }

    /// The track-bound modes stop at the boundary themselves, rather than through the
    /// fade `onFire` runs -- which, a track having already ended, faded out six seconds
    /// of the next song.
    #[test]
    fn end_of_track_stops_at_the_boundary_without_the_fade() {
        let mut timer = SleepTimer::new();
        let faded = Arc::new(AtomicBool::new(false));
        let flag = faded.clone();
        timer.set_on_fire(Arc::new(move || flag.store(true, Ordering::SeqCst)));
        timer.arm_end_of_track();

        assert!(timer.track_did_finish(Some(&song_with_album("b", "x"))));
        assert!(!timer.is_armed());
        assert!(!faded.load(Ordering::SeqCst));
        // Once only.
        assert!(!timer.track_did_finish(Some(&song_with_album("c", "x"))));
    }

    #[test]
    fn end_of_album_waits_for_another_album() {
        let mut timer = SleepTimer::new();
        timer.arm_end_of_album("x");
        assert!(!timer.track_did_finish(Some(&song_with_album("b", "x"))));
        assert!(timer.is_armed());
        assert!(timer.track_did_finish(Some(&song_with_album("c", "y"))));
        assert!(!timer.is_armed());
    }

    #[test]
    fn end_of_album_stops_at_the_end_of_the_queue() {
        let mut timer = SleepTimer::new();
        timer.arm_end_of_album("x");
        assert!(timer.track_did_finish(None));
    }

    #[test]
    fn a_deadline_is_not_a_track_boundary() {
        let mut timer = SleepTimer::new();
        timer.arm(30);
        assert!(!timer.track_did_finish(None));
        assert!(timer.is_armed());
        timer.cancel();
    }

    #[test]
    fn the_deadline_fires_once_and_only_then() {
        let mut timer = SleepTimer::new();
        let fires = Arc::new(AtomicBool::new(false));
        let flag = fires.clone();
        timer.set_on_fire(Arc::new(move || flag.store(true, Ordering::SeqCst)));
        timer.arm(1);
        let before = Date::now();
        assert!(!timer.check(before.adding(30.0)));
        assert!(timer.check(before.adding(61.0)));
        assert!(!timer.is_armed());
        assert!(fires.load(Ordering::SeqCst));
        // Once only: a second check does nothing.
        assert!(!timer.check(before.adding(120.0)));
    }

    #[test]
    fn the_label_counts_up_in_whole_minutes() {
        let mut timer = SleepTimer::new();
        timer.arm(30);
        assert_eq!(timer.label().as_deref(), Some("30 min"));
        let remaining = timer.remaining().unwrap();
        assert!(remaining > 29.0 * 60.0 && remaining <= 30.0 * 60.0);
        timer.arm_end_of_track();
        assert_eq!(timer.label().as_deref(), Some("End of track"));
        timer.arm_end_of_album("x");
        assert_eq!(timer.label().as_deref(), Some("End of album"));
        timer.cancel();
        assert_eq!(timer.label(), None);
    }
}
