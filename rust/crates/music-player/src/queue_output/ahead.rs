//! When a song waiting its turn is decoded.

use std::time::Duration;

/// How far ahead of needing it a stream's decoder is started.
const START_LEAD: f64 = 45.0;
/// Or once the playing track has been heard this long.
pub(super) const START_AFTER: f64 = 1.0;
/// A song made next by an edit of what is coming this recently waits for the queue to settle
/// before it is decoded, unless it is needed sooner (`NEEDED_SOON`): a run of edits, such as
/// inserts one after another, started a decoder for each next song in turn, and opening,
/// probing and setting up the resampler for each kept several cores busy. A load or a skip
/// does not wait.
const TAIL_SETTLE: Duration = Duration::from_millis(1500);
/// The playing track ends within this: what follows is decoded at once.
const NEEDED_SOON: f64 = 10.0;

/// Whether a source waiting its turn is to be decoded now. `due` is how long until it plays,
/// `heard_long_enough` that the playing track is ready or has played a while, `tail_age` how
/// long ago the tail it is in last changed.
pub(super) fn starts_now(is_local: bool, due: f64, heard_long_enough: bool, tail_age: Option<Duration>) -> bool {
    let soon = due < NEEDED_SOON;
    let settled_tail = tail_age.is_none_or(|age| age >= TAIL_SETTLE);
    (soon || settled_tail) && (is_local || due < START_LEAD || heard_long_enough)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_just_made_next_waits_for_the_queue_to_settle() {
        let just = Some(Duration::from_millis(200));
        // Inserts one after another: none of them is decoded while the track plays on.
        assert!(!starts_now(true, 120.0, true, just));
        assert!(!starts_now(false, 30.0, true, just));
        // Settled, it is decoded as before: a local file at once, a stream once due or heard.
        let settled = Some(TAIL_SETTLE);
        assert!(starts_now(true, 120.0, false, settled));
        assert!(starts_now(false, 120.0, true, settled));
        assert!(!starts_now(false, 120.0, false, settled));
        assert!(starts_now(true, 120.0, false, None));
    }

    #[test]
    fn a_song_needed_soon_is_decoded_however_new() {
        assert!(starts_now(true, 5.0, false, Some(Duration::ZERO)));
        assert!(starts_now(false, 5.0, false, Some(Duration::ZERO)));
    }
}
