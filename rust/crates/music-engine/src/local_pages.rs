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

// MARK: - An album, an artist, a playlist

async fn album(app: &Arc<App>, id: &str) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
    let route = Route::of(&["album", id], &[]).text();
    let key = format!("album/{id}");
    let fetch_id = id.to_string();
    let cached_client = client.clone();
    let Some(detail) = app
        .cached(&key, move || {
            let client = cached_client.clone();
            let id = fetch_id.clone();
            async move { client.album_detail(&id).await.map_err(|error| error.message()) }
        })
        .await
    else {
        return empty(
            page(&route, "Couldn't Load This Album"),
            "It could not be loaded, and there is no saved copy.",
        );
    };
    let songs = detail.songs();
    local_play::remember(songs.clone(), &key);
    let mut subtitle = Vec::new();
    if let Some(artist) = &detail.artist {
        subtitle.push(artist.clone());
    }
    if let Some(year) = detail.year.filter(|year| *year > 0) {
        subtitle.push(year.to_string());
    }
    if let Some(count) = detail.song_count {
        subtitle.push(if count == 1 {
            "1 song".to_string()
        } else {
            format!("{count} songs")
        });
    }
    if let Some(seconds) = duration(detail.duration) {
        subtitle.push(seconds);
    }
    let mut page = page(&route, &detail.name);
    if !subtitle.is_empty() {
        set(&mut page, "subtitle", json!(subtitle.join(" · ")));
    }
    set(&mut page, "art", json!(detail.cover_art.clone().unwrap_or_default()));
    page["item"] = json!({
        "kind": "album", "id": id, "title": detail.name, "artist": detail.artist,
        "artistID": detail.artist_id, "albumID": id, "art": detail.cover_art,
    });
    let starred = app.user_state.is_starred_id(id, detail.starred.is_some());
    let mut favourite = action(
        if starred { "Remove Favourite" } else { "Favourite" },
        "favourite",
        json!({ "kind": "album", "id": id, "on": !starred }),
    );
    favourite["checked"] = json!(starred);
    let mut actions = vec![
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action("Start Radio", "albumRadio", json!({ "album": id })),
        favourite,
    ];
    actions.extend(crate::local_menus::download_actions(app, &songs, id, &detail.name));
    actions.push(action(
        "Rate and Note",
        "open",
        json!({ "route": Route::of(&["rate", "album", id], &[]).text() }),
    ));
    actions.push(action(
        "Rank Its Songs",
        "open",
        json!({ "route": Route::of(&["rank"], &[("album", id)]).text() }),
    ));
    if let (Some(artist_id), Some(artist)) = (&detail.artist_id, &detail.artist) {
        let mut go = action(
            "Go to Artist",
            "open",
            json!({ "route": Route::of(&["artist", artist_id], &[]).text() }),
        );
        go["prompt"] = json!(artist);
        actions.push(go);
    }
    page["actions"] = json!(actions);

    // The songs, by disc when there is more than one.
    let shows_artist = songs
        .iter()
        .any(|song| song.artist.as_deref() != detail.artist.as_deref());
    let rows = song_rows(app, &songs, &key, true, false, shows_artist);
    let mut discs: Vec<(i64, Vec<Value>)> = Vec::new();
    for (index, song) in songs.iter().enumerate() {
        let disc = song.disc_number.unwrap_or(1);
        match discs.last_mut() {
            Some((number, disc_rows)) if *number == disc => disc_rows.push(rows[index].clone()),
            _ => discs.push((disc, vec![rows[index].clone()])),
        }
    }
    let mut sections = Vec::new();
    if discs.len() > 1 {
        for (number, rows) in discs {
            sections.push(json!({ "title": format!("Disc {number}"), "rows": rows }));
        }
    } else {
        sections.push(json!({ "rows": rows }));
    }

    // The side panels: details, the score, sonically similar, about.
    let mut facts = Vec::new();
    if let Some(first) = songs.first() {
        if let Some(suffix) = first.suffix.as_ref().map(|suffix| suffix.to_uppercase()) {
            let mut format = suffix;
            if let (Some(depth), Some(rate)) = (first.bit_depth, first.sampling_rate) {
                if depth > 0 && rate > 0 {
                    let thousandths = rate % 1000;
                    format += &format!(
                        " · {}{}/{}",
                        rate / 1000,
                        if thousandths == 0 {
                            String::new()
                        } else {
                            format!(".{}", thousandths / 100)
                        },
                        depth
                    );
                }
            } else if let Some(bit_rate) = first.bit_rate {
                format += &format!(" · {bit_rate} kbps");
            }
            facts.push(json!({ "title": "Format", "detail": format }));
        }
    }
    if let Some(genre) = &detail.genre {
        facts.push(json!({ "title": "Genre", "detail": genre, "open": Route::of(&["genre", genre], &[]).text() }));
    }
    if let Some(labels) = &detail.record_labels {
        let names: Vec<&str> = labels.iter().map(|label| label.name.as_str()).collect();
        if !names.is_empty() {
            facts.push(json!({ "title": "Label", "detail": names.join(", ") }));
        }
    }
    if let Some(date) = detail
        .original_release_date
        .as_ref()
        .and_then(|date| date.spelled_out())
        .or_else(|| detail.release_date.as_ref().and_then(|date| date.spelled_out()))
    {
        facts.push(json!({ "title": "Released", "detail": date }));
    }
    if let Some(plays) = detail.play_count {
        facts.push(json!({ "title": "Plays", "detail": plays.to_string() }));
    }
    let item =
        crate::opinions::Item::album_ref(id, &detail.name, detail.artist.as_deref(), detail.cover_art.as_deref());
    if let Some(score) = app.opinions.score_of(app, &item, detail.user_rating.unwrap_or(0)) {
        let mut row = json!({
            "title": "Your Score",
            "detail": score.text(),
            "open": Route::of(&["rate", "album", id], &[]).text(),
        });
        row["marks"] = json!([if score.basis == crate::opinions::Basis::Yours {
            "yours"
        } else {
            "guess"
        }]);
        facts.push(row);
    } else {
        facts.push(
            json!({ "title": "Your Score", "detail": "Rate", "open": Route::of(&["rate", "album", id], &[]).text() }),
        );
    }
    if let Some(note) = app.opinions.note(&item) {
        facts.push(json!({ "title": "Your Note", "subtitle": note }));
    }
    sections.push(json!({ "title": "Details", "style": "facts", "rows": facts }));

    if let Some(artist_id) = &detail.artist_id {
        if let Ok(artist) = client.artist_detail(artist_id).await {
            let here = Album {
                id: id.to_string(),
                name: detail.name.clone(),
                ..Default::default()
            };
            let more = music_core::search::SearchRanking::more_by(&artist.album.unwrap_or_default(), &here);
            if !more.is_empty() {
                sections.push(json!({
                    "title": format!("More by {}", detail.artist.as_deref().unwrap_or("")),
                    "style": "shelf",
                    "rows": more.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
                }));
            }
        }
    }
    // The album's other copies in the other library, as the service's one answer says.
    if let Some(list) = duplicates(app).await {
        if let Some(pair) = list
            .iter()
            .find(|pair| pair.copies.iter().any(|copy| copy.album_id == id))
        {
            let others: Vec<Album> = pair
                .copies
                .iter()
                .filter(|copy| copy.album_id != id)
                .map(|copy| Album {
                    id: copy.album_id.clone(),
                    name: copy.name.clone(),
                    artist: Some(copy.artist.clone()),
                    ..Default::default()
                })
                .collect();
            if !others.is_empty() {
                sections.push(json!({ "title": "Other Copies", "rows": others.iter().map(|album| album_row(app, album)).collect::<Vec<_>>() }));
            }
        }
    }
    if let Some(similar) = app.sonic.similar_albums_with_singles(app, id, 6).await {
        if !similar.is_empty() {
            let singles: Vec<Song> = similar.iter().filter_map(|(_, single)| single.clone()).collect();
            let similar_key = format!("{key}/similar");
            local_play::remember(singles.clone(), &similar_key);
            let rows: Vec<Value> = similar
                .iter()
                .take(5)
                .map(|(album, single)| {
                    let mut row = album_row(app, album);
                    if let Some(single) = single {
                        if let Some(index) = singles.iter().position(|song| song.id == single.id) {
                            row.as_object_mut().unwrap().remove("open");
                            row["do"] = action(
                                "Play",
                                "playList",
                                json!({ "list": similar_key, "index": index, "only": true }),
                            );
                        }
                    }
                    row
                })
                .collect();
            sections.push(json!({ "title": "Sonically Similar", "rows": rows }));
        }
    }
    if let Ok(info) = client.album_info(id).await {
        if let Some(notes) = info.plain_notes() {
            if !notes.is_empty() {
                sections.push(json!({ "title": "About This Album", "style": "text", "text": notes }));
            }
        }
    }
    page["sections"] = json!(sections);
    page
}

async fn artist(app: &Arc<App>, id: &str, all: bool) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
    let route = Route::of(&["artist", id], &[]).text();
    let key = format!("artist/{id}");
    let fetch_id = id.to_string();
    let songs_key = format!("artist-songs/{id}");
    let fetch_id2 = id.to_string();
    let detail_client = client.clone();
    let Some(detail) = app
        .cached(&key, move || {
            let client = detail_client.clone();
            let id = fetch_id.clone();
            async move { client.artist_detail(&id).await.map_err(|error| error.message()) }
        })
        .await
    else {
        return empty(
            page(&route, "Artist"),
            "It could not be loaded, and there is no saved copy.",
        );
    };
    let songs_client = client.clone();
    let catalogue: Vec<Song> = app
        .cached(&songs_key, move || {
            let client = songs_client.clone();
            let id = fetch_id2.clone();
            async move { client.artist_songs(&id).await.map_err(|error| error.message()) }
        })
        .await
        .unwrap_or_default();
    local_play::remember(catalogue.clone(), &key);
    let chart = client.top_songs(&detail.name, 50).await.unwrap_or_default();
    let info = client.artist_info(id, 15).await.ok();
    let sonically = app.sonic.similar_artists(app, id, 10).await.unwrap_or_default();
    let albums = detail.album.unwrap_or_default();
    let mut page = page(&route, &detail.name);
    if let Some(count) = detail.album_count {
        set(
            &mut page,
            "subtitle",
            json!(if count == 1 {
                "1 album".to_string()
            } else {
                format!("{count} albums")
            }),
        );
    }
    set(&mut page, "art", json!(detail.cover_art.clone().unwrap_or_default()));
    page["item"] = json!({ "kind": "artist", "id": id, "title": detail.name, "artistID": id, "art": detail.cover_art });
    let starred = app.user_state.is_starred_id(id, detail.starred.is_some());
    let mut favourite = action(
        if starred { "Remove Favourite" } else { "Favourite" },
        "favourite",
        json!({ "kind": "artist", "id": id, "on": !starred }),
    );
    favourite["checked"] = json!(starred);
    page["actions"] = json!([
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action(
            "Start Artist Radio",
            "artistRadio",
            json!({ "artist": id, "name": detail.name })
        ),
        favourite,
        action(
            "Rate and Note",
            "open",
            json!({ "route": Route::of(&["rate", "artist", id], &[]).text() })
        ),
        action(
            "Rank Their Songs",
            "open",
            json!({ "route": Route::of(&["rank"], &[("artist", id)]).text() })
        ),
    ]);
    let mut sections = Vec::new();
    let top = LibraryFacets::popular(&chart, &catalogue);
    if !top.is_empty() {
        let shown: Vec<Song> = if all {
            top.clone()
        } else {
            top.iter().take(5).cloned().collect()
        };
        let mut section =
            json!({ "title": "Top Songs", "rows": song_rows(app, &shown, &format!("{key}/top"), false, true, true) });
        if top.len() > shown.len() {
            section["more"] = json!(Route::of(&["artist", id], &[("songs", "all")]).text());
        }
        sections.push(section);
    }
    for (kind, group) in LibraryFacets::by_release_kind(&albums) {
        sections.push(json!({
            "title": kind.title(),
            "style": "shelf",
            "rows": group.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
        }));
    }
    if let Ok(found) = client.search(&detail.name).await {
        let excluding: HashSet<String> = albums.iter().map(|album| album.id.clone()).collect();
        let appears = LibraryFacets::appears_on(&found.song.unwrap_or_default(), id, &excluding);
        if !appears.is_empty() {
            sections.push(json!({
                "title": "Appears On",
                "style": "shelf",
                "rows": appears.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
            }));
        }
    }
    let item = crate::opinions::Item::artist(id, &detail.name, detail.cover_art.as_deref());
    if let Some(score) = app.opinions.score_of(app, &item, 0) {
        let mut row = json!({
            "title": "Your Score",
            "detail": score.text(),
            "open": Route::of(&["rate", "artist", id], &[]).text(),
        });
        row["marks"] = json!([if score.basis == crate::opinions::Basis::Yours {
            "yours"
        } else {
            "guess"
        }]);
        sections.push(json!({ "title": "Your Score", "style": "facts", "rows": [row] }));
    }
    if let Some(info) = &info {
        let similar: Vec<Artist> = info
            .similar_artists()
            .iter()
            .filter(|artist| !artist.id.is_empty())
            .cloned()
            .collect();
        if !similar.is_empty() {
            sections.push(json!({ "title": "Similar Artists", "rows": similar.iter().map(|artist| artist_row(app, artist)).collect::<Vec<_>>() }));
        }
        if let Some(biography) = info.plain_biography() {
            if !biography.is_empty() {
                sections.push(json!({ "title": "About", "style": "text", "text": biography }));
            }
        }
    }
    if !sonically.is_empty() {
        sections.push(json!({ "title": "Sonically Similar", "rows": sonically.iter().map(|artist| artist_row(app, artist)).collect::<Vec<_>>() }));
    }
    page["sections"] = json!(sections);
    page
}

async fn playlist(app: &Arc<App>, id: &str) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
    let route = Route::of(&["playlist", id], &[]).text();
    let Ok(detail) = client.playlist_detail(id).await else {
        return empty(
            page(&route, "Playlist"),
            "It could not be loaded, and there is no saved copy.",
        );
    };
    let songs = detail.entry.unwrap_or_default();
    let key = format!("playlist/{id}");
    local_play::remember(songs.clone(), &key);
    let mut subtitle = Vec::new();
    if let Some(comment) = detail.comment.filter(|comment| !comment.is_empty()) {
        subtitle.push(comment);
    }
    subtitle.push(if songs.len() == 1 {
        "1 song".to_string()
    } else {
        format!("{} songs", songs.len())
    });
    if let Some(seconds) = duration(detail.duration) {
        subtitle.push(seconds);
    }
    let mut page = page(&route, &detail.name);
    if !subtitle.is_empty() {
        set(&mut page, "subtitle", json!(subtitle.join(" · ")));
    }
    set(&mut page, "art", json!(detail.cover_art.clone().unwrap_or_default()));
    page["item"] = json!({ "kind": "playlist", "id": id, "title": detail.name, "art": detail.cover_art });
    let pinned = app.pinned_playlists().contains(&id.to_string());
    let mut actions = vec![
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action("Start Radio", "listRadio", json!({ "list": key, "name": detail.name })),
    ];
    actions.extend(crate::local_menus::download_actions(
        app,
        &songs,
        &format!("playlist-{id}"),
        &detail.name,
    ));
    actions.push(action(
        if pinned { "Unpin" } else { "Pin to Top" },
        "pinPlaylist",
        json!({ "id": id, "on": !pinned }),
    ));
    actions.push(action_asked(
        "Rename",
        "renamePlaylist",
        json!({ "id": id }),
        "text",
        "Name",
    ));
    actions.push(action_asked(
        "Description",
        "describePlaylist",
        json!({ "id": id }),
        "text",
        "Description",
    ));
    actions.push(action_asked(
        "Choose Cover",
        "playlistCover",
        json!({ "id": id }),
        "path",
        "Image file",
    ));
    actions.push(action(
        "Remove Cover",
        "playlistCover",
        json!({ "id": id, "remove": true }),
    ));
    actions.push(action_confirmed(
        "Delete Playlist",
        "deletePlaylist",
        json!({ "id": id }),
        &format!("Delete {}? The songs stay in your library.", detail.name),
        true,
    ));
    page["actions"] = json!(actions);
    let mut rows = song_rows(app, &songs, &key, false, true, true);
    for (index, song) in songs.iter().enumerate() {
        if let Some(row) = rows.get_mut(index) {
            if let Some(item) = row.get_mut("item").and_then(|item| item.as_object_mut()) {
                item.insert("albumID".into(), json!(song.album_id));
            }
        }
    }
    page["sections"] = json!([{ "rows": rows }]);
    if songs.is_empty() {
        page = empty(page, "This playlist is empty.");
    }
    page
}

// MARK: - Home

/// The home model and when it was last loaded, for which library. (Swift: `LocalPages`'s
/// `home`/`homeLoaded`.)
fn home_model() -> &'static std::sync::Mutex<Option<crate::home::HomeModel>> {
    static MODEL: std::sync::OnceLock<std::sync::Mutex<Option<crate::home::HomeModel>>> = std::sync::OnceLock::new();
    MODEL.get_or_init(Default::default)
}

fn home_loaded() -> &'static std::sync::Mutex<Option<(f64, String)>> {
    static LOADED: std::sync::OnceLock<std::sync::Mutex<Option<(f64, String)>>> = std::sync::OnceLock::new();
    LOADED.get_or_init(Default::default)
}

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The albums in both libraries, for "Other Copies": the whole list is the service's one
/// answer, so it is asked for once in ten minutes, not once per album opened; a failed
/// ask falls back to the last list. (Swift: `AlbumPage.DuplicatesCache`.)
fn duplicates_cache() -> &'static std::sync::Mutex<Option<(Vec<music_core::sonic::DuplicateAlbum>, f64)>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(Vec<music_core::sonic::DuplicateAlbum>, f64)>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The albums in both libraries (cached ten minutes), for an album page's other copies.
pub async fn duplicates(app: &Arc<App>) -> Option<Vec<music_core::sonic::DuplicateAlbum>> {
    let stale = duplicates_cache().lock().unwrap().clone();
    if let Some((list, at)) = &stale {
        if unix_now() - *at < 600.0 {
            return Some(list.clone());
        }
    }
    match app.sonic.duplicate_albums(app).await {
        Ok(list) => {
            *duplicates_cache().lock().unwrap() = Some((list.clone(), unix_now()));
            Some(list)
        }
        Err(_) => stale.map(|(list, _)| list),
    }
}

/// The home page: the shelves his layout shows, in his order. (Swift: `LocalPages.home`.)
async fn home(app: &Arc<App>, refresh: bool) -> Value {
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
                    .origins
                    .iter()
                    .take(8)
                    .cloned()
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
                let items = app.radar.items();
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
                let shows = app.shows.items();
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

fn shelf(title: &str, albums: &[Album], more: &str, app: &Arc<App>) -> Value {
    json!({
        "title": title,
        "style": "shelf",
        "rows": albums.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
        "more": more,
    })
}

fn last_played_text(seconds: Option<f64>) -> String {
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
fn origin_row(origin: &crate::recent_plays::PlayOrigin) -> Value {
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

// MARK: - Stations

/// A station as a row: its title, its subtitle, the press that starts it.
fn station_row(station: &crate::stations::Station) -> Value {
    json!({
        "title": station.title(),
        "subtitle": station.subtitle(),
        "do": action(&station.title(), "station", json!({ "station": station })),
    })
}

/// The stations every library has. (Swift: `MixPages.core`.)
fn core_stations() -> Vec<Value> {
    vec![
        station_row(&crate::stations::Station::Library),
        station_row(&crate::stations::Station::DeepCuts),
    ]
}

/// The stations page: the core, the moods when sonic answers, the decades the library
/// has, and the genres. (Swift: `LocalPages.stations`.)
async fn stations(app: &Arc<App>) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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
    genres.sort_by(|a, b| b.song_count.unwrap_or(0).cmp(&a.song_count.unwrap_or(0)));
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

async fn library(app: &Arc<App>) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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

async fn albums(app: &Arc<App>, route: &Route) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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
        if route.query("sort").is_some() {
            if let Some(found) = AlbumSort::ALL.iter().find(|found| found.as_str() == sort) {
                set(&mut page, "title", json!(found.title()));
            }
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

async fn artists(app: &Arc<App>, filter: Option<&str>) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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

async fn playlists(app: &Arc<App>) -> Value {
    let store = app.playlist_store.playlists();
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
        "footer": "Playlists are shown from every library.",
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

async fn genres(app: &Arc<App>) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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
    found.sort_by(|a, b| a.value.to_lowercase().cmp(&b.value.to_lowercase()));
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

async fn genre(app: &Arc<App>, name: &str) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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

async fn favourites(app: &Arc<App>) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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

async fn tracks(app: &Arc<App>, offset: usize) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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

async fn folders(app: &Arc<App>) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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

async fn folder(app: &Arc<App>, id: &str) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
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

async fn facet(app: &Arc<App>, route: &Route) -> Value {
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

// MARK: - Search

async fn search(app: &Arc<App>, query: &str) -> Value {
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
    } else if let Some(album) = albums.first() {
        if album.name.to_lowercase() == ranked {
            sections.push(json!({ "title": "Top Result", "rows": [album_row(app, album)] }));
        }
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

// MARK: - Downloads

fn downloads(app: &Arc<App>, filter: Option<&str>) -> Value {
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

fn download(app: &Arc<App>, id: &str) -> Value {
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

// MARK: - Similar

async fn similar(app: &Arc<App>, song_id: &str) -> Value {
    let client = app.client.read().unwrap().clone_for_tasks();
    let mut page = page(&Route::of(&["similar", song_id], &[]).text(), "Similar Tracks");
    let Ok(song) = client.song(song_id).await else {
        return empty(page, "Couldn't find that song.");
    };
    set(
        &mut page,
        "subtitle",
        json!(joined(&[Some(song.title.clone()), song.artist.clone()])),
    );
    let lists = crate::similar_lists::lists(app, &song, 50).await;
    let mut sections = Vec::new();
    for (index, (kind, songs)) in lists.iter().enumerate() {
        if songs.is_empty() {
            continue;
        }
        let key = format!("similar/{song_id}/{index}");
        sections.push(json!({
            "title": kind.heading(),
            "rows": song_rows(app, songs, &key, false, true, true),
            "footer": kind.footer(&song),
            "actions": [action("Play All", "playList", json!({ "list": key, "index": 0 }))],
        }));
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        page = empty(page, "There isn't another like it. This track is a snowflake.");
    }
    page
}

// MARK: - Mixes

async fn mixes(app: &Arc<App>) -> Value {
    let scope = app.scope.mix_scope();
    crate::daily_mixes::DailyMixes::load(app, scope);
    let mixes = app.mixes.mixes();
    let mut page = page("mixes", "Made for You");
    page["sections"] = json!([{ "rows": mixes.iter().map(mix_row).collect::<Vec<_>>() }]);
    let mut actions = Vec::new();
    if app.mixes.can_load_more() {
        actions.push(action("Build More", "moreMixes", json!({})));
    }
    actions.extend(scope_actions(app));
    page["actions"] = json!(actions);
    if mixes.is_empty() {
        page = empty(
            page,
            if app.mixes.is_building() {
                "Building today's mixes…"
            } else {
                "Play a few things and these build themselves."
            },
        );
    }
    page
}

fn mix_row(mix: &crate::daily_mixes::Mix) -> Value {
    let covers = mix.covers();
    json!({
        "title": mix.title,
        "subtitle": format!("{} songs · {}", mix.songs.len(), mix.subtitle),
        "art": covers.first().cloned().unwrap_or_default(),
        "open": Route::of(&["mix", &mix.id], &[]).text(),
        "item": { "kind": "mix", "id": mix.id, "title": mix.title, "art": covers.first() },
    })
}

async fn mix(app: &Arc<App>, id: &str) -> Value {
    let Some(mix) = app.mixes.mix(id) else {
        return empty(
            page(&Route::of(&["mix", id], &[]).text(), "Mix Not Available"),
            "This mix has been replaced by today's.",
        );
    };
    let key = format!("mix/{id}");
    local_play::remember(mix.songs.clone(), &key);
    let covers = mix.covers();
    let mut page = page(&Route::of(&["mix", id], &[]).text(), &mix.title);
    set(
        &mut page,
        "subtitle",
        json!(format!("{} songs · {}", mix.songs.len(), mix.subtitle)),
    );
    set(&mut page, "art", json!(covers.first().cloned().unwrap_or_default()));
    let mut actions = vec![
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action(
            "Download",
            "downloadList",
            json!({ "list": key, "group": format!("mix-{id}"), "name": mix.title }),
        ),
    ];
    if mix.is_exhausted != Some(true) {
        actions.push(action("Add More", "extendMix", json!({ "id": id })));
    }
    page["actions"] = json!(actions);
    page["sections"] = json!([{ "rows": song_rows(app, &mix.songs, &key, false, true, true) }]);
    page
}
