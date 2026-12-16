//! An album, an artist, a playlist and a genre, as the desktop's
//! (`music-linux/src/pages/album.rs`, `artist.rs`, `playlist.rs`): a header with the cover and
//! Play and Shuffle, then the songs, and for an artist the popular songs, the albums and the
//! biography.

use serde_json::Value;

use super::parts;
use crate::api::{self, Session};
use crate::app;
use crate::dom::{El, div};

fn text(item: &Value, key: &str) -> String {
    match &item[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn songs_line(count: usize) -> String {
    if count == 1 {
        "1 song".into()
    } else {
        format!("{count} songs")
    }
}

pub async fn album(session: &Session, id: &str) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getAlbum", &[("id", id)]).await?;
    let album = &answer["album"];
    let songs = api::list(album, "song");
    let year = album["year"]
        .as_u64()
        .filter(|y| *y > 0)
        .map(|y| y.to_string())
        .unwrap_or_default();
    let header = parts::header(
        parts::artwork(
            session,
            &text(album, "coverArt"),
            &text(album, "name"),
            600,
            "page-cover",
        ),
        if album["isCompilation"] == true {
            "Compilation"
        } else {
            "Album"
        },
        &text(album, "name"),
        &[
            text(album, "artist"),
            year,
            songs_line(songs.len()),
            parts::length(album["duration"].as_f64().unwrap_or(0.0)),
        ],
        ("play", &format!("album:{id}")),
    );
    // A compilation's songs say whose they are.
    let various = songs.iter().any(|s| s["artist"] != album["artist"]);
    let rows = parts::song_rows(&songs, true, various);
    app::list(songs);
    Ok(vec![header, rows])
}

pub async fn artist(session: &Session, id: &str) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getArtist", &[("id", id)]).await?;
    let artist = &answer["artist"];
    let name = text(artist, "name");
    let albums = api::list(artist, "album");
    let top = api::call(session, "getTopSongs", &[("artist", &name), ("count", "10")])
        .await
        .map(|t| api::list(&t["topSongs"], "song"))
        .unwrap_or_default();
    let info = api::call(session, "getArtistInfo2", &[("id", id)]).await.ok();
    let mut built = vec![parts::header(
        parts::artwork(session, &text(artist, "coverArt"), &name, 600, "page-cover round"),
        "Artist",
        &name,
        &[match albums.len() {
            1 => "1 album".to_string(),
            n => format!("{n} albums"),
        }],
        ("play", &format!("artist:{name}")),
    )];
    if !top.is_empty() {
        built.push(div("shelf-title").text("Popular"));
        built.push(parts::song_rows(&top, false, false));
    }
    if !albums.is_empty() {
        built.push(parts::shelf(
            "Albums",
            None,
            albums.iter().map(|a| parts::album_card(session, a)).collect(),
        ));
    }
    let biography = info
        .as_ref()
        .map(|i| text(&i["artistInfo2"], "biography"))
        .unwrap_or_default();
    if !biography.is_empty() {
        built.push(div("shelf-title").text("About"));
        built.push(div("biography").text(&biography));
    }
    let similar = info
        .as_ref()
        .map(|i| api::list(&i["artistInfo2"], "similarArtist"))
        .unwrap_or_default();
    if !similar.is_empty() {
        built.push(parts::shelf(
            "Similar Artists",
            None,
            similar.iter().map(|a| parts::artist_card(session, a)).collect(),
        ));
    }
    app::list(top);
    Ok(built)
}

pub async fn playlist(session: &Session, id: &str) -> Result<Vec<El>, String> {
    let answer = api::call(session, "getPlaylist", &[("id", id)]).await?;
    let playlist = &answer["playlist"];
    let songs = api::list(playlist, "entry");
    let header = parts::header(
        parts::artwork(
            session,
            &text(playlist, "coverArt"),
            &text(playlist, "name"),
            600,
            "page-cover",
        ),
        "Playlist",
        &text(playlist, "name"),
        &[
            text(playlist, "comment"),
            songs_line(songs.len()),
            parts::length(playlist["duration"].as_f64().unwrap_or(0.0)),
        ],
        ("play", &format!("playlist:{id}")),
    );
    let rows = parts::song_rows(&songs, false, true);
    app::list(songs);
    Ok(vec![header, rows])
}

pub async fn genre(session: &Session, name: &str) -> Result<Vec<El>, String> {
    let albums = api::call(
        session,
        "getAlbumList2",
        &[("type", "byGenre"), ("genre", name), ("size", "60")],
    )
    .await
    .map(|a| api::list(&a["albumList2"], "album"))?;
    let songs = api::call(session, "getSongsByGenre", &[("genre", name), ("count", "200")])
        .await
        .map(|s| api::list(&s["songsByGenre"], "song"))?;
    let mut built = vec![div("list-head").children([div("page-kind dim").text("Genre"), div("page-title").text(name)])];
    if !albums.is_empty() {
        built.push(parts::shelf(
            "Albums",
            None,
            albums.iter().map(|a| parts::album_card(session, a)).collect(),
        ));
    }
    if !songs.is_empty() {
        built.push(parts::header(
            div("hidden"),
            "",
            &songs_line(songs.len()),
            &[],
            ("play-listed", ""),
        ));
        built.push(parts::song_rows(&songs, false, true));
    }
    app::list(songs);
    Ok(built)
}
