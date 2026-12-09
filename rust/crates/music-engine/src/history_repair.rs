//! Plays that point at ids the server has since replaced. (Swift: `HistoryRepair`.)
//!
//! Navidrome gives an album a new id when it is imported again (moved between the two
//! libraries, retagged, its folder renamed), and a song a new id when its file moves. The
//! history keeps the ids from the moment of each play, so a chart or a Most Played row could
//! show an album as initials and open nothing.
//!
//! Runs at most once a day. Every song played is looked up by id, a hundred per request. A
//! song whose album has a new id takes that album's id and artwork. A song the server no
//! longer has is looked for by title and artist, and taken only when it is plainly the same
//! recording. Ones no search would find are linked by hand on the sonic server, and the rest
//! are named in the log, so they can be.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use music_core::cache::LibraryScope;
use music_core::models::Song;
use music_core::navidrome::NativeSong;
use music_core::search::RecordingMatch;
use music_core::settings::Value;

use crate::app::{App, Event};
use crate::context::Network;
use crate::history::{Link, Play};

/// A new key when the repair learns something, so the next build runs it at once rather
/// than a day after the last run: `.2` brought links made by hand, `.3` genres.
const RAN_KEY: &str = "history.relinkedAt.3";
/// Searches for songs that are gone, per run. A long history could hold hundreds.
const SEARCH_LIMIT: usize = 60;

static RUNNING: AtomicBool = AtomicBool::new(false);

struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

fn link_of(song: &Song) -> Link {
    Link {
        song_id: song.id.clone(),
        title: song.title.clone(),
        artist: song.artist.clone().unwrap_or_else(|| "Unknown Artist".into()),
        album: song.album.clone().unwrap_or_else(|| "Unknown Album".into()),
        album_id: Some(song.album_id.clone().unwrap_or_default()),
        artist_id: song.primary_artist_id().map(str::to_string),
        cover_art: song.cover_art.clone(),
    }
}

fn ran_recently(app: &App) -> bool {
    let Some(Value::Date(ran)) = app.settings.value(RAN_KEY) else {
        return false;
    };
    let ran: std::time::SystemTime = ran.into();
    std::time::SystemTime::now()
        .duration_since(ran)
        .map(|d| d.as_secs() < 86_400)
        .unwrap_or(true)
}

/// Once a day at most, with a network: the history's ids checked against the server's.
pub async fn run_if_due(app: &Arc<App>) {
    if ran_recently(app) || app.network() == Network::Offline {
        return;
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _running = Running;
    let history = app.history.clone();
    let _ = tokio::task::spawn_blocking(move || history.wait_loaded()).await;
    let plays: Vec<Play> = app.history.plays().clone();

    // The latest play of each song, for looking one up that is gone.
    let mut played: HashMap<String, Play> = HashMap::new();
    for play in &plays {
        let newer = played.get(&play.song_id).is_none_or(|p| play.at.0 >= p.at.0);
        if newer {
            played.insert(play.song_id.clone(), play.clone());
        }
    }
    if played.is_empty() {
        return;
    }
    let ids: Vec<String> = played.keys().cloned().collect();
    let current = match app.native.songs_by_ids(&ids).await {
        Ok(current) => current,
        Err(error) => {
            app.log("history", &format!("could not check ids: {}", error.message()));
            return;
        }
    };
    let alive: HashMap<String, NativeSong> = current
        .into_iter()
        .filter(|s| s.missing != Some(true))
        .map(|s| (s.id.clone(), s))
        .collect();

    // Retagged: a play keeps the genre its song had when it was played, so after the
    // library's genres were redone the stats still counted the old first tag.
    let genres: HashMap<String, String> = alive
        .iter()
        .filter_map(|(id, s)| s.main_genre().map(|g| (id.clone(), g)))
        .collect();
    let regenred = app.history.regenre(&genres);
    if regenred > 0 {
        app.log("history", &format!("gave {regenred} plays their song's current genre"));
    }

    // Moved: the song is there, and some of its plays name another album id or none.
    // Every play, not the latest: an album's latest plays can have the new id and every
    // one before them the old one.
    let mut moved_albums: HashMap<String, HashSet<String>> = HashMap::new();
    for play in &plays {
        let Some(album_id) = alive.get(&play.song_id).and_then(|s| s.album_id.clone()) else {
            continue;
        };
        if play.album_id.as_deref() != Some(album_id.as_str()) {
            moved_albums.entry(album_id).or_default().insert(play.song_id.clone());
        }
    }
    let client = app.client.read().unwrap().clone_for_tasks();
    let mut links: HashMap<String, Link> = HashMap::new();
    for (album_id, ids) in &moved_albums {
        let Ok(detail) = client.album_detail(album_id).await else {
            continue;
        };
        for song in detail.songs() {
            if ids.contains(&song.id) {
                links.insert(song.id.clone(), link_of(&song));
            }
        }
    }

    // Gone: the same recording under a new id, if the server has it. A link made by hand
    // comes first; it costs no search.
    let mut gone: Vec<&Play> = played.values().filter(|p| !alive.contains_key(&p.song_id)).collect();
    gone.sort_by(|a, b| b.at.0.partial_cmp(&a.at.0).unwrap_or(std::cmp::Ordering::Equal));
    let by_hand: HashMap<String, String> = if gone.is_empty() {
        HashMap::new()
    } else {
        app.sonic.client(app).history_links().await.unwrap_or_default()
    };
    let (mut found, mut found_by_hand, mut searched) = (0usize, 0usize, 0usize);
    let mut not_found: Vec<&Play> = Vec::new();
    for play in &gone {
        if let Some(id) = by_hand.get(&play.song_id) {
            if let Ok(song) = client.song(id).await {
                links.insert(play.song_id.clone(), link_of(&song));
                found += 1;
                found_by_hand += 1;
                continue;
            }
        }
        if searched >= SEARCH_LIMIT {
            continue;
        }
        searched += 1;
        // A search that fails is not an answer: the song is looked for again next time.
        let Ok(result) = client
            .search_in(&format!("{} {}", play.title, play.artist), 0, 0, 20, &LibraryScope::All)
            .await
        else {
            continue;
        };
        let candidates = result.song.unwrap_or_default();
        match RecordingMatch::song(&play.title, &play.artist, &play.album, &candidates) {
            Some(matched) => {
                links.insert(play.song_id.clone(), link_of(&matched));
                found += 1;
            }
            None => not_found.push(play),
        }
    }
    let unchecked = gone.len().saturating_sub(found + not_found.len());

    let changed = app.history.relink(&links);
    app.settings
        .set(RAN_KEY, Value::Date(std::time::SystemTime::now().into()));
    if changed > 0 || regenred > 0 {
        app.emit(Event::HistoryRelinked);
    }
    if changed == 0 && not_found.is_empty() && unchecked == 0 {
        return;
    }
    let mut line = format!(
        "re-linked {changed} plays to new ids ({} albums moved, {found} songs found again",
        moved_albums.len()
    );
    if found_by_hand > 0 {
        line.push_str(&format!(", {found_by_hand} linked by hand"));
    }
    line.push(')');
    if !not_found.is_empty() {
        line.push_str(&format!("; {} songs no longer on the server", not_found.len()));
    }
    if unchecked > 0 {
        line.push_str(&format!("; {unchecked} more to look for next time"));
    }
    app.log("history", &line);
    // By name, so each can be linked by hand on the server.
    for play in not_found.iter().take(30) {
        app.log(
            "history",
            &format!(
                "not on the server: \u{201c}{}\u{201d} by {}, on {} ({})",
                play.title, play.artist, play.album, play.song_id
            ),
        );
    }
}
