//! With one library chosen, what the server answers from every library is kept to it: against
//! a local fake server whose similar songs and artist span two libraries, and whose
//! Navidrome API says which songs and albums are in which -- synthetic fixtures only
//! (AGENTS.md: the repository is public).

use std::sync::Arc;

use music_core::cache::LibraryScope;
use music_core::keychain::StoredCredentials;
use music_core::models::{Album, ArtistDetail, MusicFolder, Song};
use music_core::paths::Paths;
use music_core::settings::Settings;
use music_engine::app::App;
use music_engine::similar_lists::{self, SimilarKind};
use music_engine::station_service;

/// In library 1: the song "mine" and the album "album-mine". The rest is library 2's.
const IN_LIBRARY_ONE: &[&str] = &["mine", "album-mine"];

const SIMILAR: &str = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","similarSongs2":{"song":[
    {"id":"mine","title":"Song A","artist":"Test Artist","isDir":false},
    {"id":"theirs","title":"Song B","artist":"Test Artist","isDir":false}]}}}"#;

fn answer(method: &str, target: &str) -> (u16, String) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let ids: Vec<&str> = query.split('&').filter_map(|pair| pair.strip_prefix("id=")).collect();
    let library_one = query.split('&').any(|pair| pair == "library_id=1");
    match (method, path) {
        ("POST", "/auth/login") => (200, r#"{"token":"test-token"}"#.into()),
        ("GET", "/api/song") | ("GET", "/api/album") => {
            let rows: Vec<String> = ids
                .iter()
                .filter(|id| IN_LIBRARY_ONE.contains(id) == library_one)
                .map(|id| format!(r#"{{"id":"{id}"}}"#))
                .collect();
            (200, format!("[{}]", rows.join(",")))
        }
        ("GET", p) if p.contains("getSimilarSongs2") => (200, SIMILAR.into()),
        _ => (404, r#"{"error":"no such endpoint"}"#.into()),
    }
}

async fn fake_server() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = vec![0u8; 65536];
                let mut took = 0usize;
                loop {
                    let n = socket.read(&mut buf[took..]).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    took += n;
                    if let Some(end) = buf[..took].windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&buf[..end]).to_string();
                        let length: usize = headers
                            .lines()
                            .filter_map(|line| line.split_once(':'))
                            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .flat_map(|(_, value)| value.trim().parse::<usize>().ok())
                            .next()
                            .unwrap_or(0);
                        while took < end + 4 + length {
                            let n = socket.read(&mut buf[took..]).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            took += n;
                        }
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&buf[..took]).to_string();
                let mut parts = request.lines().next().unwrap_or("").split(' ');
                let method = parts.next().unwrap_or("GET").to_string();
                let target = parts.next().unwrap_or("/").to_string();
                let (status, body) = answer(&method, &target);
                let response = format!(
                    "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    format!("http://{addr}")
}

async fn app() -> Arc<App> {
    let base = fake_server().await;
    let dir = std::env::temp_dir().join(format!("one-library-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir)), Settings::memory());
    app.use_credentials(Some(StoredCredentials {
        base_url: base,
        username: "tester".into(),
        password: "secret".into(),
    }));
    // The server's two libraries, as `getMusicFolders` would list them.
    app.scope.adopt(&[
        MusicFolder {
            id: 1,
            name: "Library One".into(),
        },
        MusicFolder {
            id: 2,
            name: "Library Two".into(),
        },
    ]);
    app
}

fn library_one() -> LibraryScope {
    LibraryScope::Folder {
        id: 1,
        name: "Library One".into(),
    }
}

fn seed() -> Song {
    Song {
        id: "seed".into(),
        title: "Song S".into(),
        ..Default::default()
    }
}

fn related(lists: &[(SimilarKind, Vec<Song>)]) -> Vec<String> {
    lists
        .iter()
        .find(|(kind, _)| *kind == SimilarKind::Related)
        .map(|(_, songs)| songs.iter().map(|s| s.id.clone()).collect())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn similar_songs_keep_to_the_library_chosen() {
    let app = app().await;
    app.set_library_scope(&library_one());
    let lists = similar_lists::lists(&app, &seed(), 10).await;
    assert_eq!(
        related(&lists),
        ["mine"],
        "the other library's similar song is left out"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_both_libraries_nothing_is_left_out() {
    let app = app().await;
    app.set_library_scope(&LibraryScope::All);
    let lists = similar_lists::lists(&app, &seed(), 10).await;
    assert_eq!(related(&lists), ["mine", "theirs"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_artists_page_shows_the_library_chosens_albums() {
    let app = app().await;
    let album = |id: &str| Album {
        id: id.into(),
        name: format!("Album {id}"),
        ..Default::default()
    };
    let artist = ArtistDetail {
        id: "artist".into(),
        name: "Test Artist".into(),
        cover_art: None,
        artist_image_url: None,
        album_count: Some(2),
        starred: None,
        album: Some(vec![album("album-mine"), album("album-theirs")]),
    };
    let kept = station_service::artist_in_scope(&app, artist, &library_one()).await;
    let ids: Vec<String> = kept.album.unwrap_or_default().into_iter().map(|a| a.id).collect();
    assert_eq!(ids, ["album-mine"]);
}
