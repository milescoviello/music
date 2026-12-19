//! Where each track's spectrum stops (`music_analysis::bandwidth`), for the signal path's
//! word on a lossless file that was lossy before. Checked when the signal path asks, from
//! the copy on this device, or from the stream on a network that is not metered; kept by
//! song id on disk, so a track is read once. Emits `TrackAnalysis` when a check finishes.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use music_analysis::bandwidth::{self, Reach};
use music_core::models::Song;
use music_player::output::Policy;

use crate::app::{App, EngineContext, Event};
use crate::context::Network;
use crate::controller::PlaybackPolicy;

#[derive(Default)]
struct State {
    /// `None` inside: checked, and too quiet throughout to say.
    known: Option<HashMap<String, Option<Reach>>>,
    running: HashSet<String>,
}

#[derive(Default)]
pub struct SpectrumChecks(Mutex<State>);

impl SpectrumChecks {
    /// The track's check: `None` before it has run.
    pub fn get(&self, app: &App, song_id: &str) -> Option<Option<Reach>> {
        let mut state = self.0.lock().unwrap();
        Self::loaded(&mut state, app).get(song_id).copied()
    }

    pub fn is_running(&self, song_id: &str) -> bool {
        self.0.lock().unwrap().running.contains(song_id)
    }

    /// Checks `song` on a thread of its own, unless it has been or is being checked, or its
    /// bytes are only to be had over a metered network.
    pub fn request(app: &Arc<App>, song: &Song) {
        {
            let mut state = app.spectrum_checks.0.lock().unwrap();
            if Self::loaded(&mut state, app).contains_key(&song.id) || state.running.contains(&song.id) {
                return;
            }
        }
        let policy = PlaybackPolicy::new(Arc::new(EngineContext(app.clone())));
        let Some(location) = policy.locate(song) else {
            return;
        };
        if !location.is_local && !matches!(app.network(), Network::Wifi | Network::Wired) {
            return;
        }
        app.spectrum_checks.0.lock().unwrap().running.insert(song.id.clone());
        let (app, id) = (app.clone(), song.id.clone());
        app.runtime.spawn_blocking({
            let app = app.clone();
            move || {
                let outcome = bandwidth::reach_of(&location);
                let mut state = app.spectrum_checks.0.lock().unwrap();
                state.running.remove(&id);
                match outcome {
                    Ok(reach) => {
                        let known = Self::loaded(&mut state, &app);
                        known.insert(id.clone(), reach);
                        let saved = serde_json::to_vec(known).map(|bytes| std::fs::write(file(&app), bytes));
                        drop(state);
                        if !matches!(saved, Ok(Ok(()))) {
                            app.log("analysis", &format!("{id}: its spectrum check could not be kept"));
                        }
                        app.emit(Event::TrackAnalysis);
                    }
                    Err(error) => {
                        drop(state);
                        app.log("analysis", &format!("{id}: its spectrum could not be checked: {error}"));
                    }
                }
            }
        });
    }

    fn loaded<'a>(state: &'a mut State, app: &App) -> &'a mut HashMap<String, Option<Reach>> {
        state.known.get_or_insert_with(|| {
            std::fs::read(file(app))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        })
    }
}

fn file(app: &App) -> PathBuf {
    app.paths.caches.join("spectrum-checks.json")
}
