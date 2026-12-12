//! The terminal's downloads and playlists actions. (Swift: `LocalPlay`.)

use super::*;

/// The downloads and playlists actions `perform` passes on: None for any other.
pub(super) async fn perform(app: &Arc<App>, name: &str, ask: &Value) -> Option<Value> {
    match name {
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
            let detail = match app.tasks_client().album_detail(id).await {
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
            let detail = match app.tasks_client().playlist_detail(id).await {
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

        _ => None,
    }
}
