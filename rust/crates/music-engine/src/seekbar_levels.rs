//! What the seekbar draws for each track: its loudness, start to end, from the sonic
//! service. Kept in memory and in a small file per track in Caches, so a track played again
//! has its shape before it starts. A 404 (not analysed yet) is asked again after ten minutes;
//! a service that cannot be reached is left alone for two. (Swift: `SeekbarLevelsStore`.)

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::app::{App, Event};

pub const LEVEL_POINTS: i64 = 128;
const NOT_ANALYSED_RETRY: Duration = Duration::from_secs(10 * 60);
const UNREACHABLE_RETRY: Duration = Duration::from_secs(2 * 60);

#[derive(Default)]
struct State {
    fetched: HashMap<String, Vec<f32>>,
    looked: HashSet<String>,
    in_flight: HashSet<String>,
    not_analysed: HashMap<String, Instant>,
    unreachable_until: Option<Instant>,
}

#[derive(Default)]
pub struct SeekbarLevels(Mutex<State>);

fn file(app: &App, song_id: &str) -> PathBuf {
    app.paths
        .seekbar_levels
        .join(format!("{}.json", song_id.replace('/', "_")))
}

impl SeekbarLevels {
    /// Whatever is in memory.
    pub fn levels(&self, song_id: &str) -> Option<Vec<f32>> {
        self.0.lock().unwrap().fetched.get(song_id).cloned()
    }

    /// From disk, else from the service, on a task of its own: a screen that moves on does
    /// not cancel a fetch half done. Emits `SeekbarLevels` when they arrive.
    pub fn request(app: &Arc<App>, song_id: &str) {
        let me = &app.seekbar_levels;
        {
            let mut state = me.0.lock().unwrap();
            if state.fetched.contains_key(song_id) {
                return;
            }
            if state.looked.insert(song_id.to_string()) {
                let stored: Option<Vec<f32>> = std::fs::read(file(app, song_id))
                    .ok()
                    .and_then(|d| serde_json::from_slice(&d).ok())
                    .filter(|l: &Vec<f32>| !l.is_empty());
                if let Some(stored) = stored {
                    state.fetched.insert(song_id.to_string(), stored);
                    drop(state);
                    app.emit(Event::SeekbarLevels);
                    return;
                }
            }
            let now = Instant::now();
            if state.in_flight.contains(song_id)
                || state.unreachable_until.is_some_and(|u| now < u)
                || state
                    .not_analysed
                    .get(song_id)
                    .is_some_and(|at| now.duration_since(*at) < NOT_ANALYSED_RETRY)
            {
                return;
            }
            state.in_flight.insert(song_id.to_string());
        }
        let (app, id) = (app.clone(), song_id.to_string());
        app.runtime.spawn({
            let app = app.clone();
            async move {
                let answer = app.sonic.client(&app).levels(&id, LEVEL_POINTS).await;
                let me = &app.seekbar_levels;
                let mut state = me.0.lock().unwrap();
                state.in_flight.remove(&id);
                match answer {
                    Ok(Some(levels)) if !levels.levels.is_empty() => {
                        state.unreachable_until = None;
                        state.not_analysed.remove(&id);
                        if let Ok(data) = serde_json::to_vec(&levels.levels) {
                            let path = file(&app, &id);
                            let part = path.with_extension("json.part");
                            if std::fs::write(&part, data).is_ok() {
                                let _ = std::fs::rename(part, path);
                            }
                        }
                        state.fetched.insert(id, levels.levels);
                        drop(state);
                        app.emit(Event::SeekbarLevels);
                    }
                    Ok(_) => {
                        state.not_analysed.insert(id, Instant::now());
                    }
                    Err(error) => {
                        if error.is_service_wide() {
                            state.unreachable_until = Some(Instant::now() + UNREACHABLE_RETRY);
                        } else {
                            state.not_analysed.insert(id.clone(), Instant::now());
                        }
                        drop(state);
                        app.log("sonic", &format!("levels for {id}: {error}"));
                    }
                }
            }
        });
    }
}
