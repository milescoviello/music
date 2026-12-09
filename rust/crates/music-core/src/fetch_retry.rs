//! When a song the cache could not fetch is tried again.
//!
//! A fetch that failed used to be given up on until the app restarted, which is right for
//! a song the server refuses and wrong for a connection that dropped: a quarter of an hour
//! of a flaky tunnel left ten songs in a row uncached for the rest of the day, and each
//! then streamed over that same connection when its turn came. Those failures are tried
//! again, half a minute later at first and less often each time, up to every ten minutes.
//! A refusal is still final.

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

/// Seconds to wait after this many failures in a row.
pub const FIRST_DELAY: Duration = Duration::from_secs(30);
pub const LONGEST_DELAY: Duration = Duration::from_secs(600);

pub struct FetchRetry {
    waiting: HashMap<String, Waiting>,
}

struct Waiting {
    failures: u32,
    not_before: SystemTime,
}

impl FetchRetry {
    pub fn new() -> Self {
        Self {
            waiting: HashMap::new(),
        }
    }

    /// Seconds to wait after this many failures in a row: 30, 60, 120 … capped at 600.
    pub fn delay(after_failures: u32) -> Duration {
        let shifted = if after_failures == 0 {
            Duration::ZERO
        } else {
            // 30 * 2^(n-1), saturating well before the cap.
            FIRST_DELAY.saturating_mul(1u32.checked_shl(after_failures - 1).unwrap_or(u32::MAX))
        };
        shifted.min(LONGEST_DELAY)
    }

    /// Records a failure, and returns how long until the song may be tried again.
    pub fn failed(&mut self, song_id: &str, now: SystemTime) -> Duration {
        let failures = self.waiting.get(song_id).map(|w| w.failures).unwrap_or(0) + 1;
        let delay = Self::delay(failures);
        self.waiting.insert(
            song_id.to_string(),
            Waiting {
                failures,
                not_before: now + delay,
            },
        );
        delay
    }

    pub fn succeeded(&mut self, song_id: &str) {
        self.waiting.remove(song_id);
    }

    pub fn is_waiting(&self, song_id: &str, now: SystemTime) -> bool {
        self.waiting.get(song_id).is_some_and(|entry| entry.not_before > now)
    }

    /// The soonest any of `song_ids` may be tried again, if any of them is waiting.
    pub fn next_try<'a, I: IntoIterator<Item = &'a str>>(&self, song_ids: I, now: SystemTime) -> Option<SystemTime> {
        song_ids
            .into_iter()
            .filter_map(|id| self.waiting.get(id))
            .map(|entry| entry.not_before)
            .filter(|t| *t > now)
            .min()
    }

    /// The network came back: everything waiting may go now, though a song that keeps
    /// failing still waits longer after its next failure.
    pub fn network_returned(&mut self, now: SystemTime) {
        for entry in self.waiting.values_mut() {
            entry.not_before = now;
        }
    }
}

impl Default for FetchRetry {
    fn default() -> Self {
        Self::new()
    }
}

/// Lookups made by the dozen in the background -- a mix's songs, a radio's hundred and
/// fifty candidates -- a few at a time.
///
/// All at once, they filled the connections to the server. Building the day's mixes on
/// 2026-11-08 sent 155 song lookups in a second; each took four seconds to answer, and
/// what was tapped meanwhile queued behind them: a playlist took 3.5 s to open and a
/// search as long. A few at a time leaves room for what is waited on.
pub struct RequestLane {
    semaphore: tokio::sync::Semaphore,
}

impl RequestLane {
    /// For the mixes and the sonic radios: three of the six connections to the server.
    pub fn background() -> Self {
        Self::new(3)
    }

    pub fn new(limit: usize) -> Self {
        Self {
            semaphore: tokio::sync::Semaphore::new(limit.max(1)),
        }
    }

    /// Runs `work` once one of the lane's places is free.
    pub async fn run<F: std::future::Future>(&self, work: F) -> F::Output {
        let _permit = self.semaphore.acquire().await.expect("lane never closes");
        work.await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_793_700_000)
    }

    #[test]
    fn each_failure_waits_twice_as_long_up_to_ten_minutes() {
        assert_eq!(FetchRetry::delay(1), Duration::from_secs(30));
        assert_eq!(FetchRetry::delay(2), Duration::from_secs(60));
        assert_eq!(FetchRetry::delay(3), Duration::from_secs(120));
        assert_eq!(FetchRetry::delay(9), Duration::from_secs(600));
        assert_eq!(FetchRetry::delay(20), Duration::from_secs(600));
    }

    #[test]
    fn a_failed_song_waits_then_may_go_again() {
        let mut retry = FetchRetry::new();
        let now = now();
        assert!(!retry.is_waiting("a", now));
        retry.failed("a", now);
        assert!(retry.is_waiting("a", now + Duration::from_secs(29)));
        assert!(!retry.is_waiting("a", now + Duration::from_secs(31)));
        assert_eq!(retry.next_try(["a", "b"], now), Some(now + Duration::from_secs(30)));
        assert_eq!(retry.next_try(["b"], now), None);

        retry.succeeded("a");
        assert!(!retry.is_waiting("a", now));
    }

    #[test]
    fn the_network_coming_back_lets_everything_go_at_once() {
        let mut retry = FetchRetry::new();
        let now = now();
        retry.failed("a", now);
        retry.failed("a", now);
        assert!(retry.is_waiting("a", now + Duration::from_secs(45)));
        retry.network_returned(now + Duration::from_secs(5));
        assert!(!retry.is_waiting("a", now + Duration::from_secs(6)));
        // Its next failure still waits longer: it has failed twice already.
        let next = retry.failed("a", now + Duration::from_secs(6));
        assert_eq!(next, Duration::from_secs(120));
    }

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Counts what is running at once, and the most there ever were.
    #[derive(Default)]
    struct Gauge(AtomicUsize, AtomicUsize);

    impl Gauge {
        fn enter(&self) {
            let now = self.0.fetch_add(1, Ordering::SeqCst) + 1;
            self.1.fetch_max(now, Ordering::SeqCst);
        }
        fn leave(&self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn never_more_than_its_limit_at_once() {
        let lane = std::sync::Arc::new(RequestLane::new(3));
        let gauge = std::sync::Arc::new(Gauge::default());
        let mut set = tokio::task::JoinSet::new();
        for index in 0..40 {
            let lane = lane.clone();
            let gauge = gauge.clone();
            set.spawn(async move {
                let result = lane
                    .run(async {
                        gauge.enter();
                        tokio::time::sleep(Duration::from_millis(2)).await;
                        gauge.leave();
                        index
                    })
                    .await;
                result
            });
        }
        let mut answers = Vec::new();
        while let Some(answer) = set.join_next().await {
            answers.push(answer.unwrap());
        }
        let mut sorted = answers.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..40).collect::<Vec<_>>());
        assert_eq!(gauge.1.load(Ordering::SeqCst), 3);
        assert_eq!(gauge.0.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_free_lane_runs_at_once() {
        let lane = RequestLane::new(1);
        let first = lane.run(async { 1 }).await;
        let second = lane.run(async { 2 }).await;
        assert_eq!(first + second, 3);
    }
}
