use std::sync::Arc;

use music_core::analysis::{Analysis, Fetched, facts, section_title};
use music_engine::app::{App, Event};
use music_engine::track_analyses::TrackAnalyses;

use music_core::slot::Slot;

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct AnalysisFact {
    pub title: String,
    pub value: String,
}

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct AnalysisFactGroup {
    pub title: String,
    pub rows: Vec<AnalysisFact>,
}

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct TrackAnalysisFound {
    pub document_json: String,
    pub facts: Vec<AnalysisFactGroup>,
    pub section_titles: Vec<String>,
}

#[derive(Debug, PartialEq, uniffi::Enum)]
pub enum TrackAnalysisState {
    Server { found: TrackAnalysisFound },
    Kept { found: TrackAnalysisFound },
    NotYet,
    Here { found: TrackAnalysisFound },
    Unreachable,
    Reading,
}

#[uniffi::export(with_foreign)]
pub trait AnalysisListener: Send + Sync {
    fn on_track_analysis(&self);
}

fn listener_slot() -> &'static Slot<Arc<dyn AnalysisListener>> {
    static SLOT: Slot<Arc<dyn AnalysisListener>> = Slot::new();
    &SLOT
}

#[uniffi::export]
pub fn register_analysis_listener(listener: Option<Arc<dyn AnalysisListener>>) {
    listener_slot().set(listener);
}

#[uniffi::export]
pub fn track_analysis(song_id: String) -> Option<TrackAnalysisState> {
    let app = crate::app_slot().get()?;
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

pub(crate) fn follow(app: &App) {
    app.subscribe(|event| {
        if event == Event::TrackAnalysis
            && let Some(listener) = listener_slot().get()
        {
            listener.on_track_analysis();
        }
    });
}

#[uniffi::export]
pub fn voice_filter() -> String {
    match crate::app_slot().get() {
        Some(app) => app.sonic.voices.filter().key().to_string(),
        None => music_core::voices::VoiceFilter::Any.key().to_string(),
    }
}

#[uniffi::export]
pub fn set_voice_filter(key: String) -> bool {
    let (Some(app), Some(filter)) = (crate::app_slot().get(), music_core::voices::VoiceFilter::from_key(&key)) else {
        return false;
    };
    music_engine::voices::VoicesService::set_filter(&app, filter);
    true
}

#[uniffi::export]
pub fn kept_song_ids(song_ids: Vec<String>) -> Vec<String> {
    let Some(app) = crate::app_slot().get() else {
        return song_ids;
    };
    music_engine::voices::VoicesService::refresh_soon(&app);
    song_ids
        .into_iter()
        .filter(|id| app.sonic.voices.keeps(id) != Some(false))
        .collect()
}

#[uniffi::export]
pub fn more_like_this_json(song_id: String) -> Option<String> {
    let app = crate::app_slot().get()?;
    let found = app.runtime.block_on(app.sonic.more_like_this(&app, &song_id, 12))?;
    let items: Vec<serde_json::Value> = found
        .into_iter()
        .map(|(song, why)| serde_json::json!({ "song": song, "why": why }))
        .collect();
    serde_json::to_string(&items).ok()
}

#[uniffi::export]
pub fn queue_key_clashes(song_ids: Vec<String>) -> Vec<String> {
    let Some(app) = crate::app_slot().get() else {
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
