//! The requests client against a local fake sonic service: the catalog, the ask and its
//! names, the refusals, and the watch list. Synthetic fixtures only (PORT.md rule 7).

use music_core::grab::{GrabAsk, GrabRequest, Kind, Library};
use music_core::sonic::{Configuration, SonicClient};
use url::Url;

/// A fake request service: answers every request with `body` at `status`, and records
/// every request it saw (method, path, body) in the shared list the test reads.
async fn fake_server(status: u16, body: &'static str) -> (Url, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorder = seen.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = vec![0u8; 16384];
            let mut took = 0usize;
            // Read the whole request: headers first, then the body they promise.
            let mut head_end = None;
            loop {
                let n = socket.read(&mut buf[took..]).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                took += n;
                if let Some(position) = buf[..took].windows(4).position(|w| w == b"\r\n\r\n") {
                    head_end = Some(position + 4);
                    let headers = String::from_utf8_lossy(&buf[..position]).to_string();
                    let length: usize = headers
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                        .flat_map(|(_, value)| value.trim().parse::<usize>().ok())
                        .next()
                        .unwrap_or(0);
                    while took < position + 4 + length {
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
            recorder.lock().unwrap().push(request);
            let response = format!(
                "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (Url::parse(&format!("http://{addr}")).unwrap(), seen)
}

async fn settle(seen: &std::sync::Arc<std::sync::Mutex<Vec<String>>>, count: usize) {
    for _ in 0..50 {
        if seen.lock().unwrap().len() >= count {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

fn client(base: Url) -> SonicClient {
    SonicClient::new(Configuration {
        base_url: base,
        token: None,
    })
}

const CATALOG: &str = r#"{"songs":[{"title":"Low Tide","artist":"Glass Harbor","artists":["Glass Harbor"],
    "album":"Salt Year","albumId":"MPREb_1","seconds":241,"videoId":"abcdefghijk","cover":null,"have":false}],
  "albums":[{"title":"Salt Year","artist":"Glass Harbor","artists":["Glass Harbor"],"year":"2024","type":"Album",
    "albumId":"MPREb_9","cover":null,"have":false}]}"#;

const DISCOGRAPHY: &str = r#"{"artist":"Glass Harbor","albums":[{"title":"Salt Year","type":"Album","year":"2024",
    "mbid":"00000000-0000-0000-0000-000000000000","have":false},{"title":"Low Tide","type":"Single","year":"2023",
    "mbid":null,"have":true}]}"#;

const ONE_REQUEST: &str = r#"{"id":"a1","library":"music","choose":false,"state":"downloading",
  "progress":{"done":50,"total":200},
  "targets":[{"key":"s000","kind":"song","artist":"Glass Harbor","title":"Low Tide","state":"downloading",
              "detail":"1 of 2 files","progress":{"done":50,"total":200},
              "copies":[{"index":0,"peer":"someone","folder":"Low Tide","tracks":1,"bytes":200,"free":true,
                         "queue":0,"speed":1000000.0,"formats":["flac"],
                         "files":[{"name":"01 Low Tide.flac","bytes":200,"seconds":241}]}]}]}"#;

#[tokio::test]
async fn the_catalog_answers_a_search() {
    let (base, seen) = fake_server(200, CATALOG).await;
    let results = client(base).catalog_search("glass harbor", 12).await.unwrap();
    settle(&seen, 1).await;
    assert_eq!(results.songs.len(), 1);
    assert_eq!(results.songs[0].id(), "abcdefghijk");
    assert!(!results.songs[0].have);
    assert_eq!(results.albums.len(), 1);
    assert_eq!(results.albums[0].id(), "MPREb_9");
    let request = seen.lock().unwrap().first().cloned().unwrap();
    assert!(
        request.starts_with("GET /v1/catalog/search?limit=12&q=glass%20harbor"),
        "{request}"
    );
}

#[tokio::test]
async fn an_artists_records_come_with_the_musicbrainz_ids() {
    let (base, _) = fake_server(200, DISCOGRAPHY).await;
    let discography = client(base).catalog_artist("artist-1", "Glass Harbor").await.unwrap();
    assert_eq!(discography.artist.as_deref(), Some("Glass Harbor"));
    assert_eq!(discography.albums[0].id(), "00000000-0000-0000-0000-000000000000");
    assert_eq!(discography.albums[1].id(), "Low Tide");
    assert!(discography.albums[1].have);
}

#[tokio::test]
async fn health_says_whether_requests_can_be_made() {
    let (base, _) = fake_server(200, r#"{"ok":true}"#).await;
    assert!(client(base).grab_available().await);
    let (base, _) = fake_server(200, r#"{"ok":false}"#).await;
    assert!(!client(base).grab_available().await);
    // A service that answers 404 for health: not available, not an error.
    let (base, _) = fake_server(404, r#"{"error":"no such endpoint"}"#).await;
    assert!(!client(base).grab_available().await);
}

#[tokio::test]
async fn the_list_holds_the_requests_and_one_request_lists_its_copies() {
    let (base, _) = fake_server(
        200,
        r#"{"items":[{"id":"a1","library":"music","choose":false,"state":"searching","targets":[]}]}"#,
    )
    .await;
    let requests = client(base).grab_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].state, music_core::grab::GrabState::Searching);

    let (base, _) = fake_server(200, ONE_REQUEST).await;
    let request: GrabRequest = client(base).grab_request("a1").await.unwrap().unwrap();
    assert_eq!(request.targets[0].copies.len(), 1);
    assert_eq!(request.targets[0].copy_count, 1);
    assert_eq!(request.progress.as_ref().unwrap().fraction(), 0.25);
}

#[tokio::test]
async fn asking_sends_the_servers_names() {
    let (base, seen) = fake_server(200, ONE_REQUEST).await;
    let ask = GrabAsk {
        kind: Kind::Song,
        artist: "Glass Harbor".into(),
        title: "Low Tide".into(),
        library: Library::MyMusic,
        choose: true,
        album: None,
        album_id: Some("MPREb_1".into()),
        album_too: true,
        year: None,
        tracks: None,
        length: Some(241),
        replace: None,
        video_id: Some("abcdefghijk".into()),
    };
    let request = client(base).ask(&ask).await.unwrap();
    settle(&seen, 1).await;
    assert_eq!(request.state, music_core::grab::GrabState::Downloading);
    let sent = seen.lock().unwrap().first().cloned().unwrap();
    assert!(sent.starts_with("POST /v1/grab/requests"), "{sent}");
    let body = sent.split("\r\n\r\n").nth(1).unwrap();
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["kind"], "song");
    assert_eq!(body["library"], "my_music");
    assert_eq!(body["choose"], true);
    assert_eq!(body["album_too"], true);
    assert_eq!(body["video_id"], "abcdefghijk");
    assert_eq!(body["albumId"], "MPREb_1");
    assert_eq!(body["length"], 241);
    assert!(body.get("replace").is_none());
    assert!(body.get("year").is_none());
}

#[tokio::test]
async fn a_refusal_names_why_in_capitals() {
    let (base, _) = fake_server(400, r#"{"error":"already running"}"#).await;
    let ask = GrabAsk {
        kind: Kind::Album,
        artist: "Glass Harbor".into(),
        title: "Salt Year".into(),
        library: Library::Music,
        choose: false,
        album: None,
        album_id: None,
        album_too: false,
        year: Some("2024".into()),
        tracks: None,
        length: None,
        replace: None,
        video_id: None,
    };
    let error = client(base).ask(&ask).await.unwrap_err();
    assert_eq!(error.to_string(), "Already running");
    assert!(!error.is_service_wide());
}

#[tokio::test]
async fn choosing_retrying_and_cancelling_reach_their_paths() {
    let (base, seen) = fake_server(200, ONE_REQUEST).await;
    let request: GrabRequest = serde_json::from_str(ONE_REQUEST).unwrap();
    client(base.clone()).choose(&request.id, "s000", 0).await.unwrap();
    client(base.clone()).retry(&request.id).await.unwrap();
    client(base).cancel(&request.id).await.unwrap();
    settle(&seen, 3).await;
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("POST /v1/grab/requests/a1/choose"), "{}", seen[0]);
    assert!(seen[1].starts_with("POST /v1/grab/requests/a1/retry"), "{}", seen[1]);
    assert!(seen[2].starts_with("POST /v1/grab/requests/a1/cancel"), "{}", seen[2]);
    let body: serde_json::Value = serde_json::from_str(seen[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["target"], "s000");
    assert_eq!(body["choice"], 0);
}
