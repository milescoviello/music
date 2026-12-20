//! Where each track's spectrum stops (`music_analysis::bandwidth`), for the signal path's
//! word on a lossless file that was lossy before. Asked of the sonic service first, which
//! checks every track with its analysis; else checked here when the signal path asks, from
//! the copy on this device, or from the stream on a network that is not metered. Kept by
//! song id on disk, so a track is read once. Emits `TrackAnalysis` when a check finishes.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use music_analysis::bandwidth::{self, Reach};
use music_core::models::Song;
use music_player::output::Policy;
use serde::Deserialize;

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

    pub fn request(app: &Arc<App>, song: &Song) {
        {
            let mut state = app.spectrum_checks.0.lock().unwrap();
            if Self::loaded(&mut state, app).contains_key(&song.id) || state.running.contains(&song.id) {
                return;
            }
            state.running.insert(song.id.clone());
        }
        let (app, song) = (app.clone(), song.clone());
        app.runtime.spawn({
            let app = app.clone();
            async move {
                let outcome = match Self::from_service(&app, &song.id).await {
                    Some(reach) => Some(Ok(reach)),
                    None => match Self::here(&app, &song) {
                        Some(location) => Some(
                            app.runtime
                                .spawn_blocking(move || bandwidth::reach_of(&location).map_err(|e| e.to_string()))
                                .await
                                .unwrap_or_else(|e| Err(e.to_string())),
                        ),
                        None => None,
                    },
                };
                Self::finish(&app, &song.id, outcome);
            }
        });
    }

    /// The service's check, when it has made one; `None` out of reach or before it has.
    async fn from_service(app: &App, song_id: &str) -> Option<Option<Reach>> {
        #[derive(Deserialize)]
        struct Checked {
            reach: Option<Reach>,
        }
        app.sonic
            .client(app)
            .get_if_present::<Checked>(&format!("v1/tracks/{song_id}/bandwidth"), &[], Duration::from_secs(5))
            .await
            .ok()
            .flatten()
            .map(|checked| checked.reach)
    }

    fn here(app: &Arc<App>, song: &Song) -> Option<music_player::track::MediaLocation> {
        let policy = PlaybackPolicy::new(Arc::new(EngineContext(app.clone())));
        let location = policy.locate(song)?;
        (location.is_local || matches!(app.network(), Network::Wifi | Network::Wired)).then_some(location)
    }

    /// `None`: not checked, the service having none and no copy to be read here.
    fn finish(app: &App, id: &str, outcome: Option<Result<Option<Reach>, String>>) {
        let mut state = app.spectrum_checks.0.lock().unwrap();
        state.running.remove(id);
        match outcome {
            None => {}
            Some(Ok(reach)) => {
                let known = Self::loaded(&mut state, app);
                known.insert(id.to_string(), reach);
                let saved = serde_json::to_vec(known).map(|bytes| std::fs::write(file(app), bytes));
                drop(state);
                if !matches!(saved, Ok(Ok(()))) {
                    app.log("analysis", &format!("{id}: its spectrum check could not be kept"));
                }
                app.emit(Event::TrackAnalysis);
            }
            Some(Err(error)) => {
                drop(state);
                app.log("analysis", &format!("{id}: its spectrum could not be checked: {error}"));
            }
        }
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
