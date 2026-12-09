//! When a play counts and when to say "now playing". (Swift: `PlayTracker`.)
//!
//! Counted on listening time actually heard, not on position: seeking to the end of a song
//! is not a play. Half the track or four minutes, whichever comes first; very short tracks
//! (interludes) at half their length, so they scrobble too.

use crate::dates::Date;
use music_core::models::Song;

/// A play to report: which song, and when the listening started.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub song_id: String,
    pub listened_at: Date,
}

/// What `advanced` decided to tell the server, if anything.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    NowPlaying(Event),
    PlayCounted(Event),
}

pub struct PlayTracker {
    song_id: Option<String>,
    duration: f64,
    started_at: Date,
    accumulated: f64,
    last_elapsed: f64,
    has_counted: bool,
    has_announced: bool,
}

/// A step longer than this is a seek, not listening.
const MAX_PLAUSIBLE_STEP: f64 = 1.5;

impl Default for PlayTracker {
    fn default() -> Self {
        PlayTracker {
            song_id: None,
            duration: 0.0,
            started_at: Date::now(),
            accumulated: 0.0,
            last_elapsed: 0.0,
            has_counted: false,
            has_announced: false,
        }
    }
}

impl PlayTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn track_changed(&mut self, song: Option<&Song>, duration: f64, is_new_play: bool) {
        let id = song.map(|s| s.id.clone());
        if !is_new_play && id == self.song_id {
            // Same track, but its duration may only now be known.
            if self.duration == 0.0 {
                self.duration = duration;
            }
            return;
        }
        self.song_id = id;
        self.duration = duration;
        self.started_at = Date::now();
        self.accumulated = 0.0;
        self.last_elapsed = 0.0;
        self.has_counted = false;
        self.has_announced = false;
    }

    /// Listening moved on to `elapsed`. Returns what to tell the server, in order.
    pub fn advanced(&mut self, elapsed: f64) -> Vec<Report> {
        let step = elapsed - self.last_elapsed;
        self.last_elapsed = elapsed;
        let mut reports = Vec::new();
        if step <= 0.0 || step > MAX_PLAUSIBLE_STEP {
            return reports;
        }
        let Some(song_id) = self.song_id.clone() else {
            return reports;
        };
        // Announced on real movement rather than on selection, so restoring a saved queue
        // paused at launch does not tell the server you are listening -- and stamped here,
        // so a queue resumed two hours later is recorded at the hour play was pressed.
        if !self.has_announced {
            self.has_announced = true;
            self.started_at = Date::now();
            reports.push(Report::NowPlaying(Event {
                song_id: song_id.clone(),
                listened_at: self.started_at,
            }));
        }
        self.accumulated += step;
        if !self.has_counted && self.accumulated >= self.threshold() {
            self.has_counted = true;
            reports.push(Report::PlayCounted(Event {
                song_id,
                listened_at: self.started_at,
            }));
        }
        reports
    }

    pub fn interrupted(&mut self, elapsed: f64) {
        self.last_elapsed = elapsed;
    }

    fn threshold(&self) -> f64 {
        if self.duration <= 0.0 {
            return 30.0;
        }
        (self.duration / 2.0).min(240.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Song {
        Song {
            id: id.into(),
            title: "T".into(),
            ..Default::default()
        }
    }

    #[test]
    fn counts_at_half_or_four_minutes_of_listening() {
        let mut t = PlayTracker::new();
        t.track_changed(Some(&song("a")), 100.0, true);
        let mut reports = Vec::new();
        let mut e = 0.0;
        while e < 60.0 {
            e += 0.25;
            reports.extend(t.advanced(e));
        }
        assert!(matches!(reports[0], Report::NowPlaying(_)));
        assert_eq!(
            reports.iter().filter(|r| matches!(r, Report::PlayCounted(_))).count(),
            1
        );

        let mut long = PlayTracker::new();
        long.track_changed(Some(&song("b")), 3600.0, true);
        let mut counted_at = None;
        let mut e = 0.0;
        while e < 600.0 && counted_at.is_none() {
            e += 0.25;
            if long.advanced(e).iter().any(|r| matches!(r, Report::PlayCounted(_))) {
                counted_at = Some(e);
            }
        }
        assert_eq!(counted_at, Some(240.0));
    }

    #[test]
    fn a_seek_is_not_listening() {
        let mut t = PlayTracker::new();
        t.track_changed(Some(&song("a")), 100.0, true);
        t.advanced(0.25);
        t.interrupted(0.25);
        assert!(t.advanced(90.0).is_empty(), "a jump forward counts nothing");
    }

    #[test]
    fn paused_at_launch_announces_nothing() {
        let mut t = PlayTracker::new();
        t.track_changed(Some(&song("a")), 100.0, true);
        t.interrupted(42.0);
        assert!(t.advanced(42.0).is_empty());
    }
}
