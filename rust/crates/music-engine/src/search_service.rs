//! Search: the server's answer for what was typed and for its correction, side by side,
//! lyric lines for a phrase, and what is downloaded when there is no server. (Swift:
//! `SearchService`, `RecentSearches`.)

use std::sync::{Arc, Mutex};

use music_core::download_catalog::SwiftDate;
use music_core::models::SearchResult3;
use music_core::search::{SearchRanking, adding};
use music_core::subsonic::SubsonicClient;
use music_core::vocabulary::SearchVocabulary;

use crate::app::App;
use crate::sonic_service::LyricMatch;

pub struct Outcome {
    pub query: String,
    pub results: SearchResult3,
    pub correction: Option<String>,
    pub is_correction_only: bool,
    pub lyrics: Vec<LyricMatch>,
    pub is_offline: bool,
}

impl Outcome {
    pub fn is_empty(&self) -> bool {
        is_empty(&self.results) && self.lyrics.is_empty()
    }

    pub fn ranked_for(&self) -> String {
        if self.is_correction_only {
            self.correction.clone().unwrap_or_else(|| self.query.clone())
        } else {
            self.query.clone()
        }
    }
}

pub fn is_empty(r: &SearchResult3) -> bool {
    r.artist.as_ref().is_none_or(|v| v.is_empty())
        && r.album.as_ref().is_none_or(|v| v.is_empty())
        && r.song.as_ref().is_none_or(|v| v.is_empty())
}

const FRESH_FOR: f64 = 24.0 * 3600.0;
const PAGE_SIZE: i64 = 500;
const RECENT_KEY: &str = "search.recent";

#[derive(Default)]
pub struct SearchService {
    vocabulary: Mutex<Option<Arc<SearchVocabulary>>>,
    building: std::sync::atomic::AtomicBool,
    loaded: std::sync::atomic::AtomicBool,
}

fn file(app: &App) -> std::path::PathBuf {
    app.paths.metadata.join("search-vocabulary.json")
}

fn api(app: &App) -> SubsonicClient {
    let c = app.client.read().unwrap();
    c.clone_for_tasks()
}

impl SearchService {
    fn load(&self, app: &App) {
        if self.loaded.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if let Some(v) = std::fs::read(file(app))
            .ok()
            .and_then(|d| serde_json::from_slice::<SearchVocabulary>(&d).ok())
        {
            self.vocabulary.lock().unwrap().get_or_insert(Arc::new(v));
        }
    }

    /// Builds the vocabulary from every name in the library, when it is a day old.
    pub fn prepare(app: &Arc<App>) {
        let me = &app.search;
        me.load(app);
        if app.phase() != crate::app::Phase::Ready || app.is_server_unreachable() {
            return;
        }
        if me
            .vocabulary
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|v| SwiftDate::now().0 - v.built_at.0 < FRESH_FOR)
        {
            return;
        }
        if me.building.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            match all_names(&api(&app)).await {
                Ok(names) => {
                    let count = names.len();
                    let built = tokio::task::spawn_blocking(move || {
                        SearchVocabulary::build(names.iter().map(String::as_str), SwiftDate::now())
                    })
                    .await
                    .ok();
                    if let Some(built) = built {
                        if let Ok(data) = serde_json::to_vec(&built) {
                            let p = file(&app);
                            let _ = std::fs::write(p.with_extension("json.new"), data)
                                .and_then(|_| std::fs::rename(p.with_extension("json.new"), &p));
                        }
                        app.log(
                            "search",
                            &format!("vocabulary: {} words from {count} names", built.count()),
                        );
                        *app.search.vocabulary.lock().unwrap() = Some(Arc::new(built));
                    }
                }
                Err(e) => app.log("search", &format!("vocabulary not built: {}", e.message())),
            }
            app.search.building.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }

    /// Searches for `text`; `early` gets the typed words' answer when a correction or lyrics
    /// are still on the way.
    pub async fn search(
        app: &Arc<App>,
        text: &str,
        scope: &music_core::cache::LibraryScope,
        early: impl FnOnce(Outcome),
    ) -> Option<Outcome> {
        let query = text.trim().to_string();
        if query.is_empty() {
            return None;
        }
        if app.is_server_unreachable() {
            return Some(downloaded(app, &query));
        }
        Self::prepare(app);
        let correction = app
            .search
            .vocabulary
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|v| v.correction(&query));
        let client = api(app);
        // A single letter as itself, not a prefix of everything.
        let sent = if query.chars().count() == 1 {
            format!("\"{query}\"")
        } else {
            query.clone()
        };
        let is_phrase = query.split_whitespace().count() >= 2;
        let typed = client.search_in(&sent, 8, 12, 30, scope);
        let corrected = async {
            match &correction {
                Some(c) => client.search_in(c, 8, 12, 30, scope).await.ok(),
                None => None,
            }
        };
        let phrase = async {
            if is_phrase {
                app.sonic.lyric_matches(app, &query, 5).await
            } else {
                None
            }
        };
        let typed = typed.await.ok();
        if let Some(first) = typed.as_ref().filter(|r| !is_empty(r)) {
            if correction.is_some() || is_phrase {
                early(Outcome {
                    query: query.clone(),
                    results: SearchRanking::arranged(first, &query),
                    correction: None,
                    is_correction_only: false,
                    lyrics: Vec::new(),
                    is_offline: false,
                });
            }
        }
        let (corrected, phrase_lyrics) = tokio::join!(corrected, phrase);
        if typed.is_none() && corrected.is_none() {
            return Some(downloaded(app, &query));
        }
        let found = typed.unwrap_or_default();
        let found_by_correction = corrected.as_ref().is_some_and(|r| !is_empty(r));
        let correction_only = is_empty(&found) && found_by_correction;
        let merged = match &corrected {
            Some(c) => adding(&found, c),
            None => found.clone(),
        };
        let ranked_for = if correction_only {
            correction.clone().unwrap_or_else(|| query.clone())
        } else {
            query.clone()
        };
        let mut lyrics = phrase_lyrics.unwrap_or_default();
        if !is_phrase && query.chars().count() >= 3 && is_empty(&found) && !found_by_correction {
            lyrics = app.sonic.lyric_matches(app, &query, 5).await.unwrap_or_default();
        }
        Some(Outcome {
            results: SearchRanking::arranged(&merged, &ranked_for),
            correction: if found_by_correction { correction } else { None },
            is_correction_only: correction_only,
            query,
            lyrics,
            is_offline: false,
        })
    }

    pub fn recent(app: &App) -> Vec<String> {
        app.settings.strings(RECENT_KEY).unwrap_or_default()
    }

    pub fn record(app: &App, term: &str) {
        let trimmed = term.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut terms = Self::recent(app);
        terms.retain(|t| t.to_lowercase() != trimmed.to_lowercase());
        terms.insert(0, trimmed.to_string());
        terms.truncate(8);
        app.settings.set_strings(RECENT_KEY, &terms);
        app.emit(crate::app::Event::RecentSearches);
    }

    pub fn clear_recent(app: &App) {
        app.settings.remove(RECENT_KEY);
        app.emit(crate::app::Event::RecentSearches);
    }
}

/// With no server: what is downloaded and matches.
fn downloaded(app: &App, query: &str) -> Outcome {
    let folders = app.folders();
    let results = SearchResult3 {
        song: Some(folders.search(query).songs),
        ..Default::default()
    };
    // TODO(lyrics): lines from the lyrics kept with downloads (Swift: `KeptLyricsSearch`).
    Outcome {
        query: query.into(),
        results: SearchRanking::arranged(&results, query),
        correction: None,
        is_correction_only: false,
        lyrics: Vec::new(),
        is_offline: true,
    }
}

async fn all_names(client: &SubsonicClient) -> Result<Vec<String>, music_core::subsonic::ClientError> {
    let mut names = Vec::new();
    let (mut oa, mut ob, mut os) = (0, 0, 0);
    let (mut ma, mut mb, mut ms) = (true, true, true);
    while ma || mb || ms {
        let page = client
            .search_page(
                "",
                if ma { PAGE_SIZE } else { 0 },
                if mb { PAGE_SIZE } else { 0 },
                if ms { PAGE_SIZE } else { 0 },
                oa,
                ob,
                os,
                &music_core::cache::LibraryScope::All,
            )
            .await?;
        let (artists, albums, songs) = (
            page.artist.unwrap_or_default(),
            page.album.unwrap_or_default(),
            page.song.unwrap_or_default(),
        );
        names.extend(artists.iter().map(|a| a.name.clone()));
        names.extend(albums.iter().map(|a| a.name.clone()));
        for s in &songs {
            names.push(s.title.clone());
            if let Some(a) = &s.artist {
                names.push(a.clone());
            }
        }
        if ma {
            ma = artists.len() as i64 == PAGE_SIZE;
            oa += PAGE_SIZE;
        }
        if mb {
            mb = albums.len() as i64 == PAGE_SIZE;
            ob += PAGE_SIZE;
        }
        if ms {
            ms = songs.len() as i64 == PAGE_SIZE;
            os += PAGE_SIZE;
        }
    }
    Ok(names)
}
