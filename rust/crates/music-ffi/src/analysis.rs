//! The playing track's analysis for the phone's player: the engine's `TrackAnalyses`, the
//! one the desktop reads, and a listener told when an answer arrives.

use std::sync::{Arc, Mutex, OnceLock};

use music_core::analysis::{Analysis, Fetched, facts, section_title};
use music_engine::app::{App, Event};
use music_engine::track_analyses::TrackAnalyses;

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct AnalysisFact {
    pub title: String,
    pub value: String,
}

/// A titled group of figures, as the desktop lists them too.
#[derive(Debug, PartialEq, uniffi::Record)]
pub struct AnalysisFactGroup {
    pub title: String,
    pub rows: Vec<AnalysisFact>,
}

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct TrackAnalysisFound {
    /// The JSON document the server serves.
    pub document_json: String,
    pub facts: Vec<AnalysisFactGroup>,
    /// Each section's row title, in order: "Chorus (C)".
    pub section_titles: Vec<String>,
}

/// What is known of a track's analysis.
#[derive(Debug, PartialEq, uniffi::Enum)]
pub enum TrackAnalysisState {
    /// The server's analysis.
    Server { found: TrackAnalysisFound },
    /// The copy kept from an earlier answer, the server out of reach.
    Kept { found: TrackAnalysisFound },
    /// The server has not analysed the track yet.
    NotYet,
    /// Made on this device, as the server has not analysed the track yet: no tags or voice.
    Here { found: TrackAnalysisFound },
    /// The server could not be reached and no copy is kept.
    Unreachable,
    /// Asked for, no answer yet.
    Reading,
}

/// Told when a track's analysis arrives, or the asking failed: read `track_analysis` again.
#[uniffi::export(with_foreign)]
pub trait AnalysisListener: Send + Sync {
    fn on_track_analysis(&self);
}

fn listener_slot() -> &'static Mutex<Option<Arc<dyn AnalysisListener>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<dyn AnalysisListener>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

/// Register the player's listener, or take it back with `nil`.
#[uniffi::export]
pub fn register_analysis_listener(listener: Option<Arc<dyn AnalysisListener>>) {
    *listener_slot().lock().unwrap() = listener;
}

/// The track's analysis as far as it is known, asking the server when it is due (the
/// desktop's rules: once per track while the app runs, a track not analysed yet again after
/// ten minutes). `None` before the engine has started.
#[uniffi::export]
pub fn track_analysis(song_id: String) -> Option<TrackAnalysisState> {
    let app = crate::app_slot().lock().unwrap().clone()?;
    TrackAnalyses::request(&app, &song_id);
    Some(state(&app.track_analyses, &song_id))
}

fn found(analysis: &Analysis) -> TrackAnalysisFound {
    TrackAnalysisFound {
        document_json: serde_json::to_string(analysis).expect("an analysis serializes"),
        facts: facts(analysis)
            .into_iter()
            .map(|group| AnalysisFactGroup {
                title: group.title.to_string(),
                rows: group
                    .rows
                    .into_iter()
                    .map(|fact| AnalysisFact {
                        title: fact.title.to_string(),
                        value: fact.value,
                    })
                    .collect(),
            })
            .collect(),
        section_titles: analysis
            .sections
            .iter()
            .map(|s| section_title(&s.name, &s.group))
            .collect(),
    }
}

fn state(analyses: &TrackAnalyses, song_id: &str) -> TrackAnalysisState {
    match analyses.get(song_id).as_deref() {
        Some(Fetched::Server(analysis)) => TrackAnalysisState::Server { found: found(analysis) },
        Some(Fetched::Kept(analysis)) => TrackAnalysisState::Kept { found: found(analysis) },
        Some(Fetched::NotYet) => TrackAnalysisState::NotYet,
        Some(Fetched::Here(analysis)) => TrackAnalysisState::Here { found: found(analysis) },
        None if analyses.failed(song_id) => TrackAnalysisState::Unreachable,
        None => TrackAnalysisState::Reading,
    }
}

/// Passes the engine's `TrackAnalysis` events to the listener registered, whenever it is.
pub(crate) fn follow(app: &App) {
    app.subscribe(|event| {
        if event == Event::TrackAnalysis
            && let Some(listener) = listener_slot().lock().unwrap().clone()
        {
            listener.on_track_analysis();
        }
    });
}

/// The instrumental filter chosen, as settings keep it: "any", "instrumental" or "vocals".
#[uniffi::export]
pub fn voice_filter() -> String {
    match crate::app_slot().lock().unwrap().clone() {
        Some(app) => app.sonic.voices.filter().key().to_string(),
        None => music_core::voices::VoiceFilter::Any.key().to_string(),
    }
}

/// Chooses the instrumental filter for Autoplay, stations, mixes and search; an unknown key
/// is refused.
#[uniffi::export]
pub fn set_voice_filter(key: String) -> bool {
    let (Some(app), Some(filter)) = (
        crate::app_slot().lock().unwrap().clone(),
        music_core::voices::VoiceFilter::from_key(&key),
    ) else {
        return false;
    };
    music_engine::voices::VoicesService::set_filter(&app, filter);
    true
}

/// Which of these songs the instrumental filter keeps, in their order: all of them with no
/// filter chosen or no list from the server yet.
#[uniffi::export]
pub fn kept_song_ids(song_ids: Vec<String>) -> Vec<String> {
    let Some(app) = crate::app_slot().lock().unwrap().clone() else {
        return song_ids;
    };
    music_engine::voices::VoicesService::refresh_soon(&app);
    song_ids
        .into_iter()
        .filter(|id| app.sonic.voices.keeps(id) != Some(false))
        .collect()
}

/// More like this for a song, as JSON `[{"song": Song, "why": ["the same tempo", ...]}]`:
/// near in sound, then in tempo and key. Nil when the server has nothing or cannot be
/// reached. It waits for the server, so it is called off the main thread.
#[uniffi::export]
pub fn more_like_this_json(song_id: String) -> Option<String> {
    let app = crate::app_slot().lock().unwrap().clone()?;
    let found = app.runtime.block_on(app.sonic.more_like_this(&app, &song_id, 12))?;
    let items: Vec<serde_json::Value> = found
        .into_iter()
        .map(|(song, why)| serde_json::json!({ "song": song, "why": why }))
        .collect();
    serde_json::to_string(&items).ok()
}

/// Of these songs, in play order (the one playing first), those whose key does not mix with
/// the one before them, for Up Next. Keys not known yet are asked for, and the analysis
/// listener is told when they come.
#[uniffi::export]
pub fn queue_key_clashes(song_ids: Vec<String>) -> Vec<String> {
    let Some(app) = crate::app_slot().lock().unwrap().clone() else {
        return Vec::new();
    };
    music_engine::queue_keys::QueueKeys::clashes(&app, &song_ids)
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_never_asked_about_is_being_read() {
        assert_eq!(state(&TrackAnalyses::default(), "song-a"), TrackAnalysisState::Reading);
    }
}
