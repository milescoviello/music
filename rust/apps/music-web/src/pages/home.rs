//! Home's shelves, Search, Favourites and Settings, as the desktop's
//! (`music-linux/src/pages/home.rs`, `search.rs`, `settings.rs`).

use std::cell::Cell;

use serde_json::Value;
use wasm_bindgen_futures::spawn_local;

use super::parts;
use crate::api::{self, Session};
use crate::app::{self, Route};
use crate::dom::{self, El, div, el};

thread_local! {
    /// Which search is the latest: a slower answer to an earlier one is dropped.
    static SEARCHING: Cell<u64> = const { Cell::new(0) };
}

async fn albums(session: &Session, kind: &str, size: &str) -> Result<Vec<Value>, String> {
    let answer = api::call(session, "getAlbumList2", &[("type", kind), ("size", size)]).await?;
    Ok(api::list(&answer["albumList2"], "album"))
}

/// The shelves: what was added, what was played lately, what is played most, and a few at random.
pub async fn home(session: &Session) -> Result<Vec<El>, String> {
    let shelves = [
        ("Recently Added", "newest", Some(Route::Albums)),
        ("Recently Played", "recent", None),
        ("Most Played", "frequent", Some(Route::TopAlbums)),
        ("Something Different", "random", None),
    ];
    let mut built = vec![div("page-title home-title").text("Home")];
    for (title, kind, all) in shelves {
        let albums = albums(session, kind, "12").await?;
        if !albums.is_empty() {
            built.push(parts::shelf(
                title,
                all.as_ref(),
                albums.iter().map(|a| parts::album_card(session, a)).collect(),
            ));
        }
    }
    Ok(built)
}

/// The search box and where its results go.
pub fn search_page(query: &str) -> Vec<El> {
    vec![
        el("input")
            .class("search-entry")
            .attr("id", "search-entry")
            .attr("type", "search")
            .attr("placeholder", "Artists, albums and songs")
            .attr("value", query)
            .attr("data-input", "search")
            .attr("autofocus", ""),
        div("search-results").attr("id", "search-results"),
    ]
}

/// Searches and shows what was found, under the search box.
pub fn search(query: String) {
    let Some(session) = app::session() else { return };
    let mine = SEARCHING.with(|s| {
        s.set(s.get() + 1);
        s.get()
    });
    let Some(target) = dom::document().get_element_by_id("search-results") else {
        return;
    };
    if query.trim().is_empty() {
        dom::replace(&target, [parts::empty("Type to search the library.")]);
        return;
    }
    spawn_local(async move {
        let answer = api::call(
            &session,
            "search3",
            &[
                ("query", &query),
                ("artistCount", "12"),
                ("albumCount", "12"),
                ("songCount", "40"),
            ],
        )
        .await;
        if SEARCHING.with(|s| s.get()) != mine {
            return;
        }
        let Ok(answer) = answer else {
            dom::replace(&target, [parts::empty("The search did not answer.")]);
            return;
        };
        let found = &answer["searchResult3"];
        let (artists, albums, songs) = (
            api::list(found, "artist"),
            api::list(found, "album"),
            api::list(found, "song"),
        );
        let mut shown = Vec::new();
        if !artists.is_empty() {
            shown.push(parts::shelf(
                "Artists",
                None,
                artists.iter().map(|a| parts::artist_card(&session, a)).collect(),
            ));
        }
        if !albums.is_empty() {
            shown.push(parts::shelf(
                "Albums",
                None,
                albums.iter().map(|a| parts::album_card(&session, a)).collect(),
            ));
        }
        if !songs.is_empty() {
            shown.push(div("shelf-title").text("Songs"));
            shown.push(parts::song_rows(&songs, false, true));
        }
        if shown.is_empty() {
            shown.push(parts::empty("Nothing found."));
        }
        app::list(songs);
        dom::replace(&target, shown);
    });
}

/// What is starred: songs, albums and artists.
pub async fn favourites(session: &Session) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getStarred2", &[]).await?;
    let found = &answer["starred2"];
    let (songs, albums, artists) = (
        api::list(found, "song"),
        api::list(found, "album"),
        api::list(found, "artist"),
    );
    let mut built = vec![div("page-title").text("Favourites")];
    if !artists.is_empty() {
        built.push(parts::shelf(
            "Artists",
            None,
            artists.iter().map(|a| parts::artist_card(session, a)).collect(),
        ));
    }
    if !albums.is_empty() {
        built.push(parts::shelf(
            "Albums",
            None,
            albums.iter().map(|a| parts::album_card(session, a)).collect(),
        ));
    }
    if !songs.is_empty() {
        built.push(
            div("shelf-head").children([
                div("shelf-title").text(&format!("Songs · {}", songs.len())),
                el("button")
                    .class("pill")
                    .act("play-listed", "")
                    .children([dom::icon("play"), el("span").text("Play")]),
            ]),
        );
        built.push(parts::song_rows(&songs, false, true));
    }
    if songs.is_empty() && albums.is_empty() && artists.is_empty() {
        built.push(parts::empty(
            "Nothing starred yet: the heart on a song, album or artist stars it.",
        ));
    }
    app::list(songs);
    Ok(built)
}

/// Who is signed in, and signing out.
pub fn settings(session: &Session) -> Vec<El> {
    vec![
        div("page-title").text("Settings"),
        div("boxed-list").children([
            div("list-row").children([
                div("title").text("Signed in as"),
                div("song-meta").text(&session.username),
            ]),
            div("list-row").children([
                div("title").text("Sign out of this browser"),
                el("button")
                    .class("pill destructive")
                    .act("sign-out", "")
                    .text("Sign Out"),
            ]),
        ]),
        div("page-subtitle settings-note")
            .text("Playback, queue and lyrics run here in the browser; the library is the server's."),
    ]
}
