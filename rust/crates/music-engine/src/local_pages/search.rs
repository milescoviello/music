//! Search, as the terminal draws it.

use super::*;

pub(super) async fn search(app: &Arc<App>, query: &str) -> Value {
    let trimmed = query.trim().to_string();
    let scope = app.scope.scope();
    let route = if trimmed.is_empty() {
        "search".to_string()
    } else {
        Route::of(&["search"], &[("q", &trimmed)]).text()
    };
    let mut page = page(&route, "Search");
    if trimmed.is_empty() {
        let mut sections = Vec::new();
        let recent = SearchService::recent(app);
        if !recent.is_empty() {
            sections.push(json!({
                "title": "Recent",
                "rows": recent.iter().map(|term| json!({
                    "title": term,
                    "open": Route::of(&["search"], &[("q", term)]).text(),
                })).collect::<Vec<_>>(),
                "actions": [action("Clear", "clearRecentSearches", json!({}))],
            }));
        }
        sections.push(json!({
            "title": "Browse",
            "rows": [
                { "title": "Browse Genres", "open": "genres" },
                { "title": "Browse by Decade", "open": "stations" },
            ],
        }));
        page["sections"] = json!(sections);
        return page;
    }
    let Some(found) = SearchService::search(app, &trimmed, &scope, |_| {}).await else {
        return empty(
            page,
            "Can't Reach the Server. Search needs the server; downloads are in Library.",
        );
    };
    SearchService::record(app, &trimmed);
    if found.is_offline {
        set(&mut page, "banner", json!("Offline · showing what is downloaded"));
    }
    if let Some(correction) = &found.correction {
        set(
            &mut page,
            "subtitle",
            json!(format!("Showing results for {correction}")),
        );
    }
    let results = &found.results;
    let songs = results.song.clone().unwrap_or_default();
    let albums = results.album.clone().unwrap_or_default();
    let artists = results.artist.clone().unwrap_or_default();
    let key = format!("search/{trimmed}");
    let ranked = found.ranked_for().to_lowercase();
    let mut sections = Vec::new();
    if let Some(artist) = artists.first() {
        if artist.name.to_lowercase() == ranked {
            sections.push(json!({ "title": "Top Result", "rows": [artist_row(app, artist)] }));
        }
    } else if let Some(album) = albums.first()
        && album.name.to_lowercase() == ranked
    {
        sections.push(json!({ "title": "Top Result", "rows": [album_row(app, album)] }));
    }
    if !songs.is_empty() {
        sections.push(json!({ "title": "Songs", "rows": song_rows(app, &songs, &key, false, true, true) }));
    }
    if !artists.is_empty() {
        sections.push(json!({ "title": "Artists", "rows": artists.iter().map(|artist| artist_row(app, artist)).collect::<Vec<_>>() }));
    }
    if !albums.is_empty() {
        sections.push(
            json!({ "title": "Albums", "rows": albums.iter().map(|album| album_row(app, album)).collect::<Vec<_>>() }),
        );
    }
    let lowered = trimmed.to_lowercase();
    let playlists: Vec<Playlist> = app
        .playlist_store
        .playlists()
        .into_iter()
        .filter(|playlist| playlist.name.to_lowercase().contains(&lowered))
        .collect();
    if !playlists.is_empty() {
        sections.push(json!({ "title": "Playlists", "rows": playlists.iter().map(|p| playlist_row(p, false)).collect::<Vec<_>>() }));
    }
    if !found.lyrics.is_empty() {
        let lyric_songs: Vec<Song> = found.lyrics.iter().map(|hit| hit.song.clone()).collect();
        let mut rows = song_rows(app, &lyric_songs, &format!("{key}/lyrics"), false, true, true);
        for (index, hit) in found.lyrics.iter().enumerate() {
            if let Some(row) = rows.get_mut(index) {
                row["subtitle"] = json!(format!("“{}”", hit.line));
            }
        }
        sections.push(json!({ "title": "Lyrics", "rows": rows }));
    }
    sections.push(json!({
        "title": "More",
        "rows": [
            { "title": "Songs and Albums to Get", "subtitle": "Ask for music that isn't in your library",
              "open": Route::of(&["get"], &[("q", &trimmed)]).text() },
            { "title": "Music Videos", "subtitle": "YouTube",
              "open": Route::of(&["videos"], &[("q", &trimmed)]).text() },
        ],
    }));
    page["sections"] = json!(sections);
    if found.is_empty() {
        page = empty(page, "No Results");
    }
    page
}
