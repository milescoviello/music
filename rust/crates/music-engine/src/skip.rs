//! Skips by hand early in a song (App/Core/SkipMemory.swift, SkipLog.swift,
//! SkipStats.swift).
//!
//! They are always counted, for the stats. Whether they also change what plays -- songs
//! skipped play less in the mixes, radio, Autoplay and shuffle, and two recent skips
//! leave one out for a while -- is a setting, off unless it is turned on.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dates::{Date, SwiftUuid};
use crate::mix;
use crate::models::Song;

/// A skip kept on disk. Its own id, so the same skip arriving from another device is
/// recognised; one kept before skips had ids gets one now.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skip {
    #[serde(default = "SwiftUuid::new_v4")]
    pub id: SwiftUuid,
    #[serde(rename = "songID")]
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub at: Date,
    /// Seconds into the song.
    pub position: f64,
}

impl Skip {
    pub fn new(song_id: &str, title: &str, artist: &str, at: Date, position: f64) -> Self {
        Self {
            id: SwiftUuid::new_v4(),
            song_id: song_id.into(),
            title: title.into(),
            artist: artist.into(),
            at,
            position,
        }
    }
}

/// Two recent skips with no full play since: out of the mixes and radio.
pub const AVOID_AT: f64 = 1.5;

/// Seconds after a move by hand within which a skip is only passing the song.
pub const PASSING_THROUGH: f64 = 3.0;

pub fn is_early(position: f64, duration: f64) -> bool {
    if position >= 30.0 {
        return false;
    }
    duration <= 0.0 || duration >= 60.0 || position < duration / 2.0
}

/// Whether a skip is on the way past a song rather than a verdict on it: it comes moments
/// after the last move by hand -- a skip, a step back, a jump, a list started -- before
/// the song has played more than those moments. The first skip of a run is about the song
/// that was playing and counts; the ones that follow it do not.
pub fn is_passing_through(since_last_move: Option<f64>, position: f64) -> bool {
    match since_last_move {
        Some(since) if since >= 0.0 => since < PASSING_THROUGH && position < PASSING_THROUGH,
        _ => false,
    }
}

/// Per recording (`mix::identity`), the faded skips since its last full play.
pub fn penalties(skips: &[Skip], plays: &[(String, Date)], now: Date) -> HashMap<String, f64> {
    let mut last_play: HashMap<&str, Date> = HashMap::new();
    for (identity, at) in plays {
        match last_play.get(identity.as_str()) {
            Some(kept) if *kept >= *at => {}
            _ => {
                last_play.insert(identity.as_str(), *at);
            }
        }
    }
    let mut totals: HashMap<String, f64> = HashMap::new();
    for skip in skips {
        let key = mix::identity(&skip.title, Some(&skip.artist));
        if let Some(played) = last_play.get(key.as_str())
            && played > &skip.at
        {
            continue;
        }
        let days = (now.time_interval_since(skip.at) / 86_400.0).max(0.0);
        *totals.entry(key).or_default() += 0.5f64.powf(days / mix::HALF_LIFE_DAYS);
    }
    totals
}

/// The recordings to leave out.
pub fn avoided(penalties: &HashMap<String, f64>) -> HashSet<String> {
    penalties
        .iter()
        .filter(|(_, value)| **value >= AVOID_AT)
        .map(|(key, _)| key.clone())
        .collect()
}

/// The skip log on this device (`SkipLog`): every skip, kept whole, a few seconds after
/// the last one. Small, so read at launch.
pub struct SkipLog {
    skips: Vec<Skip>,
    url: PathBuf,
    /// Years of skipping: they fade out of any score long before, but Stats counts them
    /// all time beside the plays.
    limit: usize,
    /// Whether skips change what plays. Off by default: a skip is a mood more often than
    /// a verdict, and they would rather the mixes did not hold one against a song.
    shapes_what_plays: bool,
}

impl SkipLog {
    pub fn new(url: impl AsRef<Path>) -> Self {
        Self {
            skips: Vec::new(),
            url: url.as_ref().into(),
            limit: 20_000,
            shapes_what_plays: false,
        }
    }

    pub fn shapes_what_plays(&self) -> bool {
        self.shapes_what_plays
    }

    pub fn set_shapes_what_plays(&mut self, on: bool) {
        self.shapes_what_plays = on;
    }

    /// Reads `skips.json`, repairing any date a bad write pushed into the future.
    pub fn load(&mut self) {
        let Ok(data) = std::fs::read(&self.url) else {
            return;
        };
        let Ok(stored) = serde_json::from_slice::<Vec<Skip>>(&data) else {
            return;
        };
        let now = Date::now();
        self.skips = stored
            .into_iter()
            .map(|mut skip| {
                skip.at = mix::repaired_date(skip.at, now);
                skip
            })
            .collect();
    }

    pub fn skips(&self) -> &[Skip] {
        &self.skips
    }

    /// Songs skipped in `window`, beside the plays in Stats. A skip is kept apart from
    /// the plays on purpose -- a play is a song let run, the way the server counts one --
    /// but it is still listening, and without a count it showed up nowhere.
    pub fn count_since(&self, start: Option<Date>) -> usize {
        match start {
            None => self.skips.len(),
            Some(start) => self.skips.iter().filter(|skip| skip.at >= start).count(),
        }
    }

    pub fn record(&mut self, song: &Song, position: f64) {
        self.skips.push(Skip::new(
            &song.id,
            &song.title,
            song.artist.as_deref().unwrap_or(""),
            Date::now(),
            position,
        ));
        if self.skips.len() > self.limit {
            self.skips.drain(0..self.skips.len() - self.limit);
        }
    }

    /// Skips another device recorded, each once. Returns how many were new.
    pub fn merge(&mut self, incoming: Vec<Skip>) -> usize {
        let known: HashSet<SwiftUuid> = self.skips.iter().map(|skip| skip.id).collect();
        let fresh: Vec<Skip> = incoming.into_iter().filter(|skip| !known.contains(&skip.id)).collect();
        if fresh.is_empty() {
            return 0;
        }
        let fresh_count = fresh.len();
        self.skips.extend(fresh);
        self.skips
            .sort_by(|a, b| a.at.0.partial_cmp(&b.at.0).unwrap_or(std::cmp::Ordering::Equal));
        if self.skips.len() > self.limit {
            self.skips.drain(0..self.skips.len() - self.limit);
        }
        fresh_count
    }

    /// The faded skips per recording, a full play since forgiving them. None while skips
    /// do not shape what plays, so nothing that reads them holds a skip against a song.
    /// `plays` is the play log reduced to (identity, at) pairs.
    pub fn penalties(&self, plays: &[(String, Date)], now: Date) -> HashMap<String, f64> {
        if !self.shapes_what_plays {
            return HashMap::new();
        }
        penalties(&self.skips, plays, now)
    }

    /// The recordings the mixes and radio leave out.
    pub fn avoided(&self, plays: &[(String, Date)], now: Date) -> HashSet<String> {
        avoided(&self.penalties(plays, now))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let data = serde_json::to_vec(&self.skips).unwrap_or_default();
        let tmp = self.url.with_extension("json.tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, &self.url)
    }
}

/// The songs skipped most, all time: the skip log counted against the play log
/// (App/Core/SkipStats.swift).
pub mod stats {
    use super::*;

    pub struct Song {
        pub title: String,
        pub artist: String,
        pub skips: usize,
        /// The plays of the same title and artist, from every library copy of it.
        pub plays: usize,
        pub key: String,
    }

    /// Charts key a song by its title and artist, so a copy in each library is one song.
    fn key(title: &str, artist: &str) -> String {
        format!("{}\u{1f}{}", normalised(title), normalised(artist))
    }

    /// Case- and diacritic-folded, trimmed, without a leading "the" (Swift
    /// `SearchRanking.normalised`; rs-core owns the real one once it lands).
    fn normalised(text: &str) -> String {
        let mut folded = deunicode::deunicode(text).to_lowercase();
        folded = folded.trim().to_string();
        if let Some(rest) = folded.strip_prefix("the ") {
            folded = rest.to_string();
        }
        folded
    }

    /// Songs skipped at least once, most skipped first, ties by title and then artist.
    /// `plays` is the play log: (title, artist) per play.
    pub fn most_skipped(skips: &[Skip], plays: &[(String, String)], limit: usize) -> Vec<Song> {
        let mut skipped: HashMap<String, (String, String, usize)> = HashMap::new();
        for skip in skips {
            let name = key(&skip.title, &skip.artist);
            skipped.entry(name).and_modify(|entry| entry.2 += 1).or_insert((
                skip.title.clone(),
                skip.artist.clone(),
                1,
            ));
        }
        if skipped.is_empty() {
            return Vec::new();
        }

        let mut played: HashMap<String, usize> = HashMap::new();
        for (title, artist) in plays {
            let name = key(title, artist);
            if skipped.contains_key(&name) {
                *played.entry(name).or_default() += 1;
            }
        }

        let mut rows: Vec<(String, Song)> = skipped
            .into_iter()
            .map(|(name, (title, artist, skips))| {
                (
                    name.clone(),
                    Song {
                        title,
                        artist,
                        skips,
                        plays: played.get(&name).copied().unwrap_or(0),
                        key: name,
                    },
                )
            })
            .collect();
        rows.sort_by(|a, b| {
            let ordering = b.1.skips.cmp(&a.1.skips);
            if ordering != std::cmp::Ordering::Equal {
                ordering
            } else {
                (&a.1.title, &a.1.artist).cmp(&(&b.1.title, &b.1.artist))
            }
        });
        rows.into_iter().take(limit).map(|(_, song)| song).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Date {
        Date::from_unix(1_793_700_000.0)
    }

    fn skip(title: &str, days_ago: f64, artist: &str) -> Skip {
        Skip::new(title, title, artist, now().adding(-(days_ago * 86_400.0)), 4.0)
    }

    /// A song skipped early, by hand, and not played through since, stops being served;
    /// one skip is a mood, two is a pattern, and a full play forgives them.
    #[test]
    fn only_the_start_of_a_song_counts() {
        assert!(is_early(3.0, 240.0));
        assert!(!is_early(45.0, 240.0));
        // A 40-second interlude: only its first half.
        assert!(is_early(10.0, 40.0));
        assert!(!is_early(25.0, 40.0));
    }

    /// Skipping to the end of a queue went through a dozen songs in a few seconds, and
    /// each one counted. The first skip of a run is a verdict; the ones that follow are
    /// not.
    #[test]
    fn skips_moments_after_a_move_are_passing_through() {
        // The song that was playing, skipped a minute into the queue: counts.
        assert!(!is_passing_through(None, 0.0));
        assert!(!is_passing_through(Some(60.0), 12.0));
        // The songs after it, each skipped moments after arriving: passing through.
        assert!(is_passing_through(Some(0.2), 0.0));
        assert!(is_passing_through(Some(2.5), 2.0));
        // Given a few seconds to be heard, it is a verdict again.
        assert!(!is_passing_through(Some(4.0), 3.5));
        // A song reached by a move and then played on, then skipped: counts.
        assert!(!is_passing_through(Some(2.0), 5.0));
    }

    #[test]
    fn two_recent_skips_leave_a_song_out_and_one_does_not() {
        let once = penalties(&[skip("A", 1.0, "Band")], &[], now());
        assert!(avoided(&once).is_empty());
        let twice = penalties(&[skip("A", 1.0, "Band"), skip("A", 2.0, "Band")], &[], now());
        assert!(avoided(&twice).contains(&mix::identity("A", Some("Band"))));
    }

    #[test]
    fn a_full_play_since_forgives_the_skips() {
        let key = mix::identity("A", Some("Band"));
        let penalties = penalties(
            &[skip("A", 5.0, "Band"), skip("A", 4.0, "Band")],
            &[(key.clone(), now().adding(-86_400.0))],
            now(),
        );
        assert!(!penalties.contains_key(&key));
    }

    #[test]
    fn old_skips_fade() {
        let old = penalties(&[skip("A", 90.0, "Band"), skip("A", 91.0, "Band")], &[], now());
        assert!(avoided(&old).is_empty());
    }

    #[test]
    fn the_log_keeps_and_merges() {
        let dir = std::env::temp_dir().join(format!("skip-log-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = dir.join("skips.json");
        let mut log = SkipLog::new(&url);
        log.record(&crate::models::song("s1", "Song"), 5.0);
        log.record(&crate::models::song("s2", "Song"), 7.0);
        log.save().unwrap();

        let mut again = SkipLog::new(&url);
        again.load();
        assert_eq!(again.skips().len(), 2);
        // A skip from another device, once.
        let incoming = vec![Skip::new("s1", "Song", "Band", Date::now(), 3.0)];
        let fresh = again.merge(incoming.clone());
        assert_eq!(fresh, 1);
        assert_eq!(again.merge(incoming), 0);
        assert_eq!(again.skips().len(), 3);
    }
}
