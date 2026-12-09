//! Shuffle, the smart way, offered beside the plain one, which stays as random as ever.
//! (Swift: `SmartShuffle`.)
//!
//! Still random, only weighted: a song not heard for a while is likelier to come early, one
//! skipped early lately likelier to come late, and the same artist is not played twice
//! running when anything else is near. A weighted random order (each song's key is a uniform
//! draw to the power of one over its weight, highest first), then a pass that pulls the next
//! different artist forward from a few places ahead. Smooth Shuffle starts from this order
//! too, until the sonic service's arrives.

use std::collections::HashMap;

use music_core::models::Song;

/// How often to weigh a song not played in the log at all, as if this many days ago.
pub const UNPLAYED_DAYS: f64 = 60.0;
/// How far ahead the next different artist is looked for.
const LOOKAHEAD: usize = 8;

pub fn weight(days_since_played: Option<f64>, skip_penalty: f64) -> f64 {
    let freshness = (1.0 + days_since_played.unwrap_or(UNPLAYED_DAYS) / 14.0).min(5.0);
    freshness * (1.0 - 0.4 * skip_penalty).max(0.25)
}

/// The order to play `indices` of `tracks` in. `last_played` is each recording's last play
/// (unix seconds), `skipped` its skip penalty, both keyed by `mix::identity`; `random` draws
/// uniformly from [0, 1).
pub fn order(
    indices: &[usize],
    tracks: &[Song],
    last_played: &HashMap<String, f64>,
    skipped: &HashMap<String, f64>,
    now_unix: f64,
    random: &mut impl FnMut() -> f64,
) -> Vec<usize> {
    let mut keyed: Vec<(usize, f64)> = indices
        .iter()
        .filter(|&&i| i < tracks.len())
        .map(|&i| {
            let identity = crate::mix::song_identity(&tracks[i]);
            let days = last_played
                .get(&identity)
                .map(|at| ((now_unix - at) / 86_400.0).max(0.0));
            let weight = weight(days, skipped.get(&identity).copied().unwrap_or(0.0));
            let draw = random().max(f64::EPSILON);
            (i, draw.powf(1.0 / weight))
        })
        .collect();
    keyed.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut pending: Vec<usize> = keyed.into_iter().map(|(i, _)| i).collect();
    // The same artist twice running only when nothing else is within reach.
    let mut result = Vec::with_capacity(pending.len());
    while !pending.is_empty() {
        let last = result
            .last()
            .map(|&i: &usize| crate::mix::artist_key(tracks[i].artist.as_deref()));
        let pick = pending
            .iter()
            .take(LOOKAHEAD)
            .position(|&i| Some(crate::mix::artist_key(tracks[i].artist.as_deref())) != last)
            .unwrap_or(0);
        result.push(pending.remove(pick));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str) -> Song {
        Song {
            id: id.into(),
            title: format!("Song {id}"),
            artist: Some(artist.into()),
            ..Default::default()
        }
    }

    #[test]
    fn heard_lately_weighs_less_and_skips_weigh_less() {
        assert!(weight(Some(0.0), 0.0) < weight(None, 0.0));
        assert_eq!(weight(None, 0.0), 5.0);
        assert!(weight(Some(30.0), 1.0) < weight(Some(30.0), 0.0));
        assert_eq!(weight(Some(1000.0), 5.0), 5.0 * 0.25);
    }

    #[test]
    fn every_song_once_and_no_artist_twice_running_when_avoidable() {
        let tracks: Vec<Song> = (0..12)
            .map(|i| {
                song(
                    &i.to_string(),
                    if i % 3 == 0 {
                        "Band A"
                    } else if i % 3 == 1 {
                        "Band B"
                    } else {
                        "Band C"
                    },
                )
            })
            .collect();
        let indices: Vec<usize> = (0..tracks.len()).collect();
        let mut seed = 7u64;
        let mut random = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let ordered = order(&indices, &tracks, &HashMap::new(), &HashMap::new(), 1.0e9, &mut random);
        let mut sorted = ordered.clone();
        sorted.sort();
        assert_eq!(sorted, indices);
        // Four songs an artist: while more than three are left to pick from, another
        // artist is always within reach.
        for pair in ordered[..8].windows(2) {
            assert_ne!(tracks[pair[0]].artist, tracks[pair[1]].artist);
        }
    }
}
