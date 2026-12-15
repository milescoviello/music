//! Telling two files of the same recording apart from two different songs: the share of
//! bits two fingerprints agree on, at the best alignment within a second either way.
//! Copies of one recording in different formats agree on about nine bits in ten or more;
//! different songs on about half.

pub use crate::document::Fingerprint;
use crate::document::decode_u32;

/// Frames either way the two are slid against each other.
const SLIDE: usize = 43;
/// The least overlap, in frames, a comparison is made over: six seconds.
const MIN_OVERLAP: usize = 256;
/// Agreement at or above this: the same recording.
pub const SAME_RECORDING: f32 = 0.85;

/// The agreement, 0 to 1, of two fingerprints at their best alignment; `None` when they
/// overlap too little to say.
pub fn likeness(a: &Fingerprint, b: &Fingerprint) -> Option<f32> {
    likeness_of_words(&decode_u32(&a.data), &decode_u32(&b.data))
}

/// `likeness` of the fingerprints' words.
pub fn likeness_of_words(a: &[u32], b: &[u32]) -> Option<f32> {
    let mut best: Option<f32> = None;
    for shift in -(SLIDE as isize)..=SLIDE as isize {
        let (sa, sb) = if shift >= 0 {
            (shift as usize, 0)
        } else {
            (0, (-shift) as usize)
        };
        if sa >= a.len() || sb >= b.len() {
            continue;
        }
        let overlap = (a.len() - sa).min(b.len() - sb);
        if overlap < MIN_OVERLAP {
            continue;
        }
        let differing: u32 = (0..overlap).map(|i| (a[sa + i] ^ b[sb + i]).count_ones()).sum();
        let agreement = 1.0 - differing as f32 / (overlap as f32 * 32.0);
        best = Some(best.map_or(agreement, |x: f32| x.max(agreement)));
    }
    best
}

pub fn same_recording(a: &Fingerprint, b: &Fingerprint) -> bool {
    likeness(a, b).is_some_and(|l| l >= SAME_RECORDING)
}
