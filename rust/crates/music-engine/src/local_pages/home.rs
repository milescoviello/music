//! Home as the terminal draws it.

use super::*;

/// The home model and when it was last loaded, for which library. (Swift: `LocalPages`'s
/// `home`/`homeLoaded`.)
pub(super) fn home_model() -> &'static std::sync::Mutex<Option<crate::home::HomeModel>> {
    static MODEL: std::sync::OnceLock<std::sync::Mutex<Option<crate::home::HomeModel>>> = std::sync::OnceLock::new();
    MODEL.get_or_init(Default::default)
}

pub(super) fn home_loaded() -> &'static std::sync::Mutex<Option<(f64, String)>> {
    static LOADED: std::sync::OnceLock<std::sync::Mutex<Option<(f64, String)>>> = std::sync::OnceLock::new();
    LOADED.get_or_init(Default::default)
}

pub(super) fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The albums in both libraries, for "Other Copies": the whole list is the service's one
/// answer, so it is asked for once in ten minutes, not once per album opened; a failed
/// ask falls back to the last list. (Swift: `AlbumPage.DuplicatesCache`.)
pub(super) type DuplicatesCache = std::sync::Mutex<Option<(Vec<music_core::sonic::DuplicateAlbum>, f64)>>;

pub(super) fn duplicates_cache() -> &'static DuplicatesCache {
    static CACHE: std::sync::OnceLock<DuplicatesCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The albums in both libraries (cached ten minutes), for an album page's other copies.
pub async fn duplicates(app: &Arc<App>) -> Option<Vec<music_core::sonic::DuplicateAlbum>> {
    let stale = duplicates_cache().lock().unwrap().clone();
    if let Some((list, at)) = &stale
        && unix_now() - *at < 600.0
    {
        return Some(list.clone());
    }
    match app.sonic.duplicate_albums(app).await {
        Ok(list) => {
            *duplicates_cache().lock().unwrap() = Some((list.clone(), unix_now()));
            Some(list)
        }
        Err(_) => stale.map(|(list, _)| list),
    }
}

/// The home page: the shelves the listener's layout shows, in the listener's order. (Swift: `LocalPages.home`.)
pub(super) async fn home(app: &Arc<App>, refresh: bool) -> Value {
    let scope = app.scope.scope();
    let key = scope.cache_key();
    let stale = {
        let loaded = home_loaded().lock().unwrap();
        match loaded.as_ref() {
            None => true,
            Some((_, loaded_key)) => *loaded_key != key,
        }
    } || {
        let loaded = home_loaded().lock().unwrap();
        loaded.as_ref().map(|(at, _)| unix_now() - *at > 300.0).unwrap_or(true)
    };
    if refresh || stale {
        // The load says each partial model as it goes; the last word is the whole one.
        let mut captured = crate::home::HomeModel::default();
        crate::home::HomeModel::load(app, &scope, |model| {
            captured = model.clone();
        })
        .await;
        *home_model().lock().unwrap() = Some(captured);
        *home_loaded().lock().unwrap() = Some((unix_now(), key));
        // The two discovery shelves load with it, at most every ten minutes.
        app.radar.load(app);
        app.shows.load(app);
    }
    let model = home_model().lock().unwrap().clone().unwrap_or_default();
    // The mixes, loaded as the page shows them.
    crate::daily_mixes::DailyMixes::load(app, scope);
    let mixes = app.mixes.mixes();

    let mut page = page("home", "Home");
    page["actions"] = json!([
        action(
            "Shuffle Library",
            "station",
            json!({ "station": crate::stations::Station::Library })
        ),
        action("Refresh", "refreshHome", json!({})),
        action("Edit Home", "open", json!({ "route": "settings/home" })),
    ]);
    if app.is_server_silent() {
        set(
            &mut page,
            "banner",
            json!("The server isn't answering: showing saved copies"),
        );
    }
    let mut sections = Vec::new();
    if app.is_server_silent() {
        // What plays here, while the server is away.
        let folders = app.folders();
        let rows: Vec<Value> = folders
            .albums
            .iter()
            .chain(folders.playlists.iter())
            .map(|folder| {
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
            })
            .collect();
        if !rows.is_empty() || !folders.songs.is_empty() {
            let mut rows = rows;
            if !folders.songs.is_empty() {
                rows.insert(
                    0,
                    json!({
                        "title": "Shuffle Downloads",
                        "subtitle": format!("{} songs", folders.songs.len()),
                        "do": action("Shuffle Downloads", "shuffleDownloads", json!({})),
                    }),
                );
            }
            sections.push(json!({
                "title": "On This Device",
                "style": "shelf",
                "rows": rows,
                "footer": "The server can't be reached: these play here",
                "more": "downloads",
            }));
        }
    }
    let layout = crate::home::HomeLayout::load(app);
    let hubs = layout.visible();
    for hub in hubs {
        match hub {
            crate::home::HomeHub::RecentPlays => {
                let origins = app
                    .recent_plays
                    .lock()
                    .unwrap()
                    .shown(app.history.filter().as_deref())
                    .into_iter()
                    .take(8)
                    .collect::<Vec<_>>();
                if !origins.is_empty() {
                    sections.push(json!({
                        "title": "Jump Back In",
                        "style": "shelf",
                        "rows": origins.iter().map(origin_row).collect::<Vec<_>>(),
                    }));
                }
            }
            crate::home::HomeHub::MadeForYou => {
                if mixes.is_empty() {
                    if app.mixes.is_building() {
                        sections.push(
                            json!({ "title": "Made for You", "style": "text", "text": "Building today's mixes…" }),
                        );
                    }
                } else {
                    sections.push(json!({
                        "title": "Made for You",
                        "style": "shelf",
                        "rows": mixes.iter().map(mix_row).collect::<Vec<_>>(),
                        "more": "mixes",
                    }));
                }
            }
            crate::home::HomeHub::Stations => {
                sections.push(json!({
                    "title": "Stations",
                    "style": "shelf",
                    "rows": core_stations(),
                    "more": "stations",
                }));
            }
            crate::home::HomeHub::RecentlyPlayed => {
                sections.push(shelf(
                    "Recently Played",
                    &model.recently_played,
                    "albums?sort=recent",
                    app,
                ));
            }
            crate::home::HomeHub::RecentlyAdded => {
                sections.push(shelf(
                    "Recently Added",
                    &model.recently_added,
                    "albums?sort=newest",
                    app,
                ));
            }
            crate::home::HomeHub::NewReleases => {
                let items = app.radar.shown(app.history.filter().as_deref());
                if !items.is_empty() {
                    let rows: Vec<Value> = items
                        .iter()
                        .map(|item| {
                            let requested = app.radar.is_requested(&item.id);
                            let mut row = json!({
                                "title": item.title,
                                "subtitle": format!("{} · {}", item.artist, capitalized(&item.kind)),
                                "detail": if item.upcoming { format!("Out {}", item.date) } else { item.date.clone() },
                                "item": { "kind": "release", "id": item.id, "title": item.title, "artist": item.artist },
                                "marks": if requested { json!(["requested"]) } else { Value::Null },
                            });
                            if !requested {
                                row["do"] = action("Get It", "getRelease", json!({ "id": item.id }));
                            }
                            row
                        })
                        .collect();
                    sections.push(json!({ "title": "New Releases", "style": "list", "rows": rows }));
                }
            }
            crate::home::HomeHub::Shows => {
                let shows = app.shows.shown(app.history.filter().as_deref());
                if !shows.is_empty() {
                    let rows: Vec<Value> = shows
                        .iter()
                        .map(|show| json!({
                            "title": show.artist,
                            "subtitle": format!("{} · {}", show.name, show.venue),
                            "detail": format!("{}{}", show.date, show.time.as_ref().map(|time| format!(" {}", time.chars().take(5).collect::<String>())).unwrap_or_default()),
                            "item": { "kind": "show", "id": show.id, "title": show.name, "artist": show.artist },
                        }))
                        .collect();
                    sections.push(json!({ "title": "Shows Near You", "style": "list", "rows": rows }));
                }
            }
            crate::home::HomeHub::MostPlayed => {
                sections.push(shelf("Most Played", &model.most_played, "albums?sort=frequent", app));
            }
            crate::home::HomeHub::MoreInGenre => {
                if let Some((genre, albums)) = &model.more_in_genre {
                    sections.push(shelf(
                        &format!("More in {genre}"),
                        albums,
                        &Route::of(&["genre", genre], &[]).text(),
                        app,
                    ));
                }
            }
            crate::home::HomeHub::BestOfLastYear => {
                sections.push(shelf(
                    &format!("Best of {}", crate::home::last_year()),
                    &model.best_of_last_year,
                    "albums?sort=frequent",
                    app,
                ));
            }
            crate::home::HomeHub::Favourites => {
                if !model.favorite_songs.is_empty() {
                    sections.push(json!({
                        "title": "Favourites",
                        "rows": song_rows(app, &model.favorite_songs, "home/favourites", false, true, true),
                        "more": "favourites",
                    }));
                }
            }
            crate::home::HomeHub::ForgottenFavourites => {
                let songs = model.forgotten.remaining(app, 3);
                if !songs.is_empty() {
                    let mut rows = song_rows(app, &songs, "home/forgotten", false, true, true);
                    for (index, song) in songs.iter().enumerate() {
                        if let Some(row) = rows.get_mut(index) {
                            row["detail"] = json!(last_played_text(model.forgotten.last_played.get(&song.id).copied()));
                        }
                    }
                    sections.push(json!({ "title": "Forgotten Favourites", "rows": rows, "more": "favourites" }));
                }
            }
            crate::home::HomeHub::OnThisDay => {
                if !model.on_this_day.is_empty() {
                    sections.push(json!({
                        "title": "On This Day",
                        "style": "shelf",
                        "rows": model.on_this_day.iter().map(|(album, years)| {
                            let mut row = album_row(app, album);
                            row["detail"] = json!(if *years == 1 { "1 year ago today".to_string() } else { format!("{} years ago today", years) });
                            row
                        }).collect::<Vec<_>>(),
                    }));
                }
            }
        }
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        if model.has_loaded {
            page = empty(page, "Couldn't reach the server, or the library is empty.");
        } else {
            set(&mut page, "loading", json!(true));
        }
    }
    page
}

pub(super) fn shelf(title: &str, albums: &[Album], more: &str, app: &Arc<App>) -> Value {
    json!({
        "title": title,
        "style": "shelf",
        "rows": albums.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
        "more": more,
    })
}

pub(super) fn last_played_text(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds else {
        return "Never".to_string();
    };
    let days = ((unix_now() - seconds) / 86_400.0).floor() as i64;
    match days {
        0..=1 => "Played yesterday".to_string(),
        2..=6 => format!("Played {days} days ago"),
        7..=27 => format!("Played {} weeks ago", (days / 7).max(1)),
        _ => format!("Played {} months ago", (days / 30).max(1)),
    }
}

/// A recent play, as a row: what it opens. (Swift: `LocalRows.origin`.)
pub(super) fn origin_row(origin: &crate::recent_plays::PlayOrigin) -> Value {
    use crate::recent_plays::PlayOrigin;
    match origin {
        PlayOrigin::Album {
            id,
            name,
            artist,
            cover_art,
        } => json!({
            "title": name,
            "subtitle": artist.clone().unwrap_or_else(|| "Album".to_string()),
            "art": cover_art.clone().unwrap_or_default(),
            "open": Route::of(&["album", id], &[]).text(),
            "item": { "kind": "album", "id": id, "title": name, "artist": artist, "albumID": id, "art": cover_art },
        }),
        PlayOrigin::Playlist { id, name, cover_art } => json!({
            "title": name,
            "subtitle": "Playlist",
            "art": cover_art.clone().unwrap_or_default(),
            "open": Route::of(&["playlist", id], &[]).text(),
            "item": { "kind": "playlist", "id": id, "title": name, "art": cover_art },
        }),
        PlayOrigin::Artist { id, name, cover_art } => json!({
            "title": name,
            "subtitle": "Artist",
            "art": cover_art.clone().unwrap_or_default(),
            "open": Route::of(&["artist", id], &[]).text(),
            "item": { "kind": "artist", "id": id, "title": name, "artistID": id, "art": cover_art },
        }),
        PlayOrigin::Station { station, .. } => {
            let mut row = station_row(station);
            row["subtitle"] = json!("Station");
            row
        }
    }
}
