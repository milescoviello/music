//! The player's state and what clicks, typing and keys do: who is signed in, which page is open
//! (the address's hash, so the browser's back and forward work as the desktop's do), and the songs
//! the open page lists, which a row's click plays from.

use std::cell::{Cell, RefCell};

use serde_json::Value;
use wasm_bindgen_futures::spawn_local;

use crate::api::{self, Session};
use crate::{pages, player, shell};

/// A page, as the address names it after `#/`.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    Home,
    Search(String),
    Settings,
    Artists,
    Albums,
    Compilations,
    Soundtracks,
    Tracks,
    Favourites,
    Playlists,
    Genres,
    Live,
    Singles,
    TopAlbums,
    Album(String),
    Artist(String),
    Playlist(String),
    Genre(String),
}

impl Route {
    pub fn parse(hash: &str) -> Route {
        let path = hash.trim_start_matches('#').trim_start_matches('/');
        let (head, rest) = path.split_once('/').unwrap_or((path, ""));
        let rest = js_decode(rest);
        match (head, rest.is_empty()) {
            ("search", _) => Route::Search(rest),
            ("settings", _) => Route::Settings,
            ("artists", _) => Route::Artists,
            ("albums", _) => Route::Albums,
            ("compilations", _) => Route::Compilations,
            ("soundtracks", _) => Route::Soundtracks,
            ("tracks", _) => Route::Tracks,
            ("favourites", _) => Route::Favourites,
            ("playlists", _) => Route::Playlists,
            ("genres", _) => Route::Genres,
            ("live", _) => Route::Live,
            ("singles", _) => Route::Singles,
            ("top-albums", _) => Route::TopAlbums,
            ("album", false) => Route::Album(rest),
            ("artist", false) => Route::Artist(rest),
            ("playlist", false) => Route::Playlist(rest),
            ("genre", false) => Route::Genre(rest),
            _ => Route::Home,
        }
    }

    /// The address's hash for the page.
    pub fn hash(&self) -> String {
        let (head, rest) = match self {
            Route::Home => ("home", ""),
            Route::Search(q) => ("search", q.as_str()),
            Route::Settings => ("settings", ""),
            Route::Artists => ("artists", ""),
            Route::Albums => ("albums", ""),
            Route::Compilations => ("compilations", ""),
            Route::Soundtracks => ("soundtracks", ""),
            Route::Tracks => ("tracks", ""),
            Route::Favourites => ("favourites", ""),
            Route::Playlists => ("playlists", ""),
            Route::Genres => ("genres", ""),
            Route::Live => ("live", ""),
            Route::Singles => ("singles", ""),
            Route::TopAlbums => ("top-albums", ""),
            Route::Album(id) => ("album", id.as_str()),
            Route::Artist(id) => ("artist", id.as_str()),
            Route::Playlist(id) => ("playlist", id.as_str()),
            Route::Genre(name) => ("genre", name.as_str()),
        };
        if rest.is_empty() {
            format!("#/{head}")
        } else {
            format!("#/{head}/{}", js_encode(rest))
        }
    }
}

/// Percent-encoding for a path part; plain on the host, where the tests run.
fn js_encode(text: &str) -> String {
    if cfg!(target_arch = "wasm32") {
        String::from(js_sys::encode_uri_component(text))
    } else {
        text.to_string()
    }
}

fn js_decode(text: &str) -> String {
    if cfg!(target_arch = "wasm32") {
        js_sys::decode_uri_component(text)
            .map(String::from)
            .unwrap_or_else(|_| text.to_string())
    } else {
        text.to_string()
    }
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// The songs the open page lists, in order.
    static LISTED: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    /// Which page is being drawn: an answer for a page left before it came is dropped.
    static DRAWING: Cell<u64> = const { Cell::new(0) };
}

pub fn session() -> Option<Session> {
    SESSION.with(|s| s.borrow().clone())
}

pub fn route() -> Route {
    Route::parse(
        &web_sys::window()
            .and_then(|w| w.location().hash().ok())
            .unwrap_or_default(),
    )
}

pub fn go(route: &Route) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(&route.hash());
    }
}

/// The page being drawn now; `current(n)` says whether it still is.
pub fn drawing() -> u64 {
    DRAWING.with(|d| {
        d.set(d.get() + 1);
        d.get()
    })
}

pub fn current(drawing: u64) -> bool {
    DRAWING.with(|d| d.get() == drawing)
}

pub fn list(songs: Vec<Value>) {
    LISTED.with(|l| *l.borrow_mut() = songs);
}

fn listed() -> Vec<Value> {
    LISTED.with(|l| l.borrow().clone())
}

/// Signed in: the window, the player, and the page the address names.
pub fn begin(session: Session) {
    SESSION.with(|s| *s.borrow_mut() = Some(session));
    shell::build();
    player::start();
    route_changed();
}

pub fn sign_in_page() {
    shell::sign_in();
}

pub fn route_changed() {
    if session().is_none() {
        return;
    }
    let route = route();
    shell::select(&route);
    pages::show(route);
}

/// Plays an album, a playlist or an artist's songs fetched by kind and id.
fn play_fetched(what: String, shuffle: bool) {
    let Some(session) = session() else { return };
    spawn_local(async move {
        let (kind, id) = what.split_once(':').unwrap_or(("", ""));
        let songs = match kind {
            "album" => api::call(&session, "getAlbum", &[("id", id)])
                .await
                .map(|v| api::list(&v["album"], "song")),
            "playlist" => api::call(&session, "getPlaylist", &[("id", id)])
                .await
                .map(|v| api::list(&v["playlist"], "entry")),
            "artist" => api::call(&session, "getTopSongs", &[("artist", id), ("count", "50")])
                .await
                .map(|v| api::list(&v["topSongs"], "song")),
            _ => Ok(Vec::new()),
        };
        match songs {
            Ok(songs) if !songs.is_empty() => player::play(songs, 0, shuffle),
            Ok(_) => shell::notice("Nothing to play."),
            Err(why) => shell::notice(&why),
        }
    });
}

/// What a click on an element naming `action` (with `argument`) does.
pub fn act(action: &str, argument: &str) {
    let index = || argument.parse::<usize>().unwrap_or(0);
    match action {
        "go" => go(&Route::parse(argument)),
        "back" => {
            let _ = web_sys::window().and_then(|w| w.history().ok()).map(|h| h.back());
        }
        "forward" => {
            let _ = web_sys::window().and_then(|w| w.history().ok()).map(|h| h.forward());
        }
        "play-row" => player::play(listed(), index(), false),
        "play-listed" => player::play(listed(), 0, false),
        "shuffle-listed" => player::play(listed(), 0, true),
        "play" => play_fetched(argument.to_string(), false),
        "shuffle" => play_fetched(argument.to_string(), true),
        "next-row" => {
            if let Some(song) = listed().get(index()).cloned() {
                player::add(vec![song], true);
                shell::notice("Playing next.");
            }
        }
        "toggle" => player::toggle(),
        "next" => player::next(),
        "previous" => player::previous(),
        "shuffle-mode" => player::toggle_shuffle(),
        "repeat-mode" => player::cycle_repeat(),
        "queue-jump" => player::jump(index()),
        "open-player" => shell::open_player(true),
        "close-player" => shell::open_player(false),
        "pane" => shell::pane(argument),
        "star" => star(argument),
        "sign-in" => sign_in_submit(),
        "sign-out" => {
            api::forget_session();
            let _ = web_sys::window().map(|w| w.location().reload());
        }
        _ => {}
    }
}

fn star(argument: &str) {
    let Some(session) = session() else { return };
    let (verb, id) = argument.split_once(':').unwrap_or(("star", argument));
    let (verb, id) = (verb.to_string(), id.to_string());
    spawn_local(async move {
        match api::call(&session, &verb, &[("id", &id)]).await {
            Ok(_) => shell::starred(&id, verb == "star"),
            Err(why) => shell::notice(&why),
        }
    });
}

fn sign_in_submit() {
    let value = |id: &str| {
        crate::dom::document()
            .get_element_by_id(id)
            .and_then(|e| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(e).ok())
            .map(|i| i.value())
            .unwrap_or_default()
    };
    let (username, password) = (value("sign-in-name"), value("sign-in-password"));
    spawn_local(async move {
        match api::sign_in(&username, &password).await {
            Ok(session) => begin(session),
            Err(why) => shell::sign_in_failed(&why),
        }
    });
}

/// What typing in an input naming `what` does.
pub fn input(what: &str, value: &str) {
    match what {
        "seek" => player::seek(value.parse::<f64>().unwrap_or(0.0) / 1000.0),
        "volume" => player::set_volume(value.parse::<f64>().unwrap_or(100.0) / 100.0),
        "search" => {
            let wanted = Route::Search(value.to_string());
            if let Some(window) = web_sys::window()
                && let Ok(history) = window.history()
            {
                // Typing replaces the search in the history rather than adding a step per key.
                let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&wanted.hash()));
            }
            pages::search(value.to_string());
        }
        _ => {}
    }
}

/// The desktop's keys: space plays or pauses, the arrows skip, Ctrl+F searches.
pub fn key(event: &web_sys::KeyboardEvent) {
    let typing = event
        .target()
        .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
        .is_some_and(|e| e.tag_name() == "INPUT");
    if typing {
        if event.key() == "Enter" && session().is_none() {
            sign_in_submit();
        }
        return;
    }
    match (event.key().as_str(), event.ctrl_key() || event.meta_key()) {
        (" ", false) => {
            event.prevent_default();
            player::toggle();
        }
        ("ArrowRight", true) => player::next(),
        ("ArrowLeft", true) => player::previous(),
        ("f", true) => {
            event.prevent_default();
            go(&Route::Search(String::new()));
        }
        ("Escape", _) => shell::open_player(false),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_name_pages_and_back() {
        for route in [
            Route::Home,
            Route::Albums,
            Route::Album("al-1".into()),
            Route::Artist("ar-1".into()),
            Route::Genre("Test Genre".into()),
            Route::Search("song a".into()),
            Route::TopAlbums,
        ] {
            assert_eq!(Route::parse(&route.hash()), route);
        }
        assert_eq!(Route::parse(""), Route::Home);
        assert_eq!(Route::parse("#/album/"), Route::Home);
        assert_eq!(Route::parse("#/nowhere"), Route::Home);
    }
}
