use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::backend::Backend;
use crate::log;

const FIRST_WAIT: Duration = Duration::from_secs(10);
const LONGEST_WAIT: Duration = Duration::from_secs(160);

/// The mixer renders silence while a track waits for its data, so frames that stop coming
/// mean the sound system stopped asking, never a slow connection.
pub(super) struct RenderWatch {
    written: i64,
    since: Instant,
    wait: Duration,
}

impl RenderWatch {
    pub fn new(now: Instant) -> Self {
        RenderWatch {
            written: 0,
            since: now,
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
        let stopped = now.saturating_duration_since(self.since);
        if stopped < self.wait {
            return None;
        }
        self.since = now;
        self.wait = (self.wait * 2).min(LONGEST_WAIT);
        Some(stopped)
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

    fn at(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn output_that_stops_asking_is_noticed_and_retried_less_and_less_often() {
        let start = Instant::now();
        let mut watch = RenderWatch::new(start);
        assert_eq!(watch.stopped_for(start, 480, true), None);
        assert_eq!(watch.stopped_for(at(start, 9), 480, true), None);
        assert_eq!(watch.stopped_for(at(start, 10), 480, true), Some(FIRST_WAIT));
        assert_eq!(watch.stopped_for(at(start, 20), 480, true), None);
        assert_eq!(watch.stopped_for(at(start, 30), 480, true), Some(FIRST_WAIT * 2));
    }

    #[test]
    fn rendering_or_a_pause_starts_the_wait_again() {
        let start = Instant::now();
        let mut watch = RenderWatch::new(start);
        assert_eq!(watch.stopped_for(at(start, 9), 480, true), None);
        assert_eq!(watch.stopped_for(at(start, 18), 960, true), None);
        assert_eq!(watch.stopped_for(at(start, 27), 960, false), None);
        assert_eq!(watch.stopped_for(at(start, 36), 960, true), None);
        assert_eq!(watch.stopped_for(at(start, 37), 960, true), Some(FIRST_WAIT));
    }
}
