//! What a page's button or a menu's entry does, by its `do`: the playback surface the
//! requests route does not cover (Swift: `LocalActions`). The same calls the window's
//! buttons and menus make -- play, the queue, favourites, downloads, playlists, the home
//! shelf -- so the terminal's presses land exactly where the desktop's do.
//!
//! `local::perform` stays the requests route; the server tries it first and falls through
//! to this for the rest. The flat action shape (`{"label", "do", ...args}`) is
//! `crate::local`'s, shared so the two can never drift.

use std::sync::{Arc, Mutex, OnceLock};

use music_core::download_catalog::DownloadQuality;
use music_core::models::{Playlist, Song};
use music_core::subsonic::StarKind;
use rand::Rng;
use serde_json::{Value, json};

use crate::app::App;
use crate::local::{done, done_open, failed};
use crate::stations::Station;

/// The songs each list on a page showed, by its key, and every song a page has shown,
/// by id -- what an action naming a song or a list reads (Swift: `LocalAPI`'s `lists`
/// and `known`). The newest hundred lists are kept; the known songs are rebuilt from
/// them past twenty thousand.
#[derive(Default)]
struct Shown {
    lists: Vec<(String, Vec<Song>)>,
    known: std::collections::HashMap<String, Song>,
}

fn shown() -> &'static Mutex<Shown> {
    static SHOWN: OnceLock<Mutex<Shown>> = OnceLock::new();
    SHOWN.get_or_init(Default::default)
}

/// Remembers what a page showed as `key`, replacing what it showed before.
pub fn remember(songs: Vec<Song>, key: &str) {
    let mut shown = shown().lock().unwrap();
    match shown.lists.iter_mut().find(|(kept, _)| kept == key) {
        Some((_, list)) => *list = songs.clone(),
        None => shown.lists.push((key.to_string(), songs.clone())),
    }
    for song in &songs {
        shown.known.insert(song.id.clone(), song.clone());
    }
    while shown.lists.len() > 100 {
        shown.lists.remove(0);
    }
    if shown.known.len() > 20_000 {
        let all: Vec<Song> = shown.lists.iter().flat_map(|(_, songs)| songs.clone()).collect();
        shown.known = all.into_iter().map(|song| (song.id.clone(), song)).collect();
    }
}

/// What a page showed as `key`, if it still is remembered.
pub fn remembered(key: &str) -> Option<Vec<Song>> {
    shown()
        .lock()
        .unwrap()
        .lists
        .iter()
        .find(|(kept, _)| kept == key)
        .map(|(_, songs)| songs.clone())
}

/// Songs by id: those pages have shown, then the queue, then the server for the rest.
pub async fn songs(app: &Arc<App>, ids: &[String]) -> Vec<Song> {
    let mut found: Vec<Song> = Vec::new();
    for id in ids {
        let known = shown().lock().unwrap().known.get(id).cloned();
        if let Some(song) = known {
            found.push(song);
            continue;
        }
        let wanted = id.clone();
        let in_queue = app
            .engine_ask(move |e| {
                e.playback
                    .queue()
                    .tracks
                    .iter()
                    .find(|track| track.id == wanted)
                    .cloned()
            })
            .await
            .flatten();
        if let Some(song) = in_queue {
            shown().lock().unwrap().known.insert(id.clone(), song.clone());
            found.push(song);
            continue;
        }
        if let Ok(song) = app.client.read().unwrap().clone_for_tasks().song(id).await {
            shown().lock().unwrap().known.insert(id.clone(), song.clone());
            found.push(song);
        }
    }
    found
}

/// The songs an action names: the remembered list when it gives one, else by id.
async fn asked_songs(app: &Arc<App>, ask: &Value) -> Vec<Song> {
    if let Some(list) = ask["list"].as_str() {
        if let Some(remembered) = remembered(list) {
            return remembered;
        }
    }
    let ids: Vec<String> = string_list(ask["songs"].as_array());
    songs(app, &ids).await
}

fn string_list(values: Option<&Vec<Value>>) -> Vec<String> {
    values
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn int(ask: &Value, key: &str) -> Option<usize> {
    ask[key].as_i64().and_then(|value| usize::try_from(value).ok())
}

fn flag(ask: &Value, key: &str) -> bool {
    ask[key].as_bool().unwrap_or(false)
}

fn text(ask: &Value) -> Option<&str> {
    ask["text"].as_str().map(str::trim).filter(|text| !text.is_empty())
}

/// What the player says it is playing from, for a list a page showed (Swift:
/// `sourceName`): the page's own title when it has one, else the list's kind.
fn source_name(list: &str) -> String {
    let head = list.split('/').next().unwrap_or("library");
    match head {
        "favourites" => "Favourites".into(),
        "search" => "Search".into(),
        "downloads" => "Downloads".into(),
        "tracks" => "Tracks".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Library".into(),
            }
        }
    }
}

/// Play, Play Next, Up Next or the end of the queue, as `ask["where"]` says.
async fn place(app: &Arc<App>, songs: Vec<Song>, ask: &Value, source: String) -> Value {
    match ask["where"].as_str() {
        Some("next") => {
            app.engine_send(move |e| e.playback.play_next(songs));
            done("Playing next")
        }
        Some("upNext") => {
            app.engine_send(move |e| e.playback.add_to_up_next(songs));
            done("Added to Up Next")
        }
        Some("end") => {
            app.engine_send(move |e| e.playback.append(songs));
            done("Added to the queue")
        }
        _ => {
            let shuffled = flag(ask, "shuffled");
            app.engine_send(move |e| e.playback.play_songs(songs, 0, &source, shuffled, 0.0, None));
            json!({ "ok": true })
        }
    }
}

/// One action, as a page or a menu gave it. `None` for a name this surface does not
/// know -- the requests route answers those.
pub async fn perform(app: &Arc<App>, ask: &Value) -> Option<Value> {
    let name = ask["do"].as_str()?;
    match name {
        "none" => Some(json!({ "ok": true })),
        "open" => Some(json!({ "ok": true, "open": ask["route"].as_str().unwrap_or("home") })),
        "window" => {
            if let Some(hook) = OPEN_WINDOW.get().and_then(|hook| hook.lock().unwrap().clone()) {
                hook(ask["route"].as_str().map(str::to_string));
            }
            Some(done("Opened the window"))
        }

        // MARK: Playing
        "playList" => {
            let list = ask["list"].as_str().unwrap_or("");
            let all = remembered(list);
            let all = match all {
                Some(all) if !all.is_empty() => all,
                _ => return Some(failed("That list is gone: open the page again")),
            };
            let index = int(ask, "index").unwrap_or(0).clamp(0, all.len() - 1);
            let shuffled = flag(ask, "shuffled");
            let source = ask["source"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| source_name(list));
            if flag(ask, "only") {
                let song = all[index].clone();
                app.engine_send(move |e| e.playback.play_songs(vec![song], 0, &source, false, 0.0, None));
            } else {
                let index = if shuffled { 0 } else { index };
                app.engine_send(move |e| e.playback.play_songs(all, index, &source, shuffled, 0.0, None));
            }
            Some(json!({ "ok": true }))
        }
        "playSongs" => {
            let found = asked_songs(app, ask).await;
            if found.is_empty() {
                return Some(failed("No songs to play"));
            }
            let index = int(ask, "index").unwrap_or(0).min(found.len() - 1);
            let source = ask["source"].as_str().unwrap_or("Terminal").to_string();
            let shuffled = flag(ask, "shuffled");
            app.engine_send(move |e| e.playback.play_songs(found, index, &source, shuffled, 0.0, None));
            Some(json!({ "ok": true }))
        }
        "playNext" => {
            let found = asked_songs(app, ask).await;
            if found.is_empty() {
                return Some(failed("No songs"));
            }
            let said = if found.len() == 1 {
                "Playing next".to_string()
            } else {
                format!("{} songs playing next", found.len())
            };
            app.engine_send(move |e| e.playback.play_next(found));
            Some(done(&said))
        }
        "addToUpNext" => {
            let found = asked_songs(app, ask).await;
            if found.is_empty() {
                return Some(failed("No songs"));
            }
            app.engine_send(move |e| e.playback.add_to_up_next(found));
            Some(done("Added to Up Next"))
        }
        "append" => {
            let found = asked_songs(app, ask).await;
            if found.is_empty() {
                return Some(failed("No songs"));
            }
            let said = if found.len() == 1 {
                "Added to the queue".to_string()
            } else {
                format!("{} songs added to the queue", found.len())
            };
            app.engine_send(move |e| e.playback.append(found));
            Some(done(&said))
        }
        "playAlbum" | "albumTo" => {
            let id = match ask["album"].as_str() {
                Some(id) => id,
                None => return Some(failed("Couldn't load the album")),
            };
            let detail = match app.client.read().unwrap().clone_for_tasks().album_detail(id).await {
                Ok(detail) => detail,
                Err(_) => return Some(failed("Couldn't load the album")),
            };
            let songs = detail.song.clone().unwrap_or_default();
            if songs.is_empty() {
                return Some(failed("Couldn't load the album"));
            }
            remember(songs.clone(), &format!("album/{id}"));
            Some(place(app, songs, ask, detail.name.clone()).await)
        }
        "playPlaylist" | "playlistTo" => {
            let id = match ask["playlist"].as_str() {
                Some(id) => id,
                None => return Some(failed("Couldn't load the playlist")),
            };
            let detail = match app.client.read().unwrap().clone_for_tasks().playlist_detail(id).await {
                Ok(detail) => detail,
                Err(_) => return Some(failed("Couldn't load the playlist")),
            };
            let entries = detail.entry.unwrap_or_default();
            if entries.is_empty() {
                return Some(failed("Couldn't load the playlist"));
            }
            remember(entries.clone(), &format!("playlist/{id}"));
            Some(place(app, entries, ask, detail.name.clone()).await)
        }
        "station" => {
            let station: Station = match serde_json::from_value(ask["station"].clone()) {
                Ok(station) => station,
                Err(_) => return Some(failed("No such station")),
            };
            let title = station.title();
            crate::station_service::StationService::play(app, station);
            Some(done(&format!("Starting {title}")))
        }
        "radio" => {
            let id = ask["song"].as_str().unwrap_or("");
            let song = songs(app, &[id.to_string()]).await.into_iter().next();
            let song = match song {
                Some(song) => song,
                None => return Some(failed("No song")),
            };
            let title = format!("{} Radio", song.title);
            let scope = app.library_scope();
            let mix = crate::station_service::mix(app, &song, &scope, 50).await;
            start_radio(app, &title, mix, Some(Station::radio(vec![song.id.clone()], &title)));
            Some(done(&format!("Starting {title}")))
        }
        "artistRadio" => {
            let id = match ask["artist"].as_str() {
                Some(id) => id,
                None => return Some(failed("No artist")),
            };
            let artist = match ask["name"].as_str() {
                Some(name) => name.to_string(),
                None => app
                    .client
                    .read()
                    .unwrap()
                    .clone_for_tasks()
                    .artist_detail(id)
                    .await
                    .ok()
                    .map(|d| d.name)
                    .unwrap_or_else(|| "Artist".into()),
            };
            let scope = app.library_scope();
            let mix = crate::station_service::artist_radio(app, id, &scope, 50).await;
            start_radio(
                app,
                &format!("{artist} Radio"),
                mix,
                Some(Station::artist_mix(vec![id.to_string()], vec![artist.clone()])),
            );
            Some(done(&format!("Starting {artist} Radio")))
        }
        "albumRadio" => {
            let id = match ask["album"].as_str() {
                Some(id) => id,
                None => return Some(failed("Couldn't load the album")),
            };
            let detail = match app.client.read().unwrap().clone_for_tasks().album_detail(id).await {
                Ok(detail) => detail,
                Err(_) => return Some(failed("Couldn't load the album")),
            };
            let songs = detail.song.clone().unwrap_or_default();
            let title = format!("{} Radio", detail.name);
            if songs.is_empty() {
                // Swift: AlbumPage.startRadio returns without a seed; the message stands.
                return Some(done(&format!("Starting {title}")));
            }
            let seed = songs[rand::rng().random_range(0..songs.len())].clone();
            let scope = app.library_scope();
            let mix = crate::station_service::mix(app, &seed, &scope, 50).await;
            let seeds: Vec<String> = songs.iter().map(|song| song.id.clone()).collect();
            start_radio(app, &title, mix, Some(Station::radio(seeds, &title)));
            Some(done(&format!("Starting {title}")))
        }
        "listRadio" => {
            let found = asked_songs(app, ask).await;
            if found.is_empty() {
                return Some(failed("No songs"));
            }
            let title = format!("{} Radio", ask["name"].as_str().unwrap_or("Playlist"));
            let seed = found[rand::rng().random_range(0..found.len())].clone();
            let scope = app.library_scope();
            let mix = crate::station_service::mix(app, &seed, &scope, 50).await;
            let seeds: Vec<String> = found.iter().take(5).map(|song| song.id.clone()).collect();
            start_radio(app, &title, mix, Some(Station::radio(seeds, &title)));
            Some(done(&format!("Starting {title}")))
        }

        // MARK: The queue
        "queueJump" => {
            let index = int(ask, "index").unwrap_or(usize::MAX);
            let in_queue = app
                .engine_ask(move |e| e.playback.queue().order.len())
                .await
                .unwrap_or(0);
            if index >= in_queue {
                return Some(failed("Not in the queue"));
            }
            app.engine_send(move |e| e.playback.jump(index));
            Some(json!({ "ok": true }))
        }
        "queueMove" => {
            let from = int(ask, "from").unwrap_or(usize::MAX);
            let to = ask["to"].as_i64().unwrap_or(-1);
            let count = app
                .engine_ask(move |e| e.playback.queue().order.len())
                .await
                .unwrap_or(0);
            if from >= count || to < 0 {
                return Some(failed("Not in the queue"));
            }
            let to = (to as usize).min(count);
            app.engine_send(move |e| e.playback.move_in_queue(from, to));
            Some(json!({ "ok": true }))
        }
        "queueToEnd" => {
            let from = int(ask, "from").unwrap_or(usize::MAX);
            let count = app
                .engine_ask(move |e| e.playback.queue().order.len())
                .await
                .unwrap_or(0);
            if from >= count {
                return Some(failed("Not in the queue"));
            }
            app.engine_send(move |e| e.playback.move_to_end(from));
            Some(json!({ "ok": true }))
        }
        "queueRemove" => {
            let index = int(ask, "index").unwrap_or(usize::MAX);
            let count = app
                .engine_ask(move |e| e.playback.queue().order.len())
                .await
                .unwrap_or(0);
            if index >= count {
                return Some(failed("Not in the queue"));
            }
            app.engine_send(move |e| e.playback.remove_from_queue(index));
            Some(json!({ "ok": true }))
        }

        // MARK: Favourites
        "favourite" => {
            let id = match ask["id"].as_str() {
                Some(id) => id,
                None => return Some(failed("Nothing to favourite")),
            };
            let kind = match ask["kind"].as_str() {
                Some("album") => StarKind::Album,
                Some("artist") => StarKind::Artist,
                _ => StarKind::Song,
            };
            let on = ask["on"].as_bool();
            let starred = app.user_state.is_starred_id(id, !on.unwrap_or(true));
            let wanted = on.unwrap_or(!starred);
            if wanted != starred {
                crate::user_state::UserStateStore::toggle_star_id(app, id, kind, starred);
            }
            Some(done(if wanted { "Favourite" } else { "Removed from Favourites" }))
        }

        // MARK: Downloads
        "download" => {
            let found = asked_songs(app, ask).await;
            crate::downloads::DownloadCenter::download(app, &found, None, DownloadQuality::Original);
            let said = if found.len() == 1 {
                "Downloading".to_string()
            } else {
                format!("Downloading {} songs", found.len())
            };
            Some(done(&said))
        }
        "downloadSongs" | "downloadList" => {
            let found = asked_songs(app, ask).await;
            if found.is_empty() {
                return Some(failed("No songs"));
            }
            let group = match (ask["group"].as_str(), ask["name"].as_str()) {
                (Some(group), Some(name)) => Some((group, name)),
                _ => None,
            };
            crate::downloads::DownloadCenter::download(app, &found, group, DownloadQuality::Original);
            Some(done(&format!("Downloading {} songs", found.len())))
        }
        "downloadAlbum" => {
            let id = match ask["album"].as_str() {
                Some(id) => id,
                None => return Some(failed("Couldn't load the album")),
            };
            let detail = match app.client.read().unwrap().clone_for_tasks().album_detail(id).await {
                Ok(detail) => detail,
                Err(_) => return Some(failed("Couldn't load the album")),
            };
            let songs = detail.song.clone().unwrap_or_default();
            crate::downloads::DownloadCenter::download(
                app,
                &songs,
                Some((id, &detail.name)),
                DownloadQuality::Original,
            );
            Some(done(&format!("Downloading {}", detail.name)))
        }
        "downloadPlaylist" => {
            let id = match ask["playlist"].as_str() {
                Some(id) => id,
                None => return Some(failed("Couldn't load the playlist")),
            };
            let detail = match app.client.read().unwrap().clone_for_tasks().playlist_detail(id).await {
                Ok(detail) => detail,
                Err(_) => return Some(failed("Couldn't load the playlist")),
            };
            let entries = detail.entry.unwrap_or_default();
            crate::downloads::DownloadCenter::download(
                app,
                &entries,
                Some((&format!("playlist-{id}"), &detail.name)),
                DownloadQuality::Original,
            );
            Some(done(&format!("Downloading {}", detail.name)))
        }
        "removeDownload" => {
            let ids = string_list(ask["songs"].as_array());
            crate::downloads::DownloadCenter::remove(app, &ids);
            Some(done("Removed the download"))
        }
        "removeDownloadGroup" => {
            let group = match ask["group"].as_str() {
                Some(group) => group,
                None => return Some(failed("No download")),
            };
            crate::downloads::DownloadCenter::remove_group(app, group, None);
            Some(done("Removed the download"))
        }
        "removeDownloadFolder" => {
            let id = match ask["id"].as_str() {
                Some(id) => id,
                None => return Some(failed("No such download")),
            };
            let folders = app.folders();
            let folder = folders
                .albums
                .iter()
                .chain(folders.playlists.iter())
                .find(|folder| folder.id == id);
            let folder = match folder {
                Some(folder) => folder,
                None => return Some(failed("No such download")),
            };
            let ids: Vec<String> = folder
                .songs
                .iter()
                .chain(folder.waiting.iter())
                .map(|song| song.id.clone())
                .collect();
            crate::downloads::DownloadCenter::remove_folder(app, &folder.key, &ids);
            Some(done(&format!("Removed {}", folder.name)))
        }
        "removeAllDownloads" => {
            crate::downloads::DownloadCenter::remove_all(app);
            Some(done("Removed every download"))
        }
        "playDownloads" | "shuffleDownloads" => {
            let all = app.folders().songs.clone();
            if all.is_empty() {
                return Some(failed("Nothing downloaded"));
            }
            let shuffled = name == "shuffleDownloads";
            app.engine_send(move |e| e.playback.play_songs(all, 0, "Downloads", shuffled, 0.0, None));
            Some(json!({ "ok": true }))
        }

        // MARK: Playlists
        "addToPlaylist" => {
            let found = asked_songs(app, ask).await;
            let id = ask["value"].as_str().or_else(|| ask["playlist"].as_str())?;
            let chosen: Vec<Playlist> = app
                .playlist_store
                .playlists()
                .into_iter()
                .filter(|playlist| playlist.id == id)
                .collect();
            if chosen.is_empty() {
                return Some(failed("No such playlist"));
            }
            app.playlist_store.add(app, &found, &chosen).await;
            Some(done(&format!("Added to {}", chosen[0].name)))
        }
        "newPlaylist" => {
            let name = match text(ask) {
                Some(name) => name,
                None => return Some(failed("A playlist needs a name")),
            };
            let found = asked_songs(app, ask).await;
            match app.playlist_store.create(app, name, &found).await {
                Some(made) => Some(done_open(
                    &format!("Made {}", made.name),
                    &format!("playlist/{}", made.id),
                )),
                None => Some(failed("Couldn't make the playlist")),
            }
        }
        "renamePlaylist" | "describePlaylist" => {
            let id = ask["id"].as_str()?;
            let playlist = match app
                .playlist_store
                .playlists()
                .into_iter()
                .find(|playlist| playlist.id == id)
            {
                Some(playlist) => playlist,
                None => return Some(failed("No such playlist")),
            };
            if name == "renamePlaylist" {
                let new_name = match text(ask) {
                    Some(new_name) => new_name,
                    None => return Some(failed("A playlist needs a name")),
                };
                app.playlist_store
                    .rename(app, &playlist, new_name, playlist.comment.as_deref())
                    .await;
            } else {
                app.playlist_store
                    .rename(app, &playlist, &playlist.name, text(ask))
                    .await;
            }
            Some(done("Saved"))
        }
        "deletePlaylist" => {
            let id = ask["id"].as_str()?;
            let playlist = match app
                .playlist_store
                .playlists()
                .into_iter()
                .find(|playlist| playlist.id == id)
            {
                Some(playlist) => playlist,
                None => return Some(failed("No such playlist")),
            };
            app.playlist_store.delete(app, &playlist).await;
            Some(done_open(&format!("Deleted {}", playlist.name), "playlists"))
        }
        "pinPlaylist" => {
            let id = ask["id"].as_str()?;
            let playlist = match app
                .playlist_store
                .playlists()
                .into_iter()
                .find(|playlist| playlist.id == id)
            {
                Some(playlist) => playlist,
                None => return Some(failed("No such playlist")),
            };
            let wanted = ask["on"].as_bool().unwrap_or(true);
            if wanted != app.is_pinned(&playlist) {
                app.toggle_pin(&playlist);
            }
            Some(json!({ "ok": true }))
        }
        "removeFromPlaylist" => {
            let id = match ask["playlist"].as_str() {
                Some(id) => id,
                None => return Some(failed("Open the playlist again")),
            };
            let index = match int(ask, "index") {
                Some(index) => index,
                None => return Some(failed("Open the playlist again")),
            };
            let all = remembered(&format!("playlist/{id}"));
            let song = match all.and_then(|all| all.get(index).cloned()) {
                Some(song) => song,
                None => return Some(failed("Open the playlist again")),
            };
            if app.playlist_store.remove(app, &song, index, id).await {
                Some(done("Removed"))
            } else {
                Some(failed("Couldn't remove it"))
            }
        }
        "movePlaylistSong" => {
            let id = match ask["playlist"].as_str() {
                Some(id) => id,
                None => return Some(failed("Open the playlist again")),
            };
            let from = match int(ask, "from") {
                Some(from) => from,
                None => return Some(failed("Open the playlist again")),
            };
            let mut to = match ask["to"].as_i64() {
                Some(to) => to,
                None => return Some(failed("Open the playlist again")),
            };
            let all = remembered(&format!("playlist/{id}"));
            let all = match all {
                Some(all) if from < all.len() => all,
                _ => return Some(failed("Open the playlist again")),
            };
            if to < 0 || (to as usize) >= all.len() {
                to = (all.len() - 1) as i64;
            }
            if to as usize == from {
                return Some(json!({ "ok": true }));
            }
            // As the window's drag: before the song now at the place it goes to, or at
            // the end.
            let anchor_index = if to > from as i64 { to + 1 } else { to };
            let anchor = all
                .get(anchor_index as usize)
                .map(|song| (song.clone(), anchor_index as usize));
            app.playlist_store
                .move_song(
                    app,
                    &all[from],
                    from,
                    anchor.as_ref().map(|(song, index)| (song, *index)),
                    id,
                )
                .await;
            Some(json!({ "ok": true }))
        }
        "refreshPlaylists" => {
            app.playlist_store.load(app).await;
            Some(json!({ "ok": true }))
        }

        // MARK: Home and the library
        "refreshHome" => Some(json!({ "ok": true, "open": "home?refresh=1" })),
        "moreMixes" => {
            crate::daily_mixes::DailyMixes::load_more(app, app.scope.mix_scope());
            Some(done("Building more…"))
        }
        "extendMix" => {
            let id = match ask["id"].as_str() {
                Some(id) => id,
                None => return Some(failed("No mix")),
            };
            crate::daily_mixes::DailyMixes::extend(app, id, app.scope.mix_scope());
            Some(done("Adding more…"))
        }
        "mixesFrom" => {
            let value = ask["value"].as_i64().unwrap_or(-1);
            app.settings.set(
                music_core::cache::MIXES_KEY,
                music_core::settings::Value::Integer(value.into()),
            );
            crate::daily_mixes::DailyMixes::load(app, app.scope.mix_scope());
            Some(json!({ "ok": true }))
        }
        "scope" => {
            let key = ask["value"].as_str().unwrap_or("");
            let option = app.scope.options().into_iter().find(|option| option.cache_key() == key);
            let option = match option {
                Some(option) => option,
                None => return Some(failed("No such library")),
            };
            app.scope.set_scope(&option);
            Some(done(&format!("Library: {}", option.short_name())))
        }
        "filterArtists" => Some(json!({ "ok": true, "open": filter_route("artists", text(ask)) })),
        "filterDownloads" => Some(json!({ "ok": true, "open": filter_route("downloads", text(ask)) })),
        "clearRecentSearches" => {
            crate::search_service::SearchService::clear_recent(app);
            Some(json!({ "ok": true }))
        }
        "getRelease" => {
            let id = ask["id"].as_str().unwrap_or("");
            let item = app.radar.items().into_iter().find(|item| item.id == id);
            let Some(item) = item else {
                return Some(failed("No such release"));
            };
            if crate::discovery::ReleaseRadar::request(&app.radar, app, &item).await {
                Some(done(&format!("Requested {}", item.title)))
            } else {
                Some(failed("Couldn't ask for it"))
            }
        }
        "playlistCover" => {
            let id = ask["id"].as_str().unwrap_or("");
            if id.is_empty() {
                return Some(failed("No such playlist"));
            }
            if flag(ask, "remove") {
                if let Some(hook) = PLAYLIST_COVER.get().and_then(|hook| hook.lock().unwrap().clone()) {
                    hook(id, None);
                }
                return Some(done("Removed the cover"));
            }
            let Some(path) = text(ask) else {
                return Some(failed("Couldn't read that file"));
            };
            let path = if let Some(rest) = path.strip_prefix("~/") {
                format!("{}/{}", std::env::var("HOME").unwrap_or_default(), rest)
            } else {
                path.to_string()
            };
            let Ok(data) = std::fs::read(&path) else {
                return Some(failed("Couldn't read that file"));
            };
            if image::load_from_memory(&data).is_err() {
                return Some(failed("That isn't an image"));
            }
            if let Some(hook) = PLAYLIST_COVER.get().and_then(|hook| hook.lock().unwrap().clone()) {
                hook(id, Some(data));
            }
            Some(done("Cover set"))
        }

        _ => None,
    }
}

/// Plays the mix with `name` as its source and station, as Swift's `startRadio` does.
fn start_radio(app: &Arc<App>, name: &str, songs: Vec<Song>, station: Option<Station>) {
    if songs.is_empty() {
        return;
    }
    let name = name.to_string();
    app.engine_send(move |e| e.playback.play_songs(songs, 0, &name, false, 0.0, station));
}

/// A route with a filter on it, as Swift's `Route(_, query:)` writes it: the filter
/// percent-encoded, so a name with a space or an ampersand stays one parameter.
fn filter_route(head: &str, filter: Option<&str>) -> String {
    match filter {
        Some(filter) if !filter.is_empty() => {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("filter", filter)
                .finish();
            format!("{head}?{query}")
        }
        _ => head.to_string(),
    }
}

/// What the window does for `window`: set by the app at launch.
type OpenWindow = Arc<dyn Fn(Option<String>) + Send + Sync>;

static OPEN_WINDOW: OnceLock<Mutex<Option<OpenWindow>>> = OnceLock::new();

pub fn set_open_window(f: impl Fn(Option<String>) + Send + Sync + 'static) {
    *OPEN_WINDOW.get_or_init(Default::default).lock().unwrap() = Some(Arc::new(f));
}

/// What the app does for a playlist's own cover: `None` removes it, bytes set it. Set by
/// the app at launch, on the main thread's side of the store.
type PlaylistCover = Arc<dyn Fn(&str, Option<Vec<u8>>) + Send + Sync>;

static PLAYLIST_COVER: OnceLock<Mutex<Option<PlaylistCover>>> = OnceLock::new();

pub fn set_playlist_cover(f: impl Fn(&str, Option<Vec<u8>>) + Send + Sync + 'static) {
    *PLAYLIST_COVER.get_or_init(Default::default).lock().unwrap() = Some(Arc::new(f));
}
