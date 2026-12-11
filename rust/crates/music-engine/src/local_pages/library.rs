//! Stations and the library's pages, as the terminal draws them.

use super::*;

/// A station as a row: its title, its subtitle, the press that starts it.
pub(super) fn station_row(station: &crate::stations::Station) -> Value {
    json!({
        "title": station.title(),
        "subtitle": station.subtitle(),
        "do": action(&station.title(), "station", json!({ "station": station })),
    })
}

/// The stations every library has. (Swift: `MixPages.core`.)
pub(super) fn core_stations() -> Vec<Value> {
    vec![
        station_row(&crate::stations::Station::Library),
        station_row(&crate::stations::Station::DeepCuts),
    ]
}

/// The stations page: the core, the moods when sonic answers, the decades the library
/// has, and the genres. (Swift: `LocalPages.stations`.)
pub(super) async fn stations(app: &Arc<App>) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let mut page = page("stations", "Stations");
    let mut sections = vec![json!({ "title": "Stations", "rows": core_stations() })];
    if app.sonic.is_available() {
        sections.push(json!({
            "title": "Moods",
            "rows": crate::stations::Station::MOOD_TAGS.iter().map(|tag| station_row(&crate::stations::Station::Mood { value0: tag.to_string() })).collect::<Vec<_>>(),
        }));
    }
    // The decades the library has: each asked of, all at once.
    use chrono::Datelike;
    let this_year = chrono::Local::now().year() as i64;
    let mut start = crate::autoplay::rules::decade_start(this_year);
    let mut decades = Vec::new();
    while start >= 1920 {
        let found = client
            .albums_by_year(start, start + 9, 1, 0, &scope)
            .await
            .unwrap_or_default();
        if !found.is_empty() {
            decades.push(start);
        }
        start -= 10;
    }
    if !decades.is_empty() {
        sections.push(json!({
            "title": "Decades",
            "rows": decades.iter().map(|year| station_row(&crate::stations::Station::Decade { value0: *year })).collect::<Vec<_>>(),
        }));
    }
    let genres = client.genres(&scope).await.unwrap_or_default();
    let mut genres = genres;
    genres.sort_by_key(|item| std::cmp::Reverse(item.song_count.unwrap_or(0)));
    if !genres.is_empty() {
        sections.push(json!({
            "title": "Genres",
            "rows": genres.iter().take(16).map(|genre| station_row(&crate::stations::Station::Genre { value0: genre.value.clone() })).collect::<Vec<_>>(),
        }));
    }
    page["sections"] = json!(sections);
    page
}

// MARK: - The library

pub(super) async fn library(app: &Arc<App>) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let rows = vec![
        json!({ "title": "Playlists", "open": "playlists" }),
        json!({ "title": "Artists", "open": "artists" }),
        json!({ "title": "Albums", "open": "albums?sort=alphabeticalByName" }),
        json!({ "title": "Tracks", "open": "tracks" }),
        json!({ "title": "Genres", "open": "genres" }),
        json!({ "title": "Folders", "open": "folders" }),
        json!({ "title": "Favourites", "open": "favourites" }),
        json!({ "title": "Downloads", "open": "downloads" }),
    ];
    let mut page = page("library", "Library");
    page["sections"] = json!([{ "rows": rows }]);
    let mut more = vec![
        json!({ "title": "Stations", "open": "stations" }),
        json!({ "title": "Made for You", "open": "mixes" }),
        json!({ "title": "Rank Songs", "subtitle": "Two songs side by side: pick the better one", "open": "rank" }),
        json!({ "title": "Stats", "open": "stats" }),
        json!({ "title": "Requests", "open": "requests" }),
    ];
    for (raw, title) in [
        ("compilations", "Compilations"),
        ("soundtracks", "Soundtracks"),
        ("live", "Live"),
        ("singles", "Singles"),
        ("labels", "Record Labels"),
        ("moods", "Moods"),
    ] {
        more.push(json!({ "title": title, "open": Route::of(&["facet", raw], &[]).text() }));
    }
    page["sections"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "title": "More", "rows": more }));
    let albums = client
        .albums_in("newest", 12, 0, &scope, None)
        .await
        .unwrap_or_default();
    if !albums.is_empty() {
        page["sections"].as_array_mut().unwrap().push(json!({
            "title": "Recently Added",
            "style": "shelf",
            "rows": albums.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
            "more": "albums?sort=newest",
        }));
    }
    page["actions"] = json!(scope_actions(app));
    page
}

pub(super) async fn albums(app: &Arc<App>, route: &Route) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let offset: i64 = route.query("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
    let sort = route.query("sort").unwrap_or("alphabeticalByName");
    let mut page = page(&route.text(), "Albums");
    let found: Vec<Album> = if route.query("downloaded") == Some("1") {
        // The downloads, as albums: the filed ones play with no server at all.
        let folders = app.folders();
        let albums: Vec<Album> = folders
            .albums
            .iter()
            .map(|folder| Album {
                id: folder.key.clone(),
                name: folder.name.clone(),
                artist: folder.artist.clone(),
                ..Default::default()
            })
            .collect();
        if albums.is_empty() {
            page = empty(page, "Albums you download appear here, and play with no server at all.");
        }
        albums
    } else if let Ok(decade) = route.query("decade").unwrap_or("").parse::<i64>() {
        set(&mut page, "title", json!(format!("{decade}s")));
        client
            .albums_by_year(decade, decade + 9, PAGE_SIZE, offset, &scope)
            .await
            .unwrap_or_default()
    } else {
        if route.query("sort").is_some()
            && let Some(found) = AlbumSort::ALL.iter().find(|found| found.as_str() == sort)
        {
            set(&mut page, "title", json!(found.title()));
        }
        client
            .albums_in(sort, PAGE_SIZE, offset, &scope, None)
            .await
            .unwrap_or_default()
    };
    page["sections"] = json!([{ "rows": found.iter().map(|album| album_row(app, album)).collect::<Vec<_>>() }]);
    if found.len() as i64 == PAGE_SIZE {
        let next = (offset + PAGE_SIZE).to_string();
        page["sections"][0]["more"] = json!(Route::of(&["albums"], &[("offset", next.as_str())]).text());
    }
    let mut actions: Vec<Value> = AlbumSort::ALL
        .iter()
        .map(|found| {
            let route_text = Route::of(&["albums"], &[("sort", found.as_str())]).text();
            let mut entry = action(found.title(), "open", json!({ "route": route_text }));
            if route.query("sort") == Some(found.as_str()) {
                entry["checked"] = json!(true);
            }
            entry
        })
        .collect();
    let downloaded = Route::of(&["albums"], &[("downloaded", "1")]).text();
    let mut downloaded_action = action("Downloaded Only", "open", json!({ "route": downloaded }));
    if route.query("downloaded") == Some("1") {
        downloaded_action["checked"] = json!(true);
    }
    actions.push(downloaded_action);
    actions.extend(scope_actions(app));
    page["actions"] = json!(actions);
    if found.is_empty() && page.get("empty").is_none() {
        page = empty(page, "No Albums");
    }
    page
}

pub(super) async fn artists(app: &Arc<App>, filter: Option<&str>) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let fetch_scope = scope.clone();
    let indexes = app
        .cached(&format!("artist-index/{}", scope.cache_key()), move || {
            let client = client.clone();
            let scope = fetch_scope.clone();
            async move { client.artists(&scope).await.map_err(|error| error.message()) }
        })
        .await
        .unwrap_or_default();
    let words = filter.map(|w| w.to_lowercase()).unwrap_or_default();
    let route = filter
        .map(|f| Route::of(&["artists"], &[("filter", f)]).text())
        .unwrap_or_else(|| "artists".to_string());
    let mut page = page(&route, "Artists");
    let mut sections = Vec::new();
    for index in &indexes {
        let artists: Vec<&Artist> = index
            .artist
            .iter()
            .flatten()
            .filter(|artist| words.is_empty() || artist.name.to_lowercase().contains(&words))
            .collect();
        if artists.is_empty() {
            continue;
        }
        sections.push(json!({
            "title": index.name,
            "rows": artists.iter().map(|artist| artist_row(app, artist)).collect::<Vec<_>>(),
        }));
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        page = empty(page, if words.is_empty() { "No Artists" } else { "No Matches" });
    }
    let mut actions = vec![action_asked(
        "Filter Artists",
        "filterArtists",
        json!({}),
        "text",
        "Filter artists",
    )];
    actions.extend(scope_actions(app));
    page["actions"] = json!(actions);
    page
}

pub(super) async fn playlists(app: &Arc<App>) -> Value {
    let store = app.playlist_store.shown();
    let pinned: Vec<Playlist> = store
        .iter()
        .filter(|playlist| app.is_pinned(playlist))
        .cloned()
        .collect();
    let pinned_ids: HashSet<String> = pinned.iter().map(|playlist| playlist.id.clone()).collect();
    let rest: Vec<Playlist> = store
        .iter()
        .filter(|playlist| !pinned_ids.contains(&playlist.id))
        .cloned()
        .collect();
    let mut page = page("playlists", "Playlists");
    let mut sections = Vec::new();
    if !pinned.is_empty() {
        sections.push(json!({
            "title": "Pinned",
            "rows": pinned.iter().map(|playlist| playlist_row(playlist, true)).collect::<Vec<_>>(),
        }));
    }
    sections.push(json!({
        "title": if pinned.is_empty() { Value::Null } else { json!("Playlists") },
        "rows": rest.iter().map(|playlist| playlist_row(playlist, false)).collect::<Vec<_>>(),
        "footer": "Playlists with a song from the chosen library, and empty ones.",
    }));
    page["sections"] = json!(sections);
    page["actions"] = json!([
        action_asked("New Playlist", "newPlaylist", json!({}), "text", "Playlist name"),
        action("Refresh", "refreshPlaylists", json!({})),
    ]);
    if store.is_empty() {
        page = empty(
            page,
            "No Playlists. New Playlist makes one, or add songs from any list.",
        );
    }
    page
}

pub(super) async fn genres(app: &Arc<App>) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let fetch_scope = scope.clone();
    let mut found = app
        .cached(&format!("genres/{}", scope.cache_key()), move || {
            let client = client.clone();
            let scope = fetch_scope.clone();
            async move { client.genres(&scope).await.map_err(|error| error.message()) }
        })
        .await
        .unwrap_or_default();
    found.sort_by_key(|a| a.value.to_lowercase());
    let mut page = page("genres", "Genres");
    page["sections"] = json!([{
        "rows": found.iter().map(|genre| {
            let subtitle = joined(&[
                genre.album_count.filter(|c| *c > 0).map(|c| format!("{c} albums")),
                genre.song_count.filter(|c| *c > 0).map(|c| format!("{c} songs")),
            ]);
            json!({
                "title": genre.value,
                "subtitle": if subtitle.is_empty() { Value::Null } else { json!(subtitle) },
                "open": Route::of(&["genre", &genre.value], &[]).text(),
                "item": { "kind": "genre", "id": genre.value, "title": genre.value },
            })
        }).collect::<Vec<_>>(),
    }]);
    if found.is_empty() {
        page = empty(page, "No Genres. Your server reads these from the files' tags.");
    }
    page["actions"] = json!(scope_actions(app));
    page
}

pub(super) async fn genre(app: &Arc<App>, name: &str) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let route = Route::of(&["genre", name], &[]).text();
    let key = format!("genre/{name}");
    let found = client
        .albums_in("alphabeticalByName", 500, 0, &scope, Some(name))
        .await
        .unwrap_or_default();
    let tracks = client.songs_by_genre(name, 200, 0, &scope).await.unwrap_or_default();
    let mut page = page(&route, name);
    page["item"] = json!({ "kind": "genre", "id": name, "title": name });
    page["actions"] = json!([
        action(
            &format!("{name} Radio"),
            "station",
            json!({ "station": crate::stations::Station::Genre { value0: name.to_string() } })
        ),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
    ]);
    let mut sections = Vec::new();
    if !found.is_empty() {
        sections.push(json!({
            "title": "Albums",
            "style": "shelf",
            "rows": found.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
        }));
    }
    if !tracks.is_empty() {
        sections.push(json!({ "title": "Songs", "rows": song_rows(app, &tracks, &key, false, true, true) }));
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        page = empty(page, &format!("Nothing in {name}."));
    }
    page
}

pub(super) async fn favourites(app: &Arc<App>) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let fetch_scope = scope.clone();
    let starred = app
        .cached(&format!("starred/{}", scope.cache_key()), move || {
            let client = client.clone();
            let scope = fetch_scope.clone();
            async move { client.starred(&scope).await.map_err(|error| error.message()) }
        })
        .await;
    let songs: Vec<Song> = starred
        .as_ref()
        .and_then(|starred| starred.song.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|song| app.user_state.is_starred_id(&song.id, song.starred.is_some()))
        .collect();
    let albums: Vec<Album> = starred
        .as_ref()
        .and_then(|starred| starred.album.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|album| app.user_state.is_starred_id(&album.id, album.starred.is_some()))
        .collect();
    let artists: Vec<Artist> = starred
        .as_ref()
        .and_then(|starred| starred.artist.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|artist| app.user_state.is_starred_id(&artist.id, artist.starred.is_some()))
        .collect();
    let mut page = page("favourites", "Favourites");
    page["actions"] = json!([action(
        "Shuffle Favourites",
        "playList",
        json!({ "list": "favourites", "shuffled": true })
    )]);
    let mut sections = Vec::new();
    if !songs.is_empty() {
        sections.push(json!({ "title": "Songs", "rows": song_rows(app, &songs, "favourites", false, true, true) }));
    }
    if !albums.is_empty() {
        sections.push(json!({
            "title": "Albums",
            "style": "shelf",
            "rows": albums.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
        }));
    }
    if !artists.is_empty() {
        sections.push(json!({ "title": "Artists", "rows": artists.iter().map(|artist| artist_row(app, artist)).collect::<Vec<_>>() }));
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        page = empty(page, "No Favourites. Starred songs, albums and artists appear here.");
    }
    page
}

pub(super) async fn tracks(app: &Arc<App>, offset: usize) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let found = client
        .search_in("", 0, 0, PAGE_SIZE, &scope)
        .await
        .ok()
        .and_then(|results| results.song)
        .unwrap_or_default();
    let key = format!("tracks/{offset}");
    let route = if offset == 0 {
        "tracks".to_string()
    } else {
        Route::of(&["tracks"], &[("offset", &offset.to_string())]).text()
    };
    let mut page = page(&route, "Tracks");
    page["actions"] = json!([action(
        "Shuffle All Tracks",
        "station",
        json!({ "station": crate::stations::Station::Library })
    )]);
    let mut section = json!({ "rows": song_rows(app, &found, &key, false, true, true) });
    if found.len() as i64 == PAGE_SIZE {
        let next = (offset + PAGE_SIZE as usize).to_string();
        section["more"] = json!(Route::of(&["tracks"], &[("offset", next.as_str())]).text());
    }
    page["sections"] = json!([section]);
    if found.is_empty() {
        page = empty(page, "No Tracks Listed");
    }
    page
}

pub(super) async fn folders(app: &Arc<App>) -> Value {
    let client = app.tasks_client();
    let scope = app.scope.scope();
    let indexes = client.folder_indexes(&scope).await.unwrap_or_default();
    let mut page = page("folders", "Folders");
    let mut sections = Vec::new();
    for index in indexes.iter() {
        let artists = index.artist.as_ref().filter(|artists| !artists.is_empty());
        let Some(artists) = artists else { continue };
        sections.push(json!({
            "title": index.name,
            "rows": artists.iter().map(|artist| json!({
                "title": artist.name,
                "open": Route::of(&["folder", &artist.id], &[]).text(),
                "item": { "kind": "folder", "id": artist.id, "title": artist.name },
            })).collect::<Vec<_>>(),
        }));
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        page = empty(page, "No Folders");
    }
    page
}

pub(super) async fn folder(app: &Arc<App>, id: &str) -> Value {
    let client = app.tasks_client();
    let route = Route::of(&["folder", id], &[]).text();
    let Ok(directory) = client.music_directory(id).await else {
        return empty(
            page(&route, "Folder"),
            "It could not be fetched, and there is no saved copy.",
        );
    };
    let key = format!("folder/{id}");
    let children = directory.child.unwrap_or_default();
    let subfolders: Vec<_> = children.iter().filter(|child| child.is_dir).collect();
    let songs: Vec<Song> = children
        .iter()
        .filter(|child| !child.is_dir)
        .map(|child| child.song.clone())
        .collect();
    let mut page = page(&route, &directory.name);
    let mut sections = Vec::new();
    if !subfolders.is_empty() {
        sections.push(json!({
            "rows": subfolders.iter().map(|child| {
                let title = child.song.title.clone();
                let subtitle = child.song.artist.clone();
                let art = child.song.cover_art.clone().unwrap_or_default();
                json!({
                    "title": title,
                    "subtitle": subtitle,
                    "art": art,
                    "open": Route::of(&["folder", &child.song.id], &[]).text(),
                    "item": { "kind": "folder", "id": child.song.id, "title": title },
                })
            }).collect::<Vec<_>>(),
        }));
    }
    if !songs.is_empty() {
        sections.push(json!({ "rows": song_rows(app, &songs, &key, true, true, true) }));
        page["actions"] = json!([
            action("Play", "playList", json!({ "list": key, "index": 0 })),
            action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        ]);
    }
    page["sections"] = json!(sections);
    if children.is_empty() {
        page = empty(page, "Empty Folder");
    }
    page
}

pub(super) async fn facet(app: &Arc<App>, route: &Route) -> Value {
    let scope = app.scope.scope();
    app.library_index.ensure_loaded(app, &scope).await;
    let albums = app.library_index.albums();
    let Some(facet) = route.part(1) else {
        return empty(page(&route.text(), "Library"), "No such shelf.");
    };
    let title = [
        ("compilations", "Compilations"),
        ("soundtracks", "Soundtracks"),
        ("live", "Live"),
        ("singles", "Singles"),
        ("labels", "Record Labels"),
        ("moods", "Moods"),
    ]
    .iter()
    .find(|(raw, _)| *raw == facet)
    .map(|(_, title)| *title)
    .unwrap_or("Library");
    let mut page = page(&route.text(), title);
    let groups = match facet {
        "compilations" | "soundtracks" | "live" | "singles" => {
            let kind = match facet {
                "compilations" => music_core::models::ReleaseKind::Compilation,
                "soundtracks" => music_core::models::ReleaseKind::Soundtrack,
                "live" => music_core::models::ReleaseKind::Live,
                _ => music_core::models::ReleaseKind::SingleOrEP,
            };
            let found: Vec<Album> = albums.iter().filter(|album| album.kind() == kind).cloned().collect();
            if !found.is_empty() {
                page["sections"] =
                    json!([{ "rows": found.iter().map(|album| album_row(app, album)).collect::<Vec<_>>() }]);
            }
            Vec::new()
        }
        "labels" => LibraryFacets::labels(&albums),
        "moods" => LibraryFacets::moods(&albums),
        _ => Vec::new(),
    };
    if let Some(name) = route.part(2) {
        if let Some(group) = groups.iter().find(|group| group.name == name) {
            set(&mut page, "title", json!(group.name));
            page["sections"] =
                json!([{ "rows": group.albums.iter().map(|album| album_row(app, album)).collect::<Vec<_>>() }]);
        }
    } else if !groups.is_empty() {
        page["sections"] = json!([{
            "rows": groups.iter().map(|group| json!({
                "title": group.name,
                "detail": group.albums.len().to_string(),
                "open": Route::of(&["facet", facet, &group.name], &[]).text(),
            })).collect::<Vec<_>>(),
        }]);
    }
    if page.get("sections").is_none() && page.get("empty").is_none() {
        page = empty(
            page,
            if facet == "labels" {
                "No record labels tagged"
            } else if facet == "moods" {
                "No moods tagged"
            } else {
                "No Albums"
            },
        );
    }
    page
}
