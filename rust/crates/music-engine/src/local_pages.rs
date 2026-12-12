//! The pages of the library as the terminal draws them -- every page the window shows,
//! from the same models and the same calls. (Swift: `LocalPages`.) Named by route; a list
//! is remembered under its key, so an action can name it by id.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Value, json};

use music_core::facets::LibraryFacets;
use music_core::models::{Album, AlbumSort, Artist, Playlist, Song};

use crate::app::App;
use crate::local::{Route, action, action_asked, action_confirmed, duration};
use crate::search_service::SearchService;

use super::local_play;

mod downloads;
mod home;
mod items;
mod library;
mod mixes;
mod search;
use downloads::*;
pub use home::*;
use items::*;
use library::*;
use mixes::*;
use search::*;

/// How many a page lists at once (Swift: `pageSize`).
const PAGE_SIZE: i64 = 200;

/// The page as Swift writes it: route, title, then whatever the page adds.
fn page(route: &str, title: &str) -> Value {
    json!({ "route": route, "title": title })
}

fn empty(page: Value, text: &str) -> Value {
    let mut object = page.as_object().cloned().unwrap_or_default();
    object.insert("empty".into(), json!(text));
    Value::Object(object)
}

fn set(page: &mut Value, key: &str, value: Value) {
    page.as_object_mut().unwrap().insert(key.into(), value);
}

fn joined(parts: &[Option<String>]) -> String {
    parts
        .iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Swift's `.capitalized`: each word's first letter up, the rest down.
fn capitalized(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A song's row: what it plays from, remembered under `key`, the marks it wears.
fn song_rows(
    app: &Arc<App>,
    songs: &[Song],
    key: &str,
    numbered: bool,
    shows_album: bool,
    shows_artist: bool,
) -> Vec<Value> {
    local_play::remember(songs.to_vec(), key);
    let playing = app
        .engine()
        .and_then(|engine| engine.snapshot().current.map(|song| song.id));
    songs
        .iter()
        .enumerate()
        .map(|(index, song)| {
            let mut marks = Vec::new();
            if app.user_state.is_starred_id(&song.id, song.starred.is_some()) {
                marks.push(json!("favourite"));
            }
            if app.downloads_center.is_downloaded_id(app, &song.id) {
                marks.push(json!("downloaded"));
            }
            if playing.as_deref() == Some(song.id.as_str()) {
                marks.push(json!("playing"));
            }
            let subtitle = joined(&[
                if shows_artist { song.artist.clone() } else { None },
                if shows_album { song.album.clone() } else { None },
            ]);
            let title = if numbered {
                format!(
                    "{}  {}",
                    song.track.map(|t| t.to_string()).unwrap_or_else(|| "·".into()),
                    song.title
                )
            } else {
                song.title.clone()
            };
            json!({
                "title": title,
                "subtitle": if subtitle.is_empty() { Value::Null } else { json!(subtitle) },
                "detail": duration(song.duration).map(|d| json!(d)).unwrap_or(Value::Null),
                "art": song.cover_art.clone().unwrap_or_default(),
                "do": action("Play", "playList", json!({ "list": key, "index": index })),
                "item": { "kind": "song", "id": song.id, "title": song.title, "artist": song.artist,
                          "artistID": song.artist_id, "albumID": song.album_id, "art": song.cover_art },
                "list": key,
                "index": index,
                "marks": if marks.is_empty() { Value::Null } else { json!(marks) },
            })
        })
        .collect()
}

fn album_row(app: &Arc<App>, album: &Album) -> Value {
    let mut marks = Vec::new();
    if app.user_state.is_starred_id(&album.id, album.starred.is_some()) {
        marks.push(json!("favourite"));
    }
    let subtitle = joined(&[
        album.artist.clone(),
        album.year.filter(|year| *year > 0).map(|year| year.to_string()),
    ]);
    json!({
        "title": album.name,
        "subtitle": if subtitle.is_empty() { Value::Null } else { json!(subtitle) },
        "art": album.cover_art.clone().unwrap_or_default(),
        "open": Route::of(&["album", &album.id], &[]).text(),
        "item": { "kind": "album", "id": album.id, "title": album.name, "artist": album.artist,
                  "artistID": album.artist_id, "albumID": album.id, "art": album.cover_art },
        "marks": if marks.is_empty() { Value::Null } else { json!(marks) },
    })
}

fn artist_row(app: &Arc<App>, artist: &Artist) -> Value {
    let marks = if app.user_state.is_starred_id(&artist.id, artist.starred.is_some()) {
        json!(["favourite"])
    } else {
        Value::Null
    };
    let subtitle = artist.album_count.map(|count| {
        if count == 1 {
            "1 album".to_string()
        } else {
            format!("{count} albums")
        }
    });
    json!({
        "title": artist.name,
        "subtitle": subtitle,
        "art": artist.cover_art.clone().unwrap_or_default(),
        "open": Route::of(&["artist", &artist.id], &[]).text(),
        "item": { "kind": "artist", "id": artist.id, "title": artist.name, "artistID": artist.id, "art": artist.cover_art },
        "marks": marks,
    })
}

fn playlist_row(playlist: &Playlist, pinned: bool) -> Value {
    let mut row = json!({
        "title": playlist.name,
        "open": Route::of(&["playlist", &playlist.id], &[]).text(),
        "item": { "kind": "playlist", "id": playlist.id, "title": playlist.name },
    });
    if pinned {
        row["marks"] = json!(["pinned"]);
    }
    row
}

/// Which library, on a server with more than one. (Swift: `scopeActions`.)
pub(crate) fn scope_actions(app: &Arc<App>) -> Vec<Value> {
    let folders = app.scope.folders();
    if !app.scope.is_switchable() {
        return Vec::new();
    }
    let scope = app.scope.scope();
    let name = match &scope {
        music_core::cache::LibraryScope::All => "Both Libraries".to_string(),
        music_core::cache::LibraryScope::Folder { name, .. } => name.clone(),
    };
    let mut choices = vec![json!({ "label": "Both Libraries", "value": -1 })];
    choices.extend(
        folders
            .iter()
            .map(|folder| json!({ "label": folder.name, "value": folder.id })),
    );
    vec![action_asked(
        &format!("Library: {name}"),
        "scope",
        json!({ "choices": choices }),
        "choice",
        "Library",
    )]
}

/// The page for a route the requests screens do not know. (Swift: `LocalPages.page`.)
/// None for a route no page answers, so the server's 404 stands.
pub async fn page_for(app: &Arc<App>, route_text: &str) -> Option<Value> {
    let route = Route::new(route_text);
    match route.head() {
        "library" => Some(library(app).await),
        "albums" => Some(albums(app, &route).await),
        "artists" => Some(artists(app, route.query("filter")).await),
        "playlists" => Some(playlists(app).await),
        "genres" => Some(genres(app).await),
        "genre" => Some(genre(app, route.part(1).unwrap_or("")).await),
        "favourites" | "favorites" => Some(favourites(app).await),
        "tracks" => Some(tracks(app, route.query("offset").and_then(|v| v.parse().ok()).unwrap_or(0)).await),
        "folders" => Some(folders(app).await),
        "folder" => Some(folder(app, route.part(1).unwrap_or("")).await),
        "facet" => Some(facet(app, &route).await),
        "search" => Some(search(app, route.query("q").unwrap_or("")).await),
        "downloads" => Some(downloads(app, route.query("filter"))),
        "download" => Some(download(app, route.part(1).unwrap_or(""))),
        "similar" | "related" => Some(similar(app, route.part(1).unwrap_or("")).await),
        "mixes" => Some(mixes(app).await),
        "mix" => Some(mix(app, route.part(1).unwrap_or("")).await),
        "home" => Some(home(app, route.query("refresh") == Some("1")).await),
        "stations" => Some(stations(app).await),
        "album" => Some(album(app, route.part(1).unwrap_or("")).await),
        "artist" => Some(artist(app, route.part(1).unwrap_or(""), route.query("songs") == Some("all")).await),
        "playlist" => Some(playlist(app, route.part(1).unwrap_or("")).await),
        // The pages beyond the library (Swift: `LocalMorePages`).
        _ => crate::local_more::page_for(app, route_text).await,
    }
}
