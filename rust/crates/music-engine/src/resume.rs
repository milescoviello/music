//! Where a long track was left, to start it there next time. (Swift: `ResumeStore`.)
//!
//! Only for tracks of ten minutes and more (audiobooks, DJ sets, long live recordings), and
//! not within a minute of either end. Kept on the server as Subsonic bookmarks so every
//! device resumes from the same place; the app context sends them (through the outbox when
//! the server is away).

use std::collections::HashMap;

use music_core::models::Song;

pub const MINIMUM_TRACK_SECONDS: f64 = 600.0;
const EDGE_SECONDS: f64 = 60.0;

/// What `note` or `clear` wants sent to the server.
#[derive(Debug, Clone, PartialEq)]
pub enum BookmarkWrite {
    Set { id: String, position_ms: i64 },
    Delete { id: String },
}

#[derive(Default)]
pub struct ResumeStore {
    pub positions: HashMap<String, f64>,
}

impl ResumeStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// The server's bookmarks, read at launch: first one per song wins.
    pub fn adopt(&mut self, bookmarks: impl IntoIterator<Item = (String, f64)>) {
        let mut positions = HashMap::new();
        for (id, seconds) in bookmarks {
            positions.entry(id).or_insert(seconds);
        }
        self.positions = positions;
    }

    pub fn resume_point(&self, song: &Song) -> Option<f64> {
        if (song.duration.unwrap_or(0) as f64) < MINIMUM_TRACK_SECONDS {
            return None;
        }
        self.positions.get(&song.id).copied().filter(|p| *p > EDGE_SECONDS)
    }

    pub fn note(&mut self, song: Option<&Song>, elapsed: f64) -> Option<BookmarkWrite> {
        let song = song?;
        let duration = song.duration.unwrap_or(0) as f64;
        if duration < MINIMUM_TRACK_SECONDS {
            return None;
        }
        if elapsed <= EDGE_SECONDS || elapsed >= duration - EDGE_SECONDS {
            return self.clear(&song.id);
        }
        self.positions.insert(song.id.clone(), elapsed);
        Some(BookmarkWrite::Set {
            id: song.id.clone(),
            position_ms: (elapsed * 1000.0) as i64,
        })
    }

    pub fn clear(&mut self, song_id: &str) -> Option<BookmarkWrite> {
        self.positions.remove(song_id).map(|_| BookmarkWrite::Delete {
            id: song_id.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(id: &str) -> Song {
        Song {
            id: id.into(),
            title: "Set".into(),
            duration: Some(3600),
            ..Default::default()
        }
    }

    #[test]
    fn long_tracks_resume_short_ones_do_not() {
        let mut r = ResumeStore::new();
        assert_eq!(
            r.note(Some(&long("a")), 1200.0),
            Some(BookmarkWrite::Set {
                id: "a".into(),
                position_ms: 1_200_000
            })
        );
        assert_eq!(r.resume_point(&long("a")), Some(1200.0));
        let short = Song {
            id: "s".into(),
            title: "S".into(),
            duration: Some(200),
            ..Default::default()
        };
        assert_eq!(r.note(Some(&short), 100.0), None);
        assert_eq!(r.resume_point(&short), None);
    }

    #[test]
    fn near_either_end_clears() {
        let mut r = ResumeStore::new();
        r.note(Some(&long("a")), 1200.0);
        assert_eq!(
            r.note(Some(&long("a")), 3590.0),
            Some(BookmarkWrite::Delete { id: "a".into() })
        );
        assert_eq!(r.resume_point(&long("a")), None);
    }
}
