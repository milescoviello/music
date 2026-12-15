//! Copies of one recording across a library: tracks of about the same length whose
//! fingerprints agree (`SAME_RECORDING`), gathered into groups. Only tracks within a few
//! seconds of each other are compared, and a pair is first screened on its first words
//! before the whole fingerprints are.

use crate::fingerprint::{SAME_RECORDING, likeness_of_words};

/// Seconds two copies of one recording may differ by: a different master or rip moves the
/// end a little.
const LENGTH_SLACK: f64 = 3.0;
/// The words a pair is screened on before it is compared in full: twelve seconds.
const SCREEN_WORDS: usize = 512;
/// Agreement over the screen below which a pair is not compared further.
const SCREEN_AGREEMENT: f32 = 0.75;

pub struct Track {
    pub id: String,
    pub seconds: f64,
    pub words: Vec<u32>,
}

fn alike(a: &[u32], b: &[u32]) -> bool {
    let screened = likeness_of_words(&a[..a.len().min(SCREEN_WORDS)], &b[..b.len().min(SCREEN_WORDS)]);
    screened.is_some_and(|l| l >= SCREEN_AGREEMENT) && likeness_of_words(a, b).is_some_and(|l| l >= SAME_RECORDING)
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// The groups of two or more tracks that are one recording, as indices into `tracks`, each
/// group and the list in order. `threads` share the comparisons.
pub fn groups(tracks: &[Track], threads: usize) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    order.sort_by(|a, b| tracks[*a].seconds.total_cmp(&tracks[*b].seconds));
    let threads = threads.max(1);
    let matches: Vec<(usize, usize)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                let order = &order;
                scope.spawn(move || {
                    let mut found = Vec::new();
                    for (position, &i) in order.iter().enumerate().skip(worker).step_by(threads) {
                        for &j in &order[position + 1..] {
                            if tracks[j].seconds - tracks[i].seconds > LENGTH_SLACK {
                                break;
                            }
                            if alike(&tracks[i].words, &tracks[j].words) {
                                found.push((i, j));
                            }
                        }
                    }
                    found
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("a comparison thread"))
            .collect()
    });
    let mut parent: Vec<usize> = (0..tracks.len()).collect();
    for (a, b) in matches {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    let mut by_root: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for i in 0..tracks.len() {
        let r = root(&mut parent, i);
        by_root.entry(r).or_default().push(i);
    }
    by_root.into_values().filter(|g| g.len() > 1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: u64, count: usize) -> Vec<u32> {
        let mut state = seed;
        (0..count)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (state >> 32) as u32
            })
            .collect()
    }

    /// The words a little shifted and with about one bit in twenty flipped: another copy.
    fn copy_of(words: &[u32], shift: usize, seed: u64) -> Vec<u32> {
        let flips = noise(seed, words.len());
        words[shift..]
            .iter()
            .zip(flips)
            .map(|(w, f)| {
                let mask = (f & 0x0101_0001) | ((f >> 7) & 0x0000_0100);
                w ^ mask
            })
            .collect()
    }

    fn track(id: &str, seconds: f64, words: Vec<u32>) -> Track {
        Track {
            id: id.into(),
            seconds,
            words,
        }
    }

    #[test]
    fn copies_of_one_recording_are_one_group_and_other_songs_are_not() {
        let song = noise(1, 2000);
        let tracks = vec![
            track("a", 200.0, song.clone()),
            track("b", 201.5, copy_of(&song, 3, 7)),
            track("c", 200.5, noise(2, 2000)),
            track("d", 260.0, song.clone()),
            track("e", 199.0, copy_of(&song, 0, 9)),
        ];
        assert_eq!(groups(&tracks, 3), vec![vec![0, 1, 4]]);
    }

    #[test]
    fn a_library_without_copies_has_no_groups() {
        let tracks: Vec<Track> = (0..20)
            .map(|i| track("x", 180.0 + i as f64 * 0.1, noise(100 + i, 600)))
            .collect();
        assert!(groups(&tracks, 4).is_empty());
    }
}
