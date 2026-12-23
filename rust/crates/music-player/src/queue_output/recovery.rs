use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::backend::Backend;
use crate::log;

const FIRST_WAIT: Duration = Duration::from_secs(10);
const LONGEST_WAIT: Duration = Duration::from_secs(160);

/// Nothing ticks through a pause, or while the system suspends the app: a gap between two
/// looks counts as this much at most, not as time the output was seen to ask for nothing.
const LONGEST_LOOK: Duration = Duration::from_secs(1);

/// The mixer renders silence while a track waits for its data, so frames that stop coming
/// mean the sound system stopped asking, never a slow connection.
pub(super) struct RenderWatch {
    written: i64,
    looked: Instant,
    stopped: Duration,
    wait: Duration,
}

impl RenderWatch {
    pub fn new(now: Instant) -> Self {
        RenderWatch {
            written: 0,
            looked: now,
            stopped: Duration::ZERO,
            wait: FIRST_WAIT,
        }
    }

    pub fn stopped_for(&mut self, now: Instant, written: i64, should_render: bool) -> Option<Duration> {
        if !should_render || written != self.written {
            *self = RenderWatch {
                written,
                ..RenderWatch::new(now)
            };
            return None;
        }
        self.stopped += now.saturating_duration_since(self.looked).min(LONGEST_LOOK);
        self.looked = now;
        if self.stopped < self.wait {
            return None;
        }
        self.wait = (self.wait * 2).min(LONGEST_WAIT);
        Some(std::mem::take(&mut self.stopped))
    }
}

/// On its own thread: a sound server that does not answer would hold the ticker for good.
pub(super) fn restart(backend: &Arc<dyn Backend>, restarting: &Arc<AtomicBool>, stopped: Duration) {
    if restarting.swap(true, Ordering::AcqRel) {
        return;
    }
    log::record(
        "audio",
        &format!(
            "the sound system asked for nothing in {:.0}s while playing: opening the output again",
            stopped.as_secs_f64()
        ),
    );
    let (backend, done) = (backend.clone(), restarting.clone());
    let spawned = std::thread::Builder::new()
        .name("Music output restart".into())
        .spawn(move || {
            backend.restart();
            done.store(false, Ordering::Release);
        });
    if spawned.is_err() {
        restarting.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looks(watch: &mut RenderWatch, from: Instant, seconds: u64, written: i64) -> Vec<Duration> {
        (1..=seconds * 4)
            .filter_map(|i| watch.stopped_for(from + Duration::from_millis(i * 250), written, true))
            .collect()
    }

    #[test]
    fn output_that_stops_asking_is_noticed_and_retried_less_and_less_often() {
        let start = Instant::now();
        let mut watch = RenderWatch::new(start);
        assert_eq!(watch.stopped_for(start, 480, true), None);
        assert!(looks(&mut watch, start, 9, 480).is_empty());
        let later = start + Duration::from_secs(9);
        assert_eq!(looks(&mut watch, later, 22, 480), [FIRST_WAIT, FIRST_WAIT * 2]);
    }

    #[test]
    fn rendering_starts_the_wait_again() {
        let start = Instant::now();
        let mut watch = RenderWatch::new(start);
        assert_eq!(watch.stopped_for(start, 480, true), None);
        assert!(looks(&mut watch, start, 9, 480).is_empty());
        assert!(looks(&mut watch, start + Duration::from_secs(9), 9, 960).is_empty());
    }

    #[test]
    fn a_long_pause_is_not_time_spent_stopped() {
        let start = Instant::now();
        let mut watch = RenderWatch::new(start);
        assert_eq!(watch.stopped_for(start, 480, true), None);
        assert_eq!(watch.stopped_for(start + Duration::from_secs(2), 480, false), None);
        let resumed = start + Duration::from_secs(80);
        assert_eq!(watch.stopped_for(resumed, 480, true), None);
        assert!(looks(&mut watch, resumed, 8, 480).is_empty());
        assert_eq!(watch.stopped_for(resumed + Duration::from_secs(9), 960, true), None);
    }
}
