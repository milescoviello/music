use music_core::models::Song;

use super::meter::{self, LoudnessRamp};

/// Plexamp's cap, per ramp and on the total.
pub const MAXIMUM_OVERLAP: f64 = 15.0;
/// Below this an overlap is indistinguishable from gapless, and gapless is what the
/// player does better.
pub const MINIMUM_OVERLAP: f64 = 0.5;

/// Only analysed seconds can be searched; past these the music is assumed going.
pub const ANALYSED_SECONDS: f64 = 15.0;
/// Short enough to be safe on anything, long enough to read as a fade rather than a glitch.
pub const FALLBACK_OVERLAP: f64 = 3.0;

/// Plexamp's `−16 − gain` against a −18 LUFS reference.
pub fn threshold(loudness: f64) -> f64 {
    loudness + 2.0
}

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
    if total >= MINIMUM_OVERLAP { Some(total) } else { None }
}

/// Later rather than next, so an album played in order never fades even with tracks missing
/// from the library or discs numbered straight through.
pub fn is_album_continuation(current: &Song, next: &Song) -> bool {
    let Some(album) = current.album_id.as_ref() else {
        return false;
    };
    if next.album_id.as_ref() != Some(album) {
        return false;
    }
    match (current.disc_number, next.disc_number) {
        (Some(disc), Some(next_disc)) if next_disc != disc => next_disc > disc,
        (Some(_), None) | (None, Some(_)) => true,
        _ => match (current.track, next.track) {
            (Some(track), Some(next_track)) => next_track >= track,
            _ => true,
        },
    }
}
