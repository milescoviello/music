//! Playlist Radio: what comes after a playlist, from the whole of it rather than its last
//! song. Each time a few of its songs are drawn -- the later in the play order the likelier
//! -- and a radio around each is taken in turn. Around each separately: the sonic service
//! blends several seeds into their average, and the average of a playlist that is half one
//! thing and half another sounds like neither half.

use super::*;

pub const MINIMUM_SONGS: usize = 4;
pub const SEED_COUNT: usize = 5;
/// How much likelier the last song in the play order is to be drawn than the first.
pub const RECENT_WEIGHT: f64 = 3.0;
/// Songs asked for around each seed.
pub const PER_SEED: usize = 8;

/// The queue as it was started, in play order, one copy of each recording. None with
/// too few songs, or when they are one album, which has the album cards.
pub fn pool(queue: &PlaybackQueue) -> Option<Vec<Song>> {
    let base = queue.base_count.unwrap_or(queue.tracks.len());
    let mut seen = HashSet::new();
    let mut songs = Vec::new();
    for &index in &queue.order {
        if index >= base {
            continue;
        }
        let Some(song) = queue.tracks.get(index) else {
            continue;
        };
        if seen.insert(song_identity(song)) {
            songs.push(song.clone());
        }
    }
    let albums: HashSet<&str> = songs.iter().map(|s| s.album_id.as_deref().unwrap_or(&s.id)).collect();
    (songs.len() >= MINIMUM_SONGS && albums.len() > 1).then_some(songs)
}

/// `count` of the pool, none twice, the later ones likelier, the most recent first.
/// All of it, most recent first, when it has no more than `count`.
pub fn seeds(pool: &[Song], count: usize, rng: &mut impl Rng) -> Vec<Song> {
    if pool.len() <= count {
        return pool.iter().rev().cloned().collect();
    }
    let last = (pool.len() - 1) as f64;
    // Weighted sampling without replacement (Efraimidis and Spirakis): each song gets
    // a key u^(1/weight), and the largest keys win.
    let mut keyed: Vec<(f64, usize)> = (0..pool.len())
        .map(|index| {
            let weight = 1.0 + (RECENT_WEIGHT - 1.0) * index as f64 / last;
            let u: f64 = rng.random_range(f64::MIN_POSITIVE..1.0);
            (u.powf(1.0 / weight), index)
        })
        .collect();
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut chosen: Vec<usize> = keyed.into_iter().take(count).map(|k| k.1).collect();
    chosen.sort_by(|a, b| b.cmp(a));
    chosen.into_iter().map(|i| pool[i].clone()).collect()
}

/// One from each seed's radio in turn, the first seed's first. Nothing twice, by id or
/// by recording.
pub fn interleave(radios: &[Vec<Song>], limit: usize) -> Vec<Song> {
    let mut ids = HashSet::new();
    let mut recordings = HashSet::new();
    let mut result = Vec::new();
    let longest = radios.iter().map(Vec::len).max().unwrap_or(0);
    for row in 0..longest {
        for radio in radios {
            let Some(song) = radio.get(row) else { continue };
            if result.len() >= limit {
                return result;
            }
            if ids.contains(&song.id) || !recordings.insert(song_identity(song)) {
                continue;
            }
            ids.insert(song.id.clone());
            result.push(song.clone());
        }
    }
    result
}
