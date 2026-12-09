//! What a right-click on a song, album, artist or playlist offers. (Swift: `Menus`.)

use std::sync::Arc;

use music_core::download_catalog::DownloadQuality;
use music_core::models::{Album, Artist, Playlist, Song};
use music_engine::app::App;
use music_engine::downloads::DownloadCenter;
use music_engine::station_service::{self, StationService};
use music_engine::stations::Station;
use music_engine::user_state::UserStateStore;

use crate::env::{Destination, Env};
use crate::menus::{Item, action};

fn send_songs(env: &Env, songs: Vec<Song>, f: fn(&mut music_engine::controller::PlaybackController, Vec<Song>)) {
    env.command(move |p| f(p, songs));
}

pub fn queue_items(env: &Env, songs: &[Song]) -> Vec<Item> {
    let (e, s) = (env.clone(), songs.to_vec());
    let mut items = vec![action("Play Next", move || {
        send_songs(&e, s.clone(), |p, s| p.play_next(s))
    })];
    if env.playback.with(|p| p.can_add_to_up_next) {
        let (e, s) = (env.clone(), songs.to_vec());
        items.push(action("Add to Up Next", move || {
            send_songs(&e, s.clone(), |p, s| p.add_to_up_next(s))
        }));
    }
    let (e, s) = (env.clone(), songs.to_vec());
    items.push(action("Add to Queue", move || {
        send_songs(&e, s.clone(), |p, s| p.append(s))
    }));
    items
}

pub fn playlist_item(env: &Env, songs: &[Song], suggested: &str) -> Item {
    let (e, s, n) = (env.clone(), songs.to_vec(), suggested.to_string());
    action("Add to Playlist…", move || crate::playlist_picker::show(&e, &s, &n))
}

pub fn new_playlist(env: &Env, songs: &[Song], suggested: &str) {
    let body = if songs.is_empty() {
        "An empty playlist you can add to later.".to_string()
    } else {
        format!(
            "{} {} will be added.",
            songs.len(),
            if songs.len() == 1 { "song" } else { "songs" }
        )
    };
    let (app, s) = (env.app.clone(), songs.to_vec());
    crate::dialogs::prompt(
        "New Playlist",
        Some(&body),
        "Playlist name",
        suggested,
        "Create",
        move |name| {
            let (app, s) = (app.clone(), s.clone());
            let a = app.clone();
            app.runtime.spawn(async move {
                a.playlist_store.create(&a, &name, &s).await;
            });
        },
    );
}

/// Plays songs with `name` as their source, as Swift's `startRadio`.
pub fn start_radio(app: &Arc<App>, name: &str, songs: Vec<Song>, station: Option<Station>) {
    if songs.is_empty() {
        return;
    }
    let name = name.to_string();
    app.engine_send(move |e| e.playback.play_songs(songs, 0, &name, false, 0.0, station));
}

pub fn song_radio(app: &Arc<App>, song: &Song) {
    let (app, song) = (app.clone(), song.clone());
    let a = app.clone();
    app.runtime.spawn(async move {
        let scope = a.library_scope();
        let songs = station_service::mix(&a, &song, &scope, 50).await;
        let title = format!("{} Radio", song.title);
        start_radio(&a, &title, songs, Some(Station::radio(vec![song.id.clone()], &title)));
    });
}

pub fn song(env: &Env, song: &Song, shows_navigation: bool, shows_rating: bool, shows_queue: bool) -> Vec<Vec<Item>> {
    let app = &env.app;
    let mut sections: Vec<Vec<Item>> = Vec::new();
    let count = music_engine::play_counts::song(song);
    if count > 0 {
        sections.push(vec![Item::Disabled(format!(
            "{count} {}",
            if count == 1 { "play" } else { "plays" }
        ))]);
    }
    if shows_queue {
        sections.push(queue_items(env, std::slice::from_ref(song)));
    }
    let (a, s) = (app.clone(), song.clone());
    let mut more = vec![action("Start Radio", move || song_radio(&a, &s))];
    if shows_navigation {
        let (e, s) = (env.clone(), song.clone());
        more.push(action("Sonic Adventure…", move || {
            e.open(Destination::SonicAdventure(Box::new(s.clone())))
        }));
    }
    more.push(playlist_item(
        env,
        std::slice::from_ref(song),
        song.album.as_deref().unwrap_or(&song.title),
    ));
    // From Soulseek, lossless, through the server: the rest of the album this song came
    // with, or the song itself again where its file is lossy.
    if app.grab.is_available() {
        if music_core::grab::is_on_its_own(song) {
            let (e, s) = (env.clone(), song.clone());
            more.push(action("Get the Full Album\u{2026}", move || {
                crate::pages::requests::show_add(&e, music_core::grab::AddMusicItem::FullAlbum(s.clone()))
            }));
        }
        if music_core::grab::is_lossy(song) {
            let (e, s) = (env.clone(), song.clone());
            more.push(action("Get It Lossless\u{2026}", move || {
                crate::pages::requests::show_add(&e, music_core::grab::AddMusicItem::Lossless(s.clone()))
            }));
        }
    }
    sections.push(more);
    let centre = &app.downloads_center;
    let (a, id) = (app.clone(), song.id.clone());
    if centre.is_downloaded_id(app, &song.id) {
        sections.push(vec![Item::Destructive(
            "Remove Download".into(),
            std::rc::Rc::new(move || DownloadCenter::remove(&a, std::slice::from_ref(&id))),
        )]);
    } else if centre.is_arriving(app, &song.id) {
        sections.push(vec![action("Cancel Download", move || {
            DownloadCenter::remove(&a, std::slice::from_ref(&id))
        })]);
    } else {
        let s = song.clone();
        sections.push(vec![action("Download", move || {
            DownloadCenter::download(&a, std::slice::from_ref(&s), None, DownloadQuality::Original)
        })]);
    }
    let starred = app.user_state.song_starred(song);
    let (a, s) = (app.clone(), song.clone());
    let personal = vec![action(
        if starred { "Remove Favourite" } else { "Favourite" },
        move || UserStateStore::toggle_song(&a, &s),
    )];
    // TODO(opinions): "Rate and Note…".
    let _ = shows_rating;
    sections.push(personal);
    sections.push(navigation_items(env, song));
    sections
}

pub fn navigation_items(env: &Env, song: &Song) -> Vec<Item> {
    let mut items = Vec::new();
    if let (Some(id), Some(album)) = (song.album_id.clone(), song.album.clone()) {
        let (e, artist, cover) = (env.clone(), song.artist.clone(), song.cover_art.clone());
        items.push(action("Go to Album", move || {
            e.open(Destination::Album {
                id: id.clone(),
                name: album.clone(),
                artist: artist.clone(),
                cover_art: cover.clone(),
            })
        }));
    }
    if let (Some(id), Some(artist)) = (song.artist_id.clone(), song.artist.clone()) {
        let e = env.clone();
        items.push(action("Go to Artist", move || {
            e.open(Destination::Artist {
                id: id.clone(),
                name: artist.clone(),
                cover_art: None,
            })
        }));
    }
    items
}

pub fn artist(env: &Env, artist: &Artist) -> Vec<Vec<Item>> {
    let app = env.app.clone();
    let starred = app.user_state.artist_starred(artist);
    let (a, ar) = (app.clone(), artist.clone());
    let radio = action("Start Artist Radio", move || {
        let (a2, ar) = (a.clone(), ar.clone());
        a.runtime.spawn(async move {
            let scope = a2.library_scope();
            let mix = station_service::artist_radio(&a2, &ar.id, &scope, 60).await;
            start_radio(
                &a2,
                &format!("{} Radio", ar.name),
                mix,
                Some(Station::artist_mix(vec![ar.id.clone()], vec![ar.name.clone()])),
            );
        });
    });
    let (a, ar) = (app.clone(), artist.clone());
    vec![
        vec![radio],
        vec![action(
            if starred { "Remove Favourite" } else { "Favourite" },
            move || UserStateStore::toggle_artist(&a, &ar),
        )],
    ]
}

/// Runs `f` with an album's songs once fetched.
fn with_album_songs(env: &Env, id: &str, f: impl Fn(&Env, Vec<Song>) + 'static) {
    let client = env.client();
    let (e, id) = (env.clone(), id.to_string());
    env.load(
        async move { client.album_detail(&id).await.ok().and_then(|d| d.song) },
        move |songs| {
            if let Some(songs) = songs.filter(|s| !s.is_empty()) {
                f(&e, songs);
            }
        },
    );
}

/// A playlist's songs to play: all of them, or only those on this device when the server
/// does not answer.
pub fn with_playlist_songs(env: &Env, id: &str, f: impl Fn(&Env, Vec<Song>) + 'static) {
    let (app, id2) = (env.app.clone(), id.to_string());
    let e = env.clone();
    env.load(async move { app.playlist_songs_to_play(&id2).await }, move |songs| {
        if !songs.is_empty() {
            f(&e, songs);
        }
    });
}

fn collection_queue(env: &Env, fetch: impl Fn(&Env, Box<dyn Fn(&Env, Vec<Song>)>) + Clone + 'static) -> Vec<Item> {
    let f = fetch.clone();
    let e = env.clone();
    let mut queue = vec![action("Play Next", move || {
        f(&e, Box::new(|e, s| e.command(move |p| p.play_next(s))))
    })];
    if env.playback.with(|p| p.can_add_to_up_next) {
        let (f, e) = (fetch.clone(), env.clone());
        queue.push(action("Add to Up Next", move || {
            f(&e, Box::new(|e, s| e.command(move |p| p.add_to_up_next(s))))
        }));
    }
    let (f, e) = (fetch, env.clone());
    queue.push(action("Add to Queue", move || {
        f(&e, Box::new(|e, s| e.command(move |p| p.append(s))))
    }));
    queue
}

pub fn album(env: &Env, album: &Album) -> Vec<Vec<Item>> {
    let app = env.app.clone();
    let id = album.id.clone();
    let fetch = {
        let id = id.clone();
        move |e: &Env, then: Box<dyn Fn(&Env, Vec<Song>)>| with_album_songs(e, &id, move |e, s| then(e, s))
    };
    let (f, e, name) = (fetch.clone(), env.clone(), album.name.clone());
    let play = action("Play", move || {
        let name = name.clone();
        f(&e, Box::new(move |e, s| e.play(s, 0, &name, false)))
    });
    let (f, e, name) = (fetch.clone(), env.clone(), album.name.clone());
    let shuffle = action("Shuffle", move || {
        let name = name.clone();
        f(&e, Box::new(move |e, s| e.play(s, 0, &name, true)))
    });
    let download = if app.downloads_center.has_download(&app, &album.id) {
        let (a, id) = (app.clone(), id.clone());
        Item::Destructive(
            "Remove Download".into(),
            std::rc::Rc::new(move || DownloadCenter::remove_group(&a, &id, None)),
        )
    } else {
        let (f, e, id, name) = (fetch.clone(), env.clone(), id.clone(), album.name.clone());
        action("Download", move || {
            let (id, name) = (id.clone(), name.clone());
            f(
                &e,
                Box::new(move |e, s| {
                    DownloadCenter::download(&e.app, &s, Some((&id, &name)), DownloadQuality::Original)
                }),
            )
        })
    };
    let starred = app.user_state.album_starred(album);
    let (a, al) = (app.clone(), album.clone());
    let favourite = action(if starred { "Remove Favourite" } else { "Favourite" }, move || {
        UserStateStore::toggle_album(&a, &al)
    });
    let mut last = vec![favourite];
    if let (Some(id), Some(name)) = (album.artist_id.clone(), album.artist.clone()) {
        let e = env.clone();
        last.push(action("Go to Artist", move || {
            e.open(Destination::Artist {
                id: id.clone(),
                name: name.clone(),
                cover_art: None,
            })
        }));
    } else {
        last.push(Item::Disabled("Go to Artist".into()));
    }
    vec![vec![play, shuffle], collection_queue(env, fetch), vec![download], last]
}

pub fn playlist(env: &Env, playlist: &Playlist) -> Vec<Vec<Item>> {
    let app = env.app.clone();
    let id = playlist.id.clone();
    let fetch = {
        let id = id.clone();
        move |e: &Env, then: Box<dyn Fn(&Env, Vec<Song>)>| with_playlist_songs(e, &id, move |e, s| then(e, s))
    };
    let (f, e, name) = (fetch.clone(), env.clone(), playlist.name.clone());
    let play = action("Play", move || {
        let name = name.clone();
        f(&e, Box::new(move |e, s| e.play(s, 0, &name, false)))
    });
    let (f, e, name) = (fetch.clone(), env.clone(), playlist.name.clone());
    let shuffle = action("Shuffle", move || {
        let name = name.clone();
        f(&e, Box::new(move |e, s| e.play(s, 0, &name, true)))
    });
    let download = if app.downloads_center.has_download(&app, &playlist.id) {
        let (a, id) = (app.clone(), id.clone());
        Item::Destructive(
            "Remove Download".into(),
            std::rc::Rc::new(move || DownloadCenter::remove_group(&a, &id, None)),
        )
    } else {
        let (f, e, id, name) = (fetch.clone(), env.clone(), id.clone(), playlist.name.clone());
        action("Download", move || {
            let (id, name) = (id.clone(), name.clone());
            f(
                &e,
                Box::new(move |e, s| {
                    DownloadCenter::download(&e.app, &s, Some((&id, &name)), DownloadQuality::Original)
                }),
            )
        })
    };
    let (a, p) = (app.clone(), playlist.clone());
    let pin = action(
        if app.is_pinned(playlist) { "Unpin" } else { "Pin to Top" },
        move || a.toggle_pin(&p),
    );
    let (e, p) = (env.clone(), playlist.clone());
    let rename = action("Rename…", move || edit_playlist(&e, &p));
    let (e, p) = (env.clone(), playlist.clone());
    let delete = Item::Destructive("Delete…".into(), std::rc::Rc::new(move || delete_playlist(&e, &p)));
    vec![
        vec![play, shuffle],
        collection_queue(env, fetch),
        vec![download],
        vec![pin],
        vec![rename, delete],
    ]
}

pub fn edit_playlist(env: &Env, playlist: &Playlist) {
    use libadwaita::prelude::*;
    let name = libadwaita::EntryRow::new();
    name.set_title("Name");
    name.set_text(&playlist.name);
    let comment = libadwaita::EntryRow::new();
    comment.set_title("Description");
    comment.set_text(playlist.comment.as_deref().unwrap_or(""));
    let group = libadwaita::PreferencesGroup::new();
    group.add(&name);
    group.add(&comment);
    let (app, p, n, c) = (env.app.clone(), playlist.clone(), name.clone(), comment.clone());
    crate::dialogs::alert(
        "Edit Playlist",
        None,
        &[
            ("cancel", "Cancel", libadwaita::ResponseAppearance::Default),
            ("save", "Save", libadwaita::ResponseAppearance::Suggested),
        ],
        Some("save"),
        Some(group.upcast_ref()),
        move |response| {
            if response != "save" {
                return;
            }
            let (a, p, name, comment) = (app.clone(), p.clone(), n.text().to_string(), c.text().to_string());
            app.runtime.spawn(async move {
                let comment = if comment.trim().is_empty() {
                    None
                } else {
                    Some(comment.trim().to_string())
                };
                a.playlist_store.rename(&a, &p, &name, comment.as_deref()).await;
            });
        },
    );
}

pub fn delete_playlist(env: &Env, playlist: &Playlist) {
    let (app, p) = (env.app.clone(), playlist.clone());
    crate::dialogs::alert(
        &format!("Delete “{}”?", playlist.name),
        Some("The songs stay in your library."),
        &[
            ("cancel", "Cancel", libadwaita::ResponseAppearance::Default),
            ("delete", "Delete Playlist", libadwaita::ResponseAppearance::Destructive),
        ],
        None,
        None,
        move |response| {
            if response != "delete" {
                return;
            }
            let (a, p) = (app.clone(), p.clone());
            app.runtime.spawn(async move { a.playlist_store.delete(&a, &p).await });
        },
    );
}

pub fn station_play(app: &Arc<App>, station: Station) {
    StationService::play(app, station);
}
