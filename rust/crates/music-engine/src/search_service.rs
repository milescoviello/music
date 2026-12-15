//! Search: the whole library searched on this device (`library_search`) once its listing is
//! here, else the server's answer for what was typed and for its correction, side by side;
//! lyric lines for a phrase; and what is downloaded when there is no server. (Swift:
//! `SearchService`, `RecentSearches`.)

use std::sync::{Arc, Mutex};

use music_core::download_catalog::SwiftDate;
use music_core::library_search::{Found, LibrarySearch, Listing, Meanings, Plays};
use music_core::models::{Album, SearchResult3, Song};
use music_core::search::{SearchRanking, TopResult, adding};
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
    /// The one thing the search most probably meant, when the library on this device
    /// answered; else the page picks it from the server's results.
    pub top: Option<TopResult>,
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

/// How old the library's listing may be before it is fetched again: a song added this
/// afternoon is found this evening, and until then by the server's search.
const FRESH_FOR: f64 = 6.0 * 3600.0;
/// How old the ranking's play counts may be before they are read again.
const PLAYS_FRESH_FOR: f64 = 15.0 * 60.0;
const PAGE_SIZE: i64 = 500;
const RECENT_KEY: &str = "search.recent";

#[derive(Default)]
pub struct SearchService {
    vocabulary: Mutex<Option<Arc<SearchVocabulary>>>,
    /// The whole library, searched on this device, and when its play counts were read.
    library: Mutex<Option<(LibrarySearch, SwiftDate)>>,
    building: std::sync::atomic::AtomicBool,
    loaded: std::sync::atomic::AtomicBool,
}

fn file(app: &App) -> std::path::PathBuf {
    app.paths.metadata.join("search-vocabulary.json")
}

fn listing_file(app: &App) -> std::path::PathBuf {
    app.paths.metadata.join("search-library.json")
}

/// What the names in other languages mean, as the sonic service last said (`Meanings`).
fn meanings_file(app: &App) -> std::path::PathBuf {
    app.paths.metadata.join("search-meanings.json")
}

fn kept_meanings(app: &App) -> Meanings {
    std::fs::read(meanings_file(app))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// Every play the history holds, and the server's counts where they say more.
struct AllTime;

impl Plays for AllTime {
    fn song(&self, song: &Song) -> u32 {
        crate::play_counts::song(song)
    }
    fn album(&self, album: &Album) -> u32 {
        crate::play_counts::album(album)
    }
    fn artist(&self, name: &str) -> u32 {
        crate::play_counts::artist(name)
    }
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
        if let Some(listing) = std::fs::read(listing_file(app))
            .ok()
            .and_then(|d| serde_json::from_slice::<Listing>(&d).ok())
        {
            let index = LibrarySearch::new(listing, &kept_meanings(app), &AllTime);
            self.library.lock().unwrap().get_or_insert((index, SwiftDate::now()));
        }
    }

    /// The library's whole listing as it is kept on disk (`Listing`, JSON), for the phone to
    /// put in Spotlight; fetched first when it is missing or old, so None until then.
    pub fn listing_json(app: &Arc<App>) -> Option<String> {
        Self::prepare(app);
        std::fs::read_to_string(listing_file(app)).ok()
    }

    /// The library searched on this device, or None until its listing has been fetched.
    pub fn search_library(&self, query: &str) -> Option<Found> {
        let library = self.library.lock().unwrap();
        let (index, _) = library.as_ref().filter(|(index, _)| !index.is_empty())?;
        Some(index.search(query))
    }

    /// Reads the play counts again when they are a while old, so the ranking follows what
    /// is played.
    fn rank_again(app: &Arc<App>) {
        let stale = app
            .search
            .library
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(_, at)| SwiftDate::now().0 - at.0 > PLAYS_FRESH_FOR);
        if !stale {
            return;
        }
        let app = app.clone();
        app.runtime.handle().clone().spawn_blocking(move || {
            if let Some((index, at)) = app.search.library.lock().unwrap().as_mut() {
                index.rank_again(&AllTime);
                *at = SwiftDate::now();
            }
        });
    }

    /// Fetches the library's whole listing when it is missing or old, and builds from it the
    /// index searched on this device and the vocabulary that puts a misspelt query right.
    pub fn prepare(app: &Arc<App>) {
        let me = &app.search;
        me.load(app);
        Self::rank_again(app);
        if app.phase() != crate::app::Phase::Ready || app.is_server_unreachable() {
            return;
        }
        let fresh = |at: &SwiftDate| SwiftDate::now().0 - at.0 < FRESH_FOR;
        let listed = me
            .library
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(i, _)| fresh(&i.built_at));
        if listed
            && me
                .vocabulary
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|v| fresh(&v.built_at))
        {
            return;
        }
        if me.building.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        let runtime = app.runtime.handle().clone();
        runtime.spawn(async move {
            match all_listed(&api(&app)).await {
                Ok(listing) => {
                    let names = names_in(&listing);
                    let count = names.len();
                    save(&listing_file(&app), &listing);
                    let songs = listing.songs.len();
                    let meanings = fetch_meanings(&app).await;
                    let index = tokio::task::spawn_blocking(move || LibrarySearch::new(listing, &meanings, &AllTime))
                        .await
                        .ok();
                    if let Some(index) = index {
                        app.log("search", &format!("library on this device: {songs} songs"));
                        *app.search.library.lock().unwrap() = Some((index, SwiftDate::now()));
                    }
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
    /// What a search finds, kept to the instrumental filter, the early answer too.
    pub async fn search(
        app: &Arc<App>,
        text: &str,
        scope: &music_core::cache::LibraryScope,
        early: impl FnOnce(Outcome),
    ) -> Option<Outcome> {
        crate::voices::VoicesService::refresh_soon(app);
        let kept = |mut outcome: Outcome| {
            app.sonic.voices.keep_results(&mut outcome.results, &mut outcome.top);
            outcome
        };
        Self::search_everywhere(app, text, scope, |o| early(kept(o)))
            .await
            .map(kept)
    }

    async fn search_everywhere(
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
        // The library on this device answers for the whole library; a folder of it, or a
        // song added since its listing, is the server's to find.
        if matches!(scope, music_core::cache::LibraryScope::All)
            && let Some(found) = app.search.search_library(&query).filter(|f| !is_empty(&f.results))
        {
            let lyrics = if query.split_whitespace().count() >= 2 {
                app.sonic.lyric_matches(app, &query, 5).await.unwrap_or_default()
            } else {
                Vec::new()
            };
            return Some(Outcome {
                query,
                results: found.results,
                correction: None,
                is_correction_only: false,
                lyrics,
                is_offline: false,
                top: found.top,
            });
        }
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
        if let Some(first) = typed.as_ref().filter(|r| !is_empty(r))
            && (correction.is_some() || is_phrase)
        {
            early(Outcome {
                query: query.clone(),
                results: SearchRanking::arranged(first, &query),
                correction: None,
                is_correction_only: false,
                lyrics: Vec::new(),
                is_offline: false,
                top: None,
            });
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
            top: None,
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
    Outcome {
        query: query.into(),
        results: SearchRanking::arranged(&results, query),
        correction: None,
        is_correction_only: false,
        lyrics: kept_lyrics(app, query),
        is_offline: true,
        top: None,
    }
}

/// The downloads whose kept lyrics have a line with every word typed, as the phone finds them
/// offline.
fn kept_lyrics(app: &App, query: &str) -> Vec<LyricMatch> {
    let songs: Vec<Song> = {
        let mut store = app.downloads.lock().unwrap();
        store.catalog().entries.values().map(|e| e.song.clone()).collect()
    };
    let kept: Vec<(Song, Vec<music_core::models::StructuredLyrics>)> = songs
        .into_iter()
        .filter_map(|song| crate::lyrics_service::LyricsService::load(app, &song.id).map(|sets| (song, sets)))
        .collect();
    let language = music_core::lyrics::preferred_language();
    music_core::lyrics::kept_search::matches(
        query,
        kept.iter().map(|(song, sets)| (song, sets.as_slice())),
        5,
        language.as_deref(),
    )
    .into_iter()
    .map(|(song, line)| LyricMatch { song, line })
    .collect()
}

/// What the names in other languages mean, from the sonic service, kept for the next launch;
/// what was kept before when the service does not answer, said in the log.
async fn fetch_meanings(app: &Arc<App>) -> Meanings {
    match app.sonic.client(app).search_meanings().await {
        Ok(Some(meanings)) => {
            if let Ok(data) = serde_json::to_vec(&meanings) {
                let path = meanings_file(app);
                let temporary = path.with_extension("json.new");
                let _ = std::fs::write(&temporary, data).and_then(|_| std::fs::rename(&temporary, &path));
            }
            app.log(
                "search",
                &format!("meanings of {} names in other languages", meanings.len()),
            );
            meanings
        }
        Ok(None) => kept_meanings(app),
        Err(e) => {
            app.log("search", &format!("meanings not fetched, the kept ones used: {e}"));
            kept_meanings(app)
        }
    }
}

/// Every artist, album and song the server lists, kept lean: what a result shows and
/// plays, not every tag.
async fn all_listed(client: &SubsonicClient) -> Result<Listing, music_core::subsonic::ClientError> {
    let mut listing = Listing {
        built_at: SwiftDate::now(),
        ..Default::default()
    };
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
        listing.artists.extend(artists);
        listing.albums.extend(albums.into_iter().map(lean_album));
        listing.songs.extend(songs.into_iter().map(lean_song));
    }
    Ok(listing)
}

fn lean_song(song: Song) -> Song {
    Song {
        genres: None,
        moods: None,
        artists: None,
        album_artists: None,
        comment: None,
        created: None,
        played: None,
        ..song
    }
}

fn lean_album(album: Album) -> Album {
    Album {
        genres: None,
        moods: None,
        record_labels: None,
        created: None,
        played: None,
        ..album
    }
}

/// Every artist, album and song name, and every song's artist credit, which carries the
/// featured artists the artist list does not: what the vocabulary is built from.
fn names_in(listing: &Listing) -> Vec<String> {
    let mut names: Vec<String> = listing.artists.iter().map(|a| a.name.clone()).collect();
    names.extend(listing.albums.iter().map(|a| a.name.clone()));
    for s in &listing.songs {
        names.push(s.title.clone());
        if let Some(a) = &s.artist {
            names.push(a.clone());
        }
    }
    names
}

fn save(path: &std::path::Path, listing: &Listing) {
    if let Ok(data) = serde_json::to_vec(listing) {
        let temporary = path.with_extension("json.new");
        let _ = std::fs::write(&temporary, data).and_then(|_| std::fs::rename(&temporary, path));
    }
}
