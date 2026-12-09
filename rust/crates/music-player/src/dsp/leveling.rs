//! Plexamp's volume normalisation: the album's ReplayGain plus a preamp. (Swift:
//! `LoudnessLeveling`.)
//!
//! Read from Plexamp's own player: it takes the stream's **album** gain whenever leveling
//! is on, and nothing at all — not even the preamp — when the track has no gain data or
//! leveling is off. Album rather than track gain is the right call for albums and the
//! less wrong one for everything else: a quiet interlude stays quiet relative to the
//! songs around it, instead of being pulled up to their level.
//!
//! The one addition here: Navidrome reports track gain alone for a file whose album was
//! never analysed as a whole, so that is the fallback rather than nothing.

use music_core::models::ReplayGain;

use super::decibels;

/// ReplayGain 2.0's reference. Gains are decibels *to* this level.
pub const REFERENCE_LUFS: f64 = -18.0;
/// Plexamp's default: "+4 dB from the reference", i.e. aim for −14 LUFS, which is where
/// most streaming services normalise and where most people expect volume to be.
pub const DEFAULT_PREAMP: f64 = 4.0;
/// The preamp the UI offers, in order.
pub const PREAMP_OPTIONS: [f64; 7] = [6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.0];

/// Decibels to apply to one track, or `None` for "leave it alone".
///
/// Without the limiter, the gain is also capped so the track's own peak cannot clip: the
/// limiter is what makes a +4 dB preamp safe on a quiet master with sharp transients,
/// and turning it off has to fall back to something that cannot distort.
pub fn gain(replay_gain: Option<&ReplayGain>, is_enabled: bool, preamp: f64, limiter: bool) -> Option<f64> {
    let replay_gain = replay_gain?;
    let base = replay_gain.album_gain.or(replay_gain.track_gain)?;
    if !is_enabled {
        return None;
    }

    let mut gain = base + replay_gain.base_gain.unwrap_or(0.0) + preamp;

    if !limiter {
        if let Some(peak) = replay_gain.album_peak.or(replay_gain.track_peak) {
            if peak > 0.0 {
                gain = gain.min(-decibels::from_linear(peak));
            }
        }
    }
    Some(gain)
}

/// A track's integrated loudness, recovered from its gain. The inverse of how the gain
/// was computed: −18 LUFS minus the decibels it takes to get there.
pub fn loudness(replay_gain: Option<&ReplayGain>) -> Option<f64> {
    let gain = replay_gain.and_then(|g| g.track_gain.or(g.album_gain))?;
    Some(REFERENCE_LUFS - gain)
}
