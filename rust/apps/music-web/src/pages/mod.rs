//! The pages, one for each of the desktop's sidebar sections and for an album, an artist, a
//! playlist and a genre. Each is fetched and drawn into the content area; an answer for a page
//! left before it came is dropped.

mod detail;
mod home;
mod parts;

use std::cell::RefCell;

use serde_json::Value;
use wasm_bindgen_futures::spawn_local;

use crate::api::{self, Session};
use crate::app::{self, Route};
use crate::dom::{self, El, by_id, div};
use crate::shell;

pub use home::search;

thread_local! {
    /// Every album, fetched once: the album pages filter it by kind.
    static ALBUMS: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
}

fn title_of(route: &Route) -> &'static str {
    match route {
        Route::Home => "Home",
        Route::Search(_) => "Search",
        Route::Settings => "Settings",
        Route::Artists => "Artists",
        Route::Albums => "Albums",
        Route::Compilations => "Compilations",
        Route::Soundtracks => "Soundtracks",
        Route::Tracks => "Tracks",
        Route::Favourites => "Favourites",
        Route::Playlists => "Playlists",
        Route::Genres => "Genres",
        Route::Live => "Live",
        Route::Singles => "Singles & EPs",
        Route::TopAlbums => "Top Albums",
        Route::Album(_) => "Album",
        Route::Artist(_) => "Artist",
        Route::Playlist(_) => "Playlist",
        Route::Genre(_) => "Genre",
    }
}

/// Draws the page into the content area.
pub fn show(route: Route) {
    let Some(session) = app::session() else { return };
    let drawing = app::drawing();
    shell::title(title_of(&route));
    app::list(Vec::new());
    let content = by_id("content");
    dom::replace(&content, [div("loading dim").text("Loading…")]);
    spawn_local(async move {
        let built = match &route {
            Route::Home => home::home(&session).await,
            Route::Search(query) => Ok(home::search_page(query)),
            Route::Settings => Ok(home::settings(&session)),
            Route::Favourites => home::favourites(&session).await,
            Route::Artists => artists(&session).await,
            Route::Albums => albums(&session, "Albums", |_| true).await,
            Route::Compilations => albums(&session, "Compilations", |a| a["isCompilation"] == true).await,
            Route::Soundtracks => albums(&session, "Soundtracks", |a| kind(a, "soundtrack")).await,
            Route::Live => albums(&session, "Live", |a| kind(a, "live")).await,
            Route::Singles => albums(&session, "Singles & EPs", |a| kind(a, "single") || kind(a, "ep")).await,
            Route::TopAlbums => top_albums(&session).await,
            Route::Tracks => tracks(&session).await,
            Route::Playlists => playlists(&session).await,
            Route::Genres => genres(&session).await,
            Route::Album(id) => detail::album(&session, id).await,
            Route::Artist(id) => detail::artist(&session, id).await,
            Route::Playlist(id) => detail::playlist(&session, id).await,
            Route::Genre(name) => detail::genre(&session, name).await,
        };
        if !app::current(drawing) {
            return;
        }
        match built {
            Ok(children) => dom::replace(&content, children),
            Err(why) => dom::replace(&content, [parts::empty(&format!("Could not load this page: {why}"))]),
        }
        content.set_scroll_top(0);
        if let Route::Search(query) = route {
            home::search(query);
        }
    });
}

/// Whether the album is of a release type (`live`, `soundtrack`, ...), as its tags say.
fn kind(album: &Value, wanted: &str) -> bool {
    album["releaseTypes"].as_array().is_some_and(|types| {
        types
            .iter()
            .any(|t| t.as_str().is_some_and(|t| t.eq_ignore_ascii_case(wanted)))
    })
}

/// Every album in the library, in name order.
async fn every_album(session: &Session) -> Result<Vec<Value>, String> {
    if let Some(albums) = ALBUMS.with(|a| a.borrow().clone()) {
        return Ok(albums);
    }
    let mut all = Vec::new();
    loop {
        let offset = all.len().to_string();
        let page = api::call(
            session,
            "getAlbumList2",
            &[("type", "alphabeticalByName"), ("size", "500"), ("offset", &offset)],
        )
        .await?;
        let albums = api::list(&page["albumList2"], "album");
        let done = albums.len() < 500;
        all.extend(albums);
        if done {
            break;
        }
    }
    ALBUMS.with(|a| *a.borrow_mut() = Some(all.clone()));
    Ok(all)
}

fn page_head(title: &str, count: usize, noun: &str) -> El {
    div("list-head").children([
        div("page-title").text(title),
        div("page-subtitle").text(&format!("{count} {noun}{}", if count == 1 { "" } else { "s" })),
    ])
}

async fn albums(session: &Session, title: &str, keep: impl Fn(&Value) -> bool) -> Result<Vec<El>, String> {
    let albums: Vec<Value> = every_album(session).await?.into_iter().filter(|a| keep(a)).collect();
    if albums.is_empty() {
        return Ok(vec![page_head(title, 0, "album"), parts::empty("None in the library.")]);
    }
    let cards = albums.iter().map(|a| parts::album_card(session, a));
    Ok(vec![page_head(title, albums.len(), "album"), parts::grid(cards)])
}

async fn top_albums(session: &Session) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getAlbumList2", &[("type", "frequent"), ("size", "100")]).await?;
    let albums = api::list(&answer["albumList2"], "album");
    Ok(vec![
        page_head("Top Albums", albums.len(), "album"),
        parts::grid(albums.iter().map(|a| parts::album_card(session, a))),
    ])
}

async fn artists(session: &Session) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getArtists", &[]).await?;
    let artists: Vec<Value> = api::list(&answer["artists"], "index")
        .iter()
        .flat_map(|i| api::list(i, "artist"))
        .collect();
    Ok(vec![
        page_head("Artists", artists.len(), "artist"),
        parts::grid(artists.iter().map(|a| parts::artist_card(session, a))),
    ])
}

async fn tracks(session: &Session) -> Result<Vec<El>, String> {
    let answer = api::call(
        session,
        "search3",
        &[
            ("query", ""),
            ("songCount", "500"),
            ("albumCount", "0"),
            ("artistCount", "0"),
        ],
    )
    .await?;
    let songs = api::list(&answer["searchResult3"], "song");
    let head = page_head("Tracks", songs.len(), "song");
    let rows = parts::song_rows(&songs, false, true);
    app::list(songs);
    Ok(vec![head, rows])
}

async fn playlists(session: &Session) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getPlaylists", &[]).await?;
    let playlists = api::list(&answer["playlists"], "playlist");
    Ok(vec![
        page_head("Playlists", playlists.len(), "playlist"),
        parts::grid(playlists.iter().map(|p| parts::playlist_card(session, p))),
    ])
}

async fn genres(session: &Session) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getGenres", &[]).await?;
    let genres = api::list(&answer["genres"], "genre");
    let rows = genres.iter().map(|genre| {
        let name = genre["value"].as_str().unwrap_or("").to_string();
        let route = Route::Genre(name.clone());
        dom::el("a")
            .class("list-row")
            .attr("href", &route.hash())
            .act("go", &route.hash())
            .children([
                dom::icon("grid").class("row-icon"),
                div("title").text(&name),
                div("song-meta").text(&format!(
                    "{} songs · {} albums",
                    genre["songCount"].as_u64().unwrap_or(0),
                    genre["albumCount"].as_u64().unwrap_or(0)
                )),
                dom::icon("forward").class("row-chevron"),
            ])
    });
    Ok(vec![
        page_head("Genres", genres.len(), "genre"),
        div("boxed-list").children(rows),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_album_is_of_the_kinds_its_tags_say() {
        let album = json!({"releaseTypes": ["Album", "Live"]});
        assert!(kind(&album, "live"));
        assert!(!kind(&album, "soundtrack"));
        assert!(!kind(&json!({}), "live"));
    }
}
