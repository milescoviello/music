//! Downloads, as the terminal draws them.

use super::*;

pub(super) fn downloads(app: &Arc<App>, filter: Option<&str>) -> Value {
    let folders = app.folders();
    let words = filter.map(|w| w.to_lowercase()).unwrap_or_default();
    let matches = |folder: &crate::download_folders::Folder| {
        words.is_empty()
            || folder.name.to_lowercase().contains(&words)
            || folder
                .artist
                .as_ref()
                .map(|a| a.to_lowercase().contains(&words))
                .unwrap_or(false)
    };
    let mut page = page("downloads", "Downloads");
    if app.is_server_silent() {
        set(&mut page, "banner", json!("Offline — playing from this computer"));
    }
    page["actions"] = json!([
        action("Play All", "playDownloads", json!({})),
        action("Shuffle All", "shuffleDownloads", json!({})),
        action_asked(
            "Filter",
            "filterDownloads",
            json!({}),
            "text",
            "Albums, Playlists, Songs"
        ),
        action_confirmed(
            "Remove All",
            "removeAllDownloads",
            json!({}),
            "Remove all downloads? They stay on your server.",
            true,
        ),
        action("Requests", "open", json!({ "route": "requests" })),
    ]);
    let albums: Vec<_> = folders.albums.iter().filter(|f| matches(f)).collect();
    let playlists: Vec<_> = folders.playlists.iter().filter(|f| matches(f)).collect();
    let songs: Vec<Song> = folders
        .songs
        .iter()
        .filter(|song| {
            words.is_empty()
                || song.title.to_lowercase().contains(&words)
                || song
                    .artist
                    .as_ref()
                    .map(|a| a.to_lowercase().contains(&words))
                    .unwrap_or(false)
        })
        .cloned()
        .collect();
    let folder_row = |folder: &crate::download_folders::Folder| {
        let marks = if folder.waiting.is_empty() {
            json!(["downloaded"])
        } else {
            json!(["downloading"])
        };
        json!({
            "title": folder.name,
            "subtitle": folder.artist.clone().unwrap_or_else(|| format!("{} songs", folder.songs.len())),
            "detail": if folder.waiting.is_empty() { Value::Null } else { json!(format!("{} waiting", folder.waiting.len())) },
            "art": folder.cover_art.clone().unwrap_or_default(),
            "open": Route::of(&["download", &folder.id], &[]).text(),
            "item": { "kind": "download", "id": folder.id, "title": folder.name, "artist": folder.artist, "art": folder.cover_art },
            "marks": marks,
        })
    };
    let mut sections = Vec::new();
    if !albums.is_empty() {
        sections.push(
            json!({ "title": "Albums", "rows": albums.iter().map(|folder| folder_row(folder)).collect::<Vec<_>>() }),
        );
    }
    if !playlists.is_empty() {
        sections.push(json!({ "title": "Playlists", "rows": playlists.iter().map(|folder| folder_row(folder)).collect::<Vec<_>>() }));
    }
    if !songs.is_empty() {
        sections.push(json!({ "title": "Songs", "rows": song_rows(app, &songs, "downloads", false, true, true) }));
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        page = empty(
            page,
            if words.is_empty() {
                "No Downloads. Download an album, playlist or song to keep it on this computer."
            } else {
                "No Results"
            },
        );
    }
    page
}

pub(super) fn download(app: &Arc<App>, id: &str) -> Value {
    let folders = app.folders();
    let Some(folder) = folders
        .albums
        .iter()
        .chain(folders.playlists.iter())
        .find(|folder| folder.id == id)
    else {
        return empty(
            page(&Route::of(&["download", id], &[]).text(), "Downloads"),
            "This is no longer in your downloads.",
        );
    };
    let key = format!("download/{id}");
    let mut page = page(&Route::of(&["download", id], &[]).text(), &folder.name);
    set(&mut page, "subtitle", json!(folder.artist.clone().unwrap_or_default()));
    set(&mut page, "art", json!(folder.cover_art.clone().unwrap_or_default()));
    let go = if folder.kind == crate::download_folders::Kind::Album {
        Route::of(&["album", &folder.key], &[]).text()
    } else {
        Route::of(&["playlist", &folder.key], &[]).text()
    };
    let go_label = if folder.kind == crate::download_folders::Kind::Album {
        "Go to Album"
    } else {
        "Go to Playlist"
    };
    let remove_label = if folder.waiting.is_empty() {
        "Remove Download"
    } else {
        "Cancel and Remove"
    };
    page["actions"] = json!([
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action(go_label, "open", json!({ "route": go })),
        action_confirmed(
            remove_label,
            "removeDownloadFolder",
            json!({ "id": id }),
            &format!("Remove {} from this computer?", folder.name),
            true
        ),
    ]);
    let mut sections = vec![json!({ "rows": song_rows(app, &folder.songs, &key, false, true, true) })];
    if !folder.waiting.is_empty() {
        sections.push(json!({
            "title": "Waiting",
            "rows": folder.waiting.iter().map(|song| json!({
                "title": song.title,
                "subtitle": song.artist,
                "detail": "Waiting…",
                "item": { "kind": "song", "id": song.id, "title": song.title, "artist": song.artist,
                          "artistID": song.artist_id, "albumID": song.album_id, "art": song.cover_art },
                "marks": ["downloading"],
            })).collect::<Vec<_>>(),
        }));
    }
    page["sections"] = json!(sections);
    page
}
