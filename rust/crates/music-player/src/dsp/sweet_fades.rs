//! Plexamp's Sweet Fades: crossfade every transition, except within an album played in
//! order, and make each overlap as long as the two tracks' own shapes allow.
//! (Swift: `SweetFades`.)
//!
//! For each pair it finds how long the outgoing track spends winding down (its *end
//! ramp*) and how long the incoming one takes to get going (its *start ramp*), and starts
//! the next track that much early: the outro's quiet tail then lies under the intro's
//! build, and the loud parts meet end to end. A song that stops dead into one that starts
//! dead overlaps by almost nothing; a long fade-out into an ambient intro overlaps by up
//! to fifteen seconds.

use music_core::models::Song;

use super::meter::{self, LoudnessRamp};

/// Plexamp's cap, per ramp and on the total.
pub const MAXIMUM_OVERLAP: f64 = 15.0;
/// Below this an overlap is indistinguishable from gapless, and gapless is what the
/// player does better.
pub const MINIMUM_OVERLAP: f64 = 0.5;

/// Only analysed seconds can be searched; past these the music is assumed going.
pub const ANALYSED_SECONDS: f64 = 15.0;
/// For a transition with nothing measured — the first track, or a stream that could not
/// be cached in time. Short enough to be safe on anything, long enough to read as a fade
/// rather than a glitch.
pub const FALLBACK_OVERLAP: f64 = 3.0;

/// "Winding down" has a precise meaning: below the track's own loudness plus 2 dB, which
/// is what Plexamp's `−16 − gain` works out to against a −18 LUFS reference.
pub fn threshold(loudness: f64) -> f64 {
    loudness + 2.0
}

/// Seconds the incoming track should start before the outgoing one ends, or `None` when
/// the transition should be gapless instead.
pub fn overlap(
    outgoing: Option<&LoudnessRamp>,
    outgoing_loudness: Option<f64>,
    incoming: Option<&LoudnessRamp>,
    incoming_loudness: Option<f64>,
) -> Option<f64> {
    let outgoing = outgoing?;
    let incoming = incoming?;

    let out_loudness = outgoing_loudness.or_else(|| meter::integrated(&outgoing.levels))?;
    let in_loudness = incoming_loudness.or_else(|| meter::integrated(&incoming.levels))?;

    let end = outgoing.time_to_reach(threshold(out_loudness)).min(MAXIMUM_OVERLAP);
    let start = incoming.time_to_reach(threshold(in_loudness)).min(MAXIMUM_OVERLAP);
    let total = (end + start).min(MAXIMUM_OVERLAP);
    if total >= MINIMUM_OVERLAP {
        Some(total)
    } else {
        None
    }
}

/// True when `next` is the track that follows `current` on its album — the case Plexamp
/// never fades, because the gap between two album tracks is the artist's.
///
/// The same rule as Plexamp's consecutive-album check, applied per transition rather
/// than to the whole queue, so a playlist that happens to contain a run of one album
/// keeps that run gapless and still fades into whatever comes after it.
pub fn is_album_continuation(current: &Song, next: &Song) -> bool {
    let Some(album) = current.album_id.as_ref() else { return false };
    if next.album_id.as_ref() != Some(album) {
        return false;
    }
    let (Some(track), Some(next_track)) = (current.track, next.track) else {
        // Same album with no numbering to go on: gapless is the safer mistake.
        return true;
    };
    let disc = current.disc_number.unwrap_or(1);
    let next_disc = next.disc_number.unwrap_or(1);
    if next_disc == disc {
        next_track == track + 1
    } else {
        next_disc == disc + 1 && next_track == 1
    }
}