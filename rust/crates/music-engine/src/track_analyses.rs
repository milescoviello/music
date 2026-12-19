//! Each track's analysis for the screens that show it: the Analysis pane, and the seek
//! bar's sections and beats. Asked of the server once per track while the app runs (a copy
//! is kept on disk, with the download for a downloaded track); a track the server has not
//! analysed yet is asked again after ten minutes. With the server out of reach, the copy
//! kept shows, or one made here before, or one is made now from the audio on this device.
//! The last few are held in memory. Emits `TrackAnalysis` when one arrives.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::analysis::Fetched;

use crate::app::{App, Event};

const NOT_YET_RETRY: Duration = Duration::from_secs(10 * 60);
const UNREACHABLE_RETRY: Duration = Duration::from_secs(2 * 60);
const HELD: usize = 12;

#[derive(Default)]
struct State {
    found: HashMap<String, Arc<Fetched>>,
    order: VecDeque<String>,
    in_flight: HashSet<String>,
    /// Asked, and the server could not be reached, with no copy kept.
    failed: HashSet<String>,
    asked_at: HashMap<String, Instant>,
    unreachable_until: Option<Instant>,
}

#[derive(Default)]
pub struct TrackAnalyses(Mutex<State>);

impl TrackAnalyses {
    /// What is known of the track now: the server's analysis, the copy kept, or that the
    /// server has not reached it. `None` before anything is known.
    pub fn get(&self, song_id: &str) -> Option<Arc<Fetched>> {
        self.0.lock().unwrap().found.get(song_id).cloned()
    }

    /// The last ask for the track found the server out of reach and no copy kept.
    pub fn failed(&self, song_id: &str) -> bool {
        self.0.lock().unwrap().failed.contains(song_id)
    }

    /// Asks the server, on a task of its own, unless the answer is in hand or was "not
    /// yet" a short while ago.
    pub fn request(app: &Arc<App>, song_id: &str) {
        {
            let mut state = app.track_analyses.0.lock().unwrap();
            let now = Instant::now();
            let known = state.found.get(song_id).map(|f| matches!(**f, Fetched::Server(_)));
            let recently = state
                .asked_at
                .get(song_id)
                .is_some_and(|at| now.duration_since(*at) < NOT_YET_RETRY);
            if known == Some(true) || (known.is_some() && recently) || state.in_flight.contains(song_id) {
                return;
            }
            if state.unreachable_until.is_some_and(|u| now < u) {
                // Once per track while it is out of reach: asking again changes nothing.
                let settled = state.found.contains_key(song_id) || state.failed.contains(song_id);
                drop(state);
                if !settled {
                    Self::without_server(app, song_id);
                }
                return;
            }
            state.in_flight.insert(song_id.to_string());
            state.asked_at.insert(song_id.to_string(), now);
        }
        let (app, id) = (app.clone(), song_id.to_string());
        app.runtime.spawn({
            let app = app.clone();
            async move {
                let answer = app.sonic.analysis(&app, &id).await;
                let mut state = app.track_analyses.0.lock().unwrap();
                state.in_flight.remove(&id);
                match answer {
                    Ok(fetched) => {
                        state.failed.remove(&id);
                        if !matches!(fetched, Fetched::Kept(_)) {
                            state.unreachable_until = None;
                        }
                        // Not analysed by the server yet: one made here before, or one made
                        // now for the song playing.
                        let fetched = match fetched {
                            Fetched::NotYet => match app.sonic.made_here(&app).kept(&id) {
                                Some(analysis) => Fetched::Here(analysis),
                                None => {
                                    crate::local_analysis::fill(&app, &id);
                                    Fetched::NotYet
                                }
                            },
                            other => other,
                        };
                        state.hold(id.clone(), fetched);
                        drop(state);
                        app.emit(Event::TrackAnalysis);
                    }
                    Err(error) => {
                        state.unreachable_until = Some(Instant::now() + UNREACHABLE_RETRY);
                        drop(state);
                        app.log("analysis", &format!("{id}: could not ask for its analysis: {error}"));
                        Self::without_server(&app, &id);
                    }
                }
            }
        });
    }
}

impl TrackAnalyses {
    /// The server out of reach: the copy kept on this device, one made here before, or else
    /// one made now from the track's audio here (`local_analysis` says when it can be).
    fn without_server(app: &Arc<App>, song_id: &str) {
        let found = app
            .sonic
            .kept_analysis(app, song_id)
            .map(Fetched::Kept)
            .or_else(|| app.sonic.made_here(app).kept(song_id).map(Fetched::Here));
        {
            let mut state = app.track_analyses.0.lock().unwrap();
            match found {
                Some(fetched) => {
                    state.failed.remove(song_id);
                    state.hold(song_id.to_string(), fetched);
                }
                None => {
                    state.failed.insert(song_id.to_string());
                }
            }
        }
        if !app.track_analyses.has(song_id) {
            crate::local_analysis::fill(app, song_id);
        }
        app.emit(Event::TrackAnalysis);
    }

    fn has(&self, song_id: &str) -> bool {
        self.0.lock().unwrap().found.contains_key(song_id)
    }

    /// An analysis made here, held as the track's until the server's comes.
    pub fn hold_here(app: &App, song_id: &str, analysis: music_core::analysis::Analysis) {
        let mut state = app.track_analyses.0.lock().unwrap();
        state.failed.remove(song_id);
        state.hold(song_id.to_string(), Fetched::Here(analysis));
    }
}

impl State {
    fn hold(&mut self, id: String, fetched: Fetched) {
        if self.found.insert(id.clone(), Arc::new(fetched)).is_none() {
            self.order.push_back(id);
        }
        while self.order.len() > HELD {
            if let Some(oldest) = self.order.pop_front() {
                self.found.remove(&oldest);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_few_are_held() {
        let mut state = State::default();
        for i in 0..HELD + 3 {
            state.hold(format!("t{i}"), Fetched::NotYet);
        }
        assert_eq!(state.found.len(), HELD);
        assert!(!state.found.contains_key("t0"));
        assert!(state.found.contains_key(&format!("t{}", HELD + 2)));
    }
}
