//! The menus the window gives a song, an album, an artist, a playlist and a queue row
//! (Swift: `LocalMenus`, `Menus`, `QueuePane`), as sections of actions. Each section is
//! a row of entries the terminal draws under the row's own menu; every entry is the
//! flat action shape `perform` reads, built by `crate::local`'s helpers so a menu can
//! never drift from what the actions answer.

use std::sync::Arc;

use music_core::download_catalog::CollectionState;
use music_core::models::Song;
use serde_json::{Value, json};

use crate::app::App;
use crate::local::{Route, action, action_asked, action_confirmed};
use crate::local_play;
use crate::stations::Station;

/// What a row or a page is about (Swift: `LocalItem`).
struct Item {
    kind: String,
    id: String,
    title: Option<String>,
    artist_id: Option<String>,
}

fn item_of(ask: &Value) -> Option<Item> {
    let item = &ask["item"];
    Some(Item {
        kind: item["kind"].as_str()?.to_string(),
        id: item["id"].as_str()?.to_string(),
        title: item["title"].as_str().map(str::to_string),
        artist_id: item["artistID"].as_str().map(str::to_string),
    })
}

/// The song an action or a menu names: the remembered list when it gives one and its
/// place holds that song, else the queue's own copy, else the server's.
async fn song_of(app: &Arc<App>, item: &Item, list: Option<&str>, index: Option<usize>) -> Option<Song> {
    if let (Some(list), Some(index)) = (list, index) {
        if let Some(songs) = local_play::remembered(list) {
            if songs.get(index).map(|song| song.id == item.id).unwrap_or(false) {
                return songs.get(index).cloned();
            }
        }
    }
    if list == Some("queue") {
        if let Some(index) = index {
            let track = app
                .engine_ask(move |e| {
                    let queue = e.playback.queue();
                    queue.order.get(index).and_then(|slot| queue.tracks.get(*slot)).cloned()
                })
                .await
                .flatten();
            if track.is_some() {
                return track;
            }
        }
    }
    local_play::songs(app, &[item.id.clone()]).await.into_iter().next()
}

fn ids(songs: &[Song]) -> Value {
    json!(songs.iter().map(|song| song.id.clone()).collect::<Vec<String>>())
}

/// An entry with everything Swift's `LocalAction` carries: the label, the name under
/// "do", the args themselves, then what it asks for first.
fn entry(label: &str, name: &str, args: Value) -> Value {
    action(label, name, args)
}

fn destructive(label: &str, name: &str, args: Value) -> Value {
    let mut object = action(label, name, args).as_object().cloned().unwrap_or_default();
    object.insert("destructive".into(), json!(true));
    Value::Object(object)
}

fn checked(label: &str, name: &str, args: Value, checked: bool) -> Value {
    let mut object = action(label, name, args).as_object().cloned().unwrap_or_default();
    object.insert("checked".into(), json!(checked));
    Value::Object(object)
}

fn choice_action(label: &str, name: &str, args: Value, prompt: &str, choices: Vec<Value>) -> Value {
    let mut object = action(label, name, args).as_object().cloned().unwrap_or_default();
    object.insert("ask".into(), json!("choice"));
    object.insert("prompt".into(), json!(prompt));
    object.insert("choices".into(), json!(choices));
    Value::Object(object)
}

/// Whether the player takes an Up Next at all right now.
async fn up_next(app: &Arc<App>) -> bool {
    app.engine_ask(|e| e.playback.can_add_to_up_next).await.unwrap_or(false)
}

/// Play Next, (Up Next), Add to Queue -- the queue's own three, for songs not there.
async fn queue_actions(app: &Arc<App>, songs: Vec<Song>) -> Vec<Value> {
    let mut items = vec![entry("Play Next", "playNext", json!({ "songs": ids(&songs) }))];
    if up_next(app).await {
        items.push(entry("Add to Up Next", "addToUpNext", json!({ "songs": ids(&songs) })));
    }
    items.push(entry("Add to Queue", "append", json!({ "songs": ids(&songs) })));
    items
}

/// Add to a playlist of the user's choosing, or make a new one with `suggested` in it.
fn playlist_actions(app: &Arc<App>, songs: &[Song], suggested: &str) -> Vec<Value> {
    let writable = app.playlist_store.writable();
    let picker = app.for_picker(&writable);
    let choices: Vec<Value> = picker
        .iter()
        .map(|playlist| json!({ "label": playlist.name, "value": playlist.id }))
        .collect();
    vec![
        choice_action(
            "Add to Playlist…",
            "addToPlaylist",
            json!({ "songs": ids(songs) }),
            "Add to Playlist",
            choices,
        ),
        action_asked(
            "New Playlist…",
            "newPlaylist",
            json!({ "songs": ids(songs), "text": suggested }),
            "text",
            "Playlist name",
        ),
    ]
}

/// Go to Album / Go to Artist, when the song knows them.
pub(crate) fn navigation(song: &Song) -> Vec<Value> {
    let mut items = Vec::new();
    if let (Some(album_id), Some(_)) = (&song.album_id, &song.album) {
        items.push(entry(
            "Go to Album",
            "open",
            json!({ "route": Route::of(&["album", album_id], &[]).text() }),
        ));
    }
    if let (Some(artist_id), Some(_)) = (&song.artist_id, &song.artist) {
        items.push(entry(
            "Go to Artist",
            "open",
            json!({ "route": Route::of(&["artist", artist_id], &[]).text() }),
        ));
    }
    items
}

/// The menus for an item, as sections of actions (Swift: `LocalMenus.menu`).
pub async fn menu(app: &Arc<App>, ask: &Value) -> Vec<Vec<Value>> {
    let item = match item_of(ask) {
        Some(item) => item,
        None => return Vec::new(),
    };
    let list = ask["list"].as_str();
    let index = ask["index"].as_i64().and_then(|value| usize::try_from(value).ok());
    match item.kind.as_str() {
        "song" => {
            let song = match song_of(app, &item, list, index).await {
                Some(song) => song,
                None => return Vec::new(),
            };
            if list == Some("queue") {
                if let Some(index) = index {
                    return queue_menu(app, &song, index).await;
                }
            }
            song_menu(app, &song, list, index).await
        }
        "album" => album_menu(app, &item).await,
        "artist" => artist_menu(app, &item),
        "playlist" => playlist_menu(app, &item),
        "genre" => vec![vec![entry(
            "Genre Radio",
            "station",
            json!({ "station": serde_json::to_value(Station::genre(&item.id)).unwrap_or(Value::Null) }),
        )]],
        "mix" => {
            let key = format!("mix/{}", item.id);
            if let Some(mix) = app.mixes.mix(&item.id) {
                local_play::remember(mix.songs.clone(), &key);
            }
            vec![
                vec![entry("Play", "playList", json!({ "list": key, "index": 0 }))],
                vec![entry("Shuffle", "playList", json!({ "list": key, "shuffled": true }))],
            ]
        }
        "download" => vec![vec![action_confirmed(
            "Remove Download",
            "removeDownloadFolder",
            json!({ "id": item.id }),
            &format!("Remove {} from this computer?", item.title.as_deref().unwrap_or("it")),
            true,
        )]],
        _ => Vec::new(),
    }
}

/// The song menu (`Menus.song`), for a song anywhere but the queue.
async fn song_menu(app: &Arc<App>, song: &Song, list: Option<&str>, index: Option<usize>) -> Vec<Vec<Value>> {
    let mut sections: Vec<Vec<Value>> = Vec::new();
    if let Some(count) = song.play_count {
        if count > 0 {
            let label = if count == 1 {
                format!("{count} play")
            } else {
                format!("{count} plays")
            };
            sections.push(vec![entry(&label, "none", json!({}))]);
        }
    }
    let mut play = Vec::new();
    if let (Some(list), Some(index)) = (list, index) {
        play.push(entry("Play", "playList", json!({ "list": list, "index": index })));
    } else {
        play.push(entry("Play", "playSongs", json!({ "songs": ids(&[song.clone()]) })));
    }
    let mut section = play;
    section.extend(queue_actions(app, vec![song.clone()]).await);
    sections.push(section);

    let mut more = vec![
        entry("Start Radio", "radio", json!({ "song": song.id })),
        entry(
            "Sonic Adventure…",
            "open",
            json!({ "route": Route::of(&["adventure", &song.id], &[]).text() }),
        ),
        entry(
            "Show Similar Tracks",
            "open",
            json!({ "route": Route::of(&["similar", &song.id], &[]).text() }),
        ),
    ];
    more.extend(playlist_actions(
        app,
        &[song.clone()],
        song.album.as_deref().unwrap_or(&song.title),
    ));
    if app.grab.is_available() {
        if is_on_its_own(song) {
            more.push(entry(
                "Get the Full Album…",
                "open",
                json!({ "route": Route::of(&["get"], &[("album", &song.id)]).text() }),
            ));
        }
        if is_lossy(song) {
            more.push(entry(
                "Get It Lossless…",
                "open",
                json!({ "route": Route::of(&["get"], &[("lossless", &song.id)]).text() }),
            ));
        }
    }
    sections.push(more);

    if app.downloads_center.is_downloaded_id(app, &song.id) {
        sections.push(vec![destructive(
            "Remove Download",
            "removeDownload",
            json!({ "songs": ids(&[song.clone()]) }),
        )]);
    } else if app.downloads_center.is_arriving(app, &song.id) {
        sections.push(vec![entry(
            "Cancel Download",
            "removeDownload",
            json!({ "songs": ids(&[song.clone()]) }),
        )]);
    } else {
        sections.push(vec![entry(
            "Download",
            "download",
            json!({ "songs": ids(&[song.clone()]) }),
        )]);
    }

    let starred = app.user_state.is_starred_id(&song.id, song.starred.is_some());
    let mut favourite = vec![checked(
        if starred { "Remove Favourite" } else { "Favourite" },
        "favourite",
        json!({ "kind": "song", "id": song.id, "on": !starred }),
        starred,
    )];
    favourite.push(entry(
        "Rate and Note…",
        "open",
        json!({ "route": Route::of(&["rate", "song", &song.id], &[]).text() }),
    ));
    favourite.push(entry(
        "About This Song",
        "open",
        json!({ "route": Route::of(&["about", &song.id], &[]).text() }),
    ));
    sections.push(favourite);
    sections.push(navigation(song));
    if let (Some(list), Some(index)) = (list, index) {
        if let Some(id) = list.strip_prefix("playlist/") {
            sections.push(vec![
                entry(
                    "Move to Top",
                    "movePlaylistSong",
                    json!({ "playlist": id, "from": index, "to": 0 }),
                ),
                entry(
                    "Move Up",
                    "movePlaylistSong",
                    json!({ "playlist": id, "from": index, "to": index.saturating_sub(1) }),
                ),
                entry(
                    "Move Down",
                    "movePlaylistSong",
                    json!({ "playlist": id, "from": index, "to": index + 1 }),
                ),
                entry(
                    "Move to Bottom",
                    "movePlaylistSong",
                    json!({ "playlist": id, "from": index, "to": -1 }),
                ),
                destructive(
                    "Remove from Playlist",
                    "removeFromPlaylist",
                    json!({ "playlist": id, "index": index, "song": song.id }),
                ),
            ]);
        }
    }
    sections.into_iter().filter(|section| !section.is_empty()).collect()
}

/// A queue row's menu (`QueuePane`): it moves the song already there, never adds it again.
async fn queue_menu(app: &Arc<App>, song: &Song, index: usize) -> Vec<Vec<Value>> {
    let (current, count) = app
        .engine_ask(|e| {
            let queue = e.playback.queue();
            (queue.position, queue.order.len())
        })
        .await
        .unwrap_or((0, 0));
    // Destinations as the queue counts them: before the row is lifted out (`move`).
    let mut moves = Vec::new();
    if index > current + 1 {
        moves.push(entry(
            "Move to Next",
            "queueMove",
            json!({ "from": index, "to": current + 1 }),
        ));
        moves.push(entry("Move Up", "queueMove", json!({ "from": index, "to": index - 1 })));
    }
    if index > current && index + 1 < count {
        moves.push(entry(
            "Move Down",
            "queueMove",
            json!({ "from": index, "to": index + 2 }),
        ));
        moves.push(entry("Move to End", "queueToEnd", json!({ "from": index })));
    }
    let mut first = vec![entry("Play Now", "queueJump", json!({ "index": index }))];
    if index != current {
        first.push(destructive(
            "Remove from Queue",
            "queueRemove",
            json!({ "index": index }),
        ));
    }
    let mut sections = vec![first, moves];
    let starred = app.user_state.is_starred_id(&song.id, song.starred.is_some());
    let mut tail = vec![checked(
        if starred { "Remove Favourite" } else { "Favourite" },
        "favourite",
        json!({ "kind": "song", "id": song.id, "on": !starred }),
        starred,
    )];
    tail.push(entry(
        "Rate and Note…",
        "open",
        json!({ "route": Route::of(&["rate", "song", &song.id], &[]).text() }),
    ));
    tail.push(entry("Start Radio", "radio", json!({ "song": song.id })));
    tail.extend(playlist_actions(
        app,
        &[song.clone()],
        song.album.as_deref().unwrap_or(&song.title),
    ));
    sections.push(tail);
    sections.push(navigation(song));
    sections.into_iter().filter(|section| !section.is_empty()).collect()
}

/// An album's menu (`Menus.album`): the album fetched first, as a card has no tracks.
async fn album_menu(app: &Arc<App>, item: &Item) -> Vec<Vec<Value>> {
    let starred = app.user_state.is_starred_id(&item.id, false);
    let mut middle = vec![
        entry("Play Next", "albumTo", json!({ "album": item.id, "where": "next" })),
        entry("Add to Queue", "albumTo", json!({ "album": item.id, "where": "end" })),
    ];
    if up_next(app).await {
        middle.insert(
            1,
            entry(
                "Add to Up Next",
                "albumTo",
                json!({ "album": item.id, "where": "upNext" }),
            ),
        );
    }
    let download = if app.downloads_center.has_download(app, &item.id) {
        destructive("Remove Download", "removeDownloadGroup", json!({ "group": item.id }))
    } else {
        entry("Download", "downloadAlbum", json!({ "album": item.id }))
    };
    let mut marks = vec![checked(
        if starred { "Remove Favourite" } else { "Favourite" },
        "favourite",
        json!({ "kind": "album", "id": item.id, "on": !starred }),
        starred,
    )];
    marks.push(entry(
        "Rate and Note…",
        "open",
        json!({ "route": Route::of(&["rate", "album", &item.id], &[]).text() }),
    ));
    marks.push(entry(
        "Rank Its Songs",
        "open",
        json!({ "route": Route::of(&["rank"], &[("album", &item.id)]).text() }),
    ));
    if let Some(artist_id) = &item.artist_id {
        marks.push(entry(
            "Go to Artist",
            "open",
            json!({ "route": Route::of(&["artist", artist_id], &[]).text() }),
        ));
    }
    vec![
        vec![
            entry("Play", "playAlbum", json!({ "album": item.id })),
            entry("Shuffle", "playAlbum", json!({ "album": item.id, "shuffled": true })),
            entry("Start Radio", "albumRadio", json!({ "album": item.id })),
        ],
        middle,
        vec![download],
        marks,
    ]
}

/// An artist's menu (`Menus.artist`).
fn artist_menu(app: &Arc<App>, item: &Item) -> Vec<Vec<Value>> {
    let starred = app.user_state.is_starred_id(&item.id, false);
    vec![
        vec![entry(
            "Start Artist Radio",
            "artistRadio",
            json!({ "artist": item.id, "name": item.title }),
        )],
        vec![
            checked(
                if starred { "Remove Favourite" } else { "Favourite" },
                "favourite",
                json!({ "kind": "artist", "id": item.id, "on": !starred }),
                starred,
            ),
            entry(
                "Rate and Note…",
                "open",
                json!({ "route": Route::of(&["rate", "artist", &item.id], &[]).text() }),
            ),
            entry(
                "Rank Their Songs",
                "open",
                json!({ "route": Route::of(&["rank"], &[("artist", &item.id)]).text() }),
            ),
        ],
    ]
}

/// A playlist's menu (`Menus.playlist`).
fn playlist_menu(app: &Arc<App>, item: &Item) -> Vec<Vec<Value>> {
    let pinned = app.pinned_playlists().contains(&item.id);
    let group = format!("playlist-{}", item.id);
    let download = if app.downloads_center.has_download(app, &group) {
        destructive("Remove Download", "removeDownloadGroup", json!({ "group": group }))
    } else {
        entry("Download", "downloadPlaylist", json!({ "playlist": item.id }))
    };
    vec![
        vec![
            entry("Play", "playPlaylist", json!({ "playlist": item.id })),
            entry(
                "Shuffle",
                "playPlaylist",
                json!({ "playlist": item.id, "shuffled": true }),
            ),
            entry(
                "Play Next",
                "playlistTo",
                json!({ "playlist": item.id, "where": "next" }),
            ),
            entry(
                "Add to Queue",
                "playlistTo",
                json!({ "playlist": item.id, "where": "end" }),
            ),
        ],
        vec![
            download,
            entry(
                if pinned { "Unpin" } else { "Pin to Top" },
                "pinPlaylist",
                json!({ "id": item.id, "on": !pinned }),
            ),
            action_asked("Rename", "renamePlaylist", json!({ "id": item.id }), "text", "Name"),
            action_confirmed(
                "Delete Playlist",
                "deletePlaylist",
                json!({ "id": item.id }),
                &format!(
                    "Delete {}? The songs stay in your library.",
                    item.title.as_deref().unwrap_or("this playlist")
                ),
                true,
            ),
        ],
    ]
}

/// Download, or what to do with one under way or done (`CollectionDownloadButton`).
pub fn download_actions(app: &Arc<App>, songs: &[Song], group: &str, name: &str) -> Vec<Value> {
    if songs.is_empty() {
        return Vec::new();
    }
    match app.downloads_center.collection_state(app, songs, group) {
        CollectionState::None => vec![entry(
            "Download",
            "downloadSongs",
            json!({ "songs": ids(songs), "group": group, "name": name }),
        )],
        CollectionState::Working(_) => vec![entry(
            "Cancel Download",
            "removeDownloadGroup",
            json!({ "group": group }),
        )],
        CollectionState::Complete => vec![destructive(
            "Remove Download",
            "removeDownloadGroup",
            json!({ "group": group }),
        )],
    }
}

/// A song the library has by itself: no album, or one named after it -- how a song got
/// alone (a single, or one asked for from YouTube) is filed. (Swift: `Song.isOnItsOwn`.)
fn is_on_its_own(song: &Song) -> bool {
    let album = match song.album.as_deref() {
        Some(album) if !album.is_empty() => album,
        _ => return true,
    };
    let name = bare(&strip_parentheticals(album));
    let title = bare(&song.title);
    name == title || (name.starts_with(&title) && name.ends_with("single"))
}

/// Whether the file is lossy: worth getting again, lossless, in its place.
/// (Swift: `Song.isLossy`.)
fn is_lossy(song: &Song) -> bool {
    let suffix = match song.suffix.as_deref() {
        Some(suffix) => suffix.to_lowercase(),
        None => return false,
    };
    ["mp3", "m4a", "aac", "ogg", "oga", "opus", "wma", "mp4"].contains(&suffix.as_str())
        && !song.content_type.as_deref().unwrap_or("").contains("alac")
}

/// Letters and numbers only, lowercased -- what the "named after it" check compares.
fn bare(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Drops each `(…)` or `[…]` part and the space before it, as Swift's regular
/// expression does.
fn strip_parentheticals(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '(' || character == '[' {
            let close = if character == '(' { ')' } else { ']' };
            while let Some(inner) = chars.next() {
                if inner == close {
                    break;
                }
            }
            while out.ends_with(' ') || out.ends_with('\t') {
                out.pop();
            }
        } else {
            out.push(character);
        }
    }
    out
}
