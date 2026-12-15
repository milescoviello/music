//! An analysis made on this device for the song playing when the server has not analysed it
//! yet: from its download or cached copy, or (where streams are allowed) its stream, without
//! the network (so no similarity, tags or voice). Kept apart from the server's copies
//! (`AnalysisStore::made_here`) and shown until the server's comes. One at a time. The phone
//! allows files only, and stops it while it is hot or in Low Power Mode (`set_allowed`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use music_player::output::Policy;

use crate::app::{App, EngineContext, Event};
use crate::controller::PlaybackPolicy;
use crate::track_analyses::TrackAnalyses;

static ALLOWED: AtomicBool = AtomicBool::new(true);
static FROM_STREAMS: AtomicBool = AtomicBool::new(true);
/// The song being analysed, if one is.
static WORKING: Mutex<Option<String>> = Mutex::new(None);

/// Whether analyses may be made here now, and whether from a stream as well as a file.
pub fn set_allowed(allowed: bool, from_streams: bool) {
    ALLOWED.store(allowed, Ordering::SeqCst);
    FROM_STREAMS.store(from_streams, Ordering::SeqCst);
}

/// Analyses `song_id` here if it is the song playing and analysing is allowed.
pub fn fill(app: &Arc<App>, song_id: &str) {
    if !ALLOWED.load(Ordering::SeqCst) {
        return;
    }
    let Some(song) = app
        .engine()
        .and_then(|engine| engine.snapshot().current)
        .filter(|song| song.id == song_id)
    else {
        return;
    };
    let policy = PlaybackPolicy::new(Arc::new(EngineContext(app.clone())));
    let Some(location) = policy.locate(&song) else {
        return;
    };
    if !location.is_local && !FROM_STREAMS.load(Ordering::SeqCst) {
        app.log(
            "analysis",
            &format!("{song_id}: not analysed here: no copy on this device"),
        );
        return;
    }
    {
        let mut working = WORKING.lock().unwrap();
        if working.is_some() {
            return;
        }
        *working = Some(song_id.to_string());
    }
    let (app, id) = (app.clone(), song_id.to_string());
    app.runtime.spawn_blocking({
        let app = app.clone();
        move || {
            let started = Instant::now();
            let outcome = music_analysis::analyse_location(&location, None);
            *WORKING.lock().unwrap() = None;
            match outcome {
                Ok(outcome) => {
                    app.log(
                        "analysis",
                        &format!("{id}: analysed here in {:.1} s", started.elapsed().as_secs_f64()),
                    );
                    if let Err(error) = app.sonic.made_here(&app).keep(&id, &outcome.analysis) {
                        app.log(
                            "analysis",
                            &format!("{id}: could not keep the analysis made here: {error}"),
                        );
                    }
                    TrackAnalyses::hold_here(&app, &id, outcome.analysis);
                    app.emit(Event::TrackAnalysis);
                }
                Err(error) => app.log("analysis", &format!("{id}: could not be analysed here: {error}")),
            }
        }
    });
}
