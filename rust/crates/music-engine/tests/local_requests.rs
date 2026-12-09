//! The requests screens as the terminal's pages: built against a local fake sonic service,
//! with synthetic fixtures only (AGENTS.md: the repository is public). Each test gets its own app over its own
//! copy of the service. The fake's `mode` says how the service stands: 0 answering,
//! 1 not (health refuses), 2 answering with an empty list.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use music_core::paths::Paths;
use music_core::settings::Settings;
use music_core::sonic::Configuration;
use music_engine::app::App;
use music_engine::local;
use url::Url;

const LIST: &str = r#"{"items":[{"id":"a1","library":"music","kind":"song","artist":"Glass Harbor","title":"Low Tide","choose":false,"state":"downloading","progress":{"done":50,"total":200},"targets":[]}]}"#;

const EMPTY: &str = r#"{"items":[]}"#;

const ONE: &str = r#"{"id":"a1","library":"music","choose":false,"state":"downloading",
  "progress":{"done":50,"total":200},
  "targets":[{"key":"s000","kind":"song","artist":"Glass Harbor","title":"Low Tide","state":"downloading",
              "detail":"1 of 2 files","progress":{"done":50,"total":200},
              "copies":[{"index":0,"peer":"someone","folder":"Low Tide","tracks":1,"bytes":200,"free":true,
                         "queue":0,"speed":1000000.0,"formats":["flac"],
                         "files":[{"name":"01 Low Tide.flac","bytes":200,"seconds":241}]}]}]}"#;

const CHOOSING: &str = r#"{"id":"a2","library":"my_music","choose":true,"state":"choosing",
  "targets":[{"key":"a000","kind":"album","artist":"Glass Harbor","title":"Salt Year","state":"choosing",
              "detail":"3 lossless copies","copies":[
                {"index":0,"peer":"someone","folder":"Salt Year (2024) [FLAC]","tracks":10,"bytes":300000000,"free":true,"queue":0,"speed":0.0,"formats":["flac"],"files":[]},
                {"index":1,"peer":"other","folder":"Salt Year","tracks":10,"bytes":300000000,"free":false,"queue":2,"speed":0.0,"formats":["flac"],"files":[]}]}]}"#;

const CATALOG: &str = r#"{"songs":[{"title":"Low Tide","artist":"Glass Harbor","artists":["Glass Harbor"],
    "album":"Salt Year","albumId":"MPREb_1","seconds":241,"videoId":"abcdefghijk","cover":null,"have":false},
   {"title":"High Water","artist":"Glass Harbor","artists":["Glass Harbor"],
    "album":"Salt Year","albumId":"MPREb_2","seconds":200,"videoId":"zyxwvutsrqpon","cover":null,"have":true}],
  "albums":[{"title":"Salt Year","artist":"Glass Harbor","artists":["Glass Harbor"],"year":"2024","type":"Album",
    "albumId":"MPREb_9","cover":null,"have":false}]}"#;

const MONITOR: &str = r#"{"slskd":{"reachable":true,"state":"Connected","connected":true,"loggedIn":true,
    "server":"slskd.example","username":"someone","version":"0.21.3",
    "shares":{"files":100,"folders":10,"scanning":false,"ready":true},
    "uploads":{"sending":1,"waiting":0,"speed":0.0}},
  "running":1,
  "downloads":{"downloading":1,"queued":0,"speed":0.0,
    "folders":[{"id":"f1","user":"someone","folder":"Salt Year","state":"downloading","files":2,"filesDone":1,
                "filesFailed":0,"bytes":400,"bytesDone":200,"speed":100000.0,"job":"app-a1","items":[]}]},
  "imports":[{"id":"i1","job":"app-a1","source":"soulseek","kind":"song","artist":"Glass Harbor",
              "title":"Low Tide","library":"music","state":"done","detail":"imported","files":1,"flagged":0,
              "folder":"Music/Salt Year"}]}"#;

const SONG: &str = r#"{"subsonic-response":{"song":{"id":"s1","title":"Low Tide","artist":"Glass Harbor","album":"Salt Year","duration":241,"suffix":"mp3","track":1,"coverArt":"art-1"}}}"#;

const ALBUM: &str = r#"{"subsonic-response":{"album":{"id":"al1","name":"Salt Year","artist":"Glass Harbor","artistId":"ar1","songCount":1,"duration":241,"year":2024,"genre":"Indie","playCount":3,"song":[{"id":"s1","title":"Low Tide","album":"Salt Year","albumId":"al1","artist":"Glass Harbor","duration":241,"track":1,"suffix":"mp3"}]}}}"#;

const ARTIST: &str = r#"{"subsonic-response":{"artist":{"id":"ar1","name":"Glass Harbor","albumCount":1,"album":[{"id":"al1","name":"Salt Year","year":2024}]}}}"#;

const PLAYLIST: &str = r#"{"subsonic-response":{"playlist":{"id":"pl1","name":"Low Tide","comment":"for the beach","songCount":1,"duration":241,"entry":[{"id":"s1","title":"Low Tide","album":"Salt Year","albumId":"al1","artist":"Glass Harbor","duration":241,"track":1}]}}}"#;

const RADAR: &str = r#"{"items":[{"id":"r1","artist":"Glass Harbor","title":"High Water","type":"Single","date":"2026-12-10","upcoming":false}],"refreshing":false}"#;

const DUPES: &str = r#"{"items":[{"name":"Salt Year","artist":"Glass Harbor","alike":false,"copies":[{"albumId":"al1","name":"Salt Year","artist":"Glass Harbor","library":"music","tracks":1,"format":"MP3","size":100,"plays":1,"folder":"Salt Year","lossless":false},{"albumId":"al2","name":"Salt Year","artist":"Glass Harbor","library":"my_music","tracks":1,"format":"FLAC","size":900,"plays":0,"folder":"Salt Year","lossless":true}]}]}"#;

/// A fake request service: answers each path with its fixture and records every request
/// (`METHOD path`, then the body for a POST) in the shared list the test reads.
async fn fake_server(record: Arc<Mutex<Vec<String>>>, mode: Arc<AtomicU8>) -> Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let record = record.clone();
            let mode = mode.clone();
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
                    if let Some(position) = buf[..took].windows(4).position(|w| w == b"\r\n\r\n") {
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
                let mut parts = request.lines().next().unwrap_or("").split(' ');
                let method = parts.next().unwrap_or("GET").to_string();
                let path = parts.next().unwrap_or("/").to_string();
                let body = request.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                record.lock().unwrap().push(format!("{method} {path}"));
                if method == "POST" {
                    record.lock().unwrap().push(body);
                }
                let (status, answer) = answer(&method, &path, mode.load(Ordering::SeqCst));
                let response = format!(
                    "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    Url::parse(&format!("http://{addr}")).unwrap()
}

fn answer(method: &str, path: &str, mode: u8) -> (u16, &'static str) {
    let path = path.split('?').next().unwrap_or(path);
    match (method, path, mode) {
        ("GET", "/v1/grab/health", 1) => (200, r#"{"ok":false}"#),
        ("GET", "/v1/grab/health", _) => (200, r#"{"ok":true}"#),
        ("GET", "/v1/grab/requests", 2) => (200, EMPTY),
        ("GET", "/v1/grab/requests", _) => (200, LIST),
        ("GET", "/v1/grab/requests/a1", _) => (200, ONE),
        ("GET", "/v1/grab/requests/a2", _) => (200, CHOOSING),
        ("GET", "/v1/catalog/search", _) => (200, CATALOG),
        ("GET", "/v1/grab/slskd", _) => (200, MONITOR),
        ("GET", "/rest/getSong.view", _) => (200, SONG),
        ("GET", "/rest/getAlbum.view", _) => (200, ALBUM),
        ("GET", "/rest/getArtist.view", _) => (200, ARTIST),
        ("GET", "/rest/getPlaylist.view", _) => (200, PLAYLIST),
        ("GET", "/v1/radar", _) => (200, RADAR),
        ("GET", "/v1/library/duplicates", _) => (200, DUPES),
        ("POST", "/v1/grab/requests", _) => (200, ONE),
        ("POST", "/v1/grab/requests/a1/choose", _)
        | ("POST", "/v1/grab/requests/a1/retry", _)
        | ("POST", "/v1/grab/requests/a1/cancel", _) => (200, ONE),
        ("POST", "/v1/grab/requests/a2/choose", _) => (200, CHOOSING),
        _ => (404, r#"{"error":"no such endpoint"}"#),
    }
}

fn app(base: Url) -> Arc<App> {
    let dir = std::env::temp_dir().join(format!("local-requests-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir)), Settings::memory());
    app.sonic.set_configuration(
        &app,
        Configuration {
            base_url: base.clone(),
            token: None,
        },
    );
    // The library client the pages look songs up with, over the same fake service.
    app.client
        .write()
        .unwrap()
        .configure(Some(music_core::subsonic::Credentials {
            base_url: base,
            username: "someone".into(),
            password: "x".into(),
        }));
    app
}

fn mode(value: u8) -> Arc<AtomicU8> {
    Arc::new(AtomicU8::new(value))
}

/// The writes go one at a time: the test-copy gate turns on and off around one test's
/// ask, and the others must not be mid-ask while it does.
async fn performing() -> tokio::sync::MutexGuard<'static, ()> {
    static PERFORM: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    PERFORM.lock().await
}

async fn settle(record: &Arc<Mutex<Vec<String>>>, count: usize) {
    for _ in 0..100 {
        if record.lock().unwrap().len() >= count {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_requests_page_lists_what_was_asked() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    app.grab.refresh_availability(&app, true).await;
    let page = local::requests(&app).await;
    assert_eq!(page["title"], "Requests");
    let rows = page["sections"][0]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "Low Tide");
    assert_eq!(rows[0]["subtitle"], "Glass Harbor · Song");
    // The progress stands in the detail line, as the terminal's rows say it.
    assert!(
        rows[0]["detail"].as_str().unwrap().contains("25%"),
        "{}",
        rows[0]["detail"]
    );
    assert_eq!(rows[0]["open"], "request/a1");
    assert_eq!(rows[0]["item"]["kind"], "request");
    // And the page's own buttons.
    let actions = page["actions"].as_array().unwrap();
    assert_eq!(actions[0]["do"], "open");
    assert_eq!(actions[0]["route"], "get");
    assert_eq!(actions[1]["route"], "soulseek");
}

#[tokio::test]
async fn a_search_lists_what_can_be_got_and_asking_reaches_the_server() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let page = local::page_for(&app, "get?q=glass harbor").await.unwrap();
    let songs = page["sections"][0]["rows"].as_array().unwrap();
    assert_eq!(songs.len(), 2);
    // The one the library has says so and does nothing.
    assert_eq!(songs[1]["detail"], "In your library");
    assert!(songs[1]["do"].is_null());
    assert_eq!(songs[1]["marks"][0], "have");
    // The other offers to be got, into a library of the asker's choosing.
    let ask = &songs[0]["do"];
    assert_eq!(ask["do"], "grabAsk");
    assert_eq!(ask["label"], "Get It into Music");
    assert_eq!(ask["library"], "music");
    // Asking with that button: the server is asked for it.
    let _guard = performing().await;
    let done = local::perform(&app, ask).await.unwrap();
    settle(&record, 4).await;
    assert_eq!(done["ok"], true);
    assert_eq!(done["message"], "Asked for Low Tide");
    assert_eq!(done["open"], "request/a1");
    let record = record.lock().unwrap();
    assert!(record.contains(&"POST /v1/grab/requests".to_string()), "{record:?}");
    let body = record
        .iter()
        .find(|line| line.contains("\"kind\""))
        .cloned()
        .unwrap_or_default();
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["kind"], "song");
    assert_eq!(body["title"], "Low Tide");
    assert_eq!(body["artist"], "Glass Harbor");
    assert_eq!(body["library"], "music");
    assert_eq!(body["video_id"], "abcdefghijk");
    assert_eq!(body["length"], 241);
}

#[tokio::test]
async fn one_request_lists_its_copies_and_picking_one_reaches_the_server() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let page = local::request(&app, "a2").await;
    let rows = page["sections"][0]["rows"].as_array().unwrap();
    // The target itself, then every copy found.
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1]["title"], "Salt Year (2024) [FLAC]");
    assert!(rows[1]["detail"].as_str().unwrap().starts_with("Free to send now"));
    assert_eq!(rows[2]["title"], "Salt Year");
    assert!(rows[2]["detail"].as_str().unwrap().starts_with("Queue 2"));
    let pick = &rows[2]["do"];
    assert_eq!(pick["do"], "grabChoose");
    assert_eq!(pick["target"], "a000");
    assert_eq!(pick["copy"], 1);
    let _guard = performing().await;
    let done = local::perform(&app, pick).await.unwrap();
    settle(&record, 3).await;
    assert_eq!(done["ok"], true);
    assert_eq!(done["message"], "Getting that copy");
    let record = record.lock().unwrap();
    assert!(
        record.contains(&"POST /v1/grab/requests/a2/choose".to_string()),
        "{record:?}"
    );
}

#[tokio::test]
async fn retry_and_cancel_reach_their_paths() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let _guard = performing().await;
    let retry = serde_json::json!({ "do": "grabRetry", "request": "a1" });
    let done = local::perform(&app, &retry).await.unwrap();
    assert_eq!(done["message"], "Trying again");
    let cancel = serde_json::json!({ "do": "grabCancel", "request": "a1" });
    let done = local::perform(&app, &cancel).await.unwrap();
    settle(&record, 4).await;
    assert_eq!(done["ok"], true);
    assert_eq!(done["message"], "Cancelled");
    assert_eq!(done["open"], "requests");
    let record = record.lock().unwrap();
    assert!(
        record.contains(&"POST /v1/grab/requests/a1/retry".to_string()),
        "{record:?}"
    );
    assert!(
        record.contains(&"POST /v1/grab/requests/a1/cancel".to_string()),
        "{record:?}"
    );
}

#[tokio::test]
async fn the_soulseek_page_reports_status_and_lists() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let page = local::soulseek(&app).await;
    let facts = page["sections"][0]["rows"].as_array().unwrap();
    assert_eq!(facts[0]["title"], "Status");
    assert_eq!(facts[0]["detail"], "Connected");
    assert_eq!(facts[1]["detail"], "1");
    assert_eq!(facts[2]["detail"], "1 · 0 queued");
    assert_eq!(facts[3]["title"], "Sharing");
    assert_eq!(facts[3]["detail"], "100 files in 10 folders");
    assert_eq!(facts[4]["title"], "Uploads");
    let downloads = page["sections"][1]["rows"].as_array().unwrap();
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0]["title"], "Salt Year");
    assert_eq!(downloads[0]["detail"], "2 files · 400 bytes");
    assert_eq!(downloads[0]["open"], "request/app-a1");
    let imports = page["sections"][2]["rows"].as_array().unwrap();
    assert_eq!(imports[0]["title"], "Low Tide");
    assert_eq!(imports[0]["subtitle"], "Glass Harbor · Song");
    assert_eq!(imports[0]["open"], "request/app-a1");
}

#[tokio::test]
async fn the_pages_say_when_the_service_is_away() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(1)).await;
    let app = app(base);
    // Health says no: the pages say so, and ask for nothing.
    let page = local::page_for(&app, "get?q=anything").await.unwrap();
    assert_eq!(
        page["empty"],
        "Soulseek Needs the Server. The request service isn't answering."
    );
    app.grab.refresh_availability(&app, true).await;
    let page = local::requests(&app).await;
    assert_eq!(page["empty"], "The request service isn't answering.");
    assert!(page["sections"].is_null());
}

#[tokio::test]
async fn the_requests_page_says_when_nothing_was_asked() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(2)).await;
    let app = app(base);
    app.grab.refresh_availability(&app, true).await;
    let page = local::requests(&app).await;
    assert_eq!(
        page["empty"],
        "Nothing Asked For. Get Music finds songs and albums that aren't in your library."
    );
    let rows = page["sections"][0]["rows"].as_array().unwrap();
    assert!(rows.is_empty());
}

#[tokio::test]
async fn a_song_in_the_library_can_be_asked_for_whole_or_lossless() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let album = local::page_for(&app, "get?album=s1").await.unwrap();
    assert_eq!(album["title"], "Get the Full Album");
    assert_eq!(album["subtitle"], "Salt Year · Glass Harbor");
    let lossless = local::page_for(&app, "get?lossless=s1").await.unwrap();
    assert_eq!(lossless["title"], "Get It Lossless");
    // The lossless ask replaces the song's own file.
    let _guard = performing().await;
    let done = local::perform(&app, &lossless["actions"][0]).await.unwrap();
    settle(&record, 5).await;
    assert_eq!(done["ok"], true);
    let record = record.lock().unwrap();
    let body = record
        .iter()
        .find(|line| line.contains("\"replace\""))
        .cloned()
        .unwrap_or_default();
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["replace"], "s1");
    assert_eq!(body["kind"], "song");
}

#[tokio::test]
async fn a_test_copy_refuses_to_ask() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let page = local::page_for(&app, "get?q=glass harbor").await.unwrap();
    let ask = &page["sections"][0]["rows"][0]["do"];
    let _guard = performing().await;
    unsafe { std::env::set_var("MUSIC_TEST_COPY", "1") };
    let done = local::perform(&app, ask).await.unwrap();
    unsafe { std::env::remove_var("MUSIC_TEST_COPY") };
    assert_eq!(done["ok"], false);
    assert_eq!(done["message"], "A test copy doesn't write to the server.");
    // Nothing reached the server.
    assert!(
        !record.lock().unwrap().iter().any(|line| line.starts_with("POST")),
        "{record:?}"
    );
}

#[tokio::test]
async fn an_unknown_route_is_swifts_not_found_page() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    // As Swift's LocalPages answers a route it does not know: a page saying so.
    let page = local::page_for(&app, "bogus").await.expect("a page");
    assert_eq!(page["title"], "Not Found");
    assert_eq!(page["route"], "bogus");
    // Settings is a page of its own now.
    let settings = local::page_for(&app, "settings").await.expect("the settings page");
    assert_ne!(settings["title"], "Not Found");
}

#[tokio::test]
async fn an_album_page_lists_its_songs_and_details() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let page = local::page_for(&app, "album/al1").await.unwrap();
    assert_eq!(page["title"], "Salt Year");
    let subtitle = page["subtitle"].as_str().unwrap();
    assert!(
        subtitle.contains("Glass Harbor") && subtitle.contains("2024") && subtitle.contains("1 song"),
        "{subtitle}"
    );
    assert_eq!(page["item"]["kind"], "album");
    // The songs, numbered by their track.
    let rows = page["sections"][0]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "1  Low Tide");
    assert_eq!(rows[0]["item"]["kind"], "song");
    assert_eq!(rows[0]["item"]["albumID"], "al1");
    assert_eq!(rows[0]["do"]["do"], "playList");
    assert_eq!(rows[0]["do"]["list"], "album/al1");
    // The Details panel: the genre opens its page, the plays are counted.
    let facts = page["sections"][1]["rows"].as_array().unwrap();
    let genre = facts.iter().find(|fact| fact["title"] == "Genre").unwrap();
    assert_eq!(genre["detail"], "Indie");
    assert_eq!(genre["open"], "genre/Indie");
    let plays = facts.iter().find(|fact| fact["title"] == "Plays").unwrap();
    assert_eq!(plays["detail"], "3");
    // The album's other copy in the other library, from the service's one answer.
    let copies = page["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["title"] == "Other Copies")
        .unwrap();
    let rows = copies["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["item"]["albumID"], "al2");
    assert_eq!(rows[0]["open"], "album/al2");
    // The favourite is there, unchecked, ready to check.
    let favourite = page["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["do"] == "favourite")
        .unwrap();
    assert_eq!(favourite["label"], "Favourite");
    assert_eq!(favourite["checked"], false);
}

#[tokio::test]
async fn an_artist_page_lists_their_songs_and_albums() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let page = local::page_for(&app, "artist/ar1").await.unwrap();
    assert_eq!(page["title"], "Glass Harbor");
    assert_eq!(page["subtitle"], "1 album");
    // No chart answers, so the Top Songs come from the catalogue the detail's albums hold.
    let top = page["sections"][0]["rows"].as_array().unwrap();
    assert_eq!(top.len(), 1);
    assert_eq!(top[0]["title"], "Low Tide");
    assert_eq!(top[0]["do"]["list"], "artist/ar1/top");
    // The discography splits the way Plexamp splits it.
    let sections = page["sections"].as_array().unwrap();
    let titles: Vec<&str> = sections[1..]
        .iter()
        .filter_map(|section| section["title"].as_str())
        .collect();
    assert!(titles.contains(&"Albums"), "{titles:?}");
    let albums: Vec<&serde_json::Value> = sections[1..]
        .iter()
        .filter(|section| section["title"] == "Albums")
        .flat_map(|section| section["rows"].as_array().unwrap())
        .collect();
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0]["title"], "Salt Year");
}

#[tokio::test]
async fn a_playlist_page_lists_its_songs_and_keeps_its_actions() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let page = local::page_for(&app, "playlist/pl1").await.unwrap();
    assert_eq!(page["title"], "Low Tide");
    let subtitle = page["subtitle"].as_str().unwrap();
    assert!(
        subtitle.contains("for the beach") && subtitle.contains("1 song"),
        "{subtitle}"
    );
    let rows = page["sections"][0]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "Low Tide");
    // Each song keeps its album, so the row can open it.
    assert_eq!(rows[0]["item"]["albumID"], "al1");
    let actions = page["actions"].as_array().unwrap();
    assert!(actions.iter().any(|action| action["do"] == "pinPlaylist"));
    assert!(actions.iter().any(|action| action["do"] == "renamePlaylist"));
    assert!(actions.iter().any(|action| action["do"] == "deletePlaylist"));
    assert!(actions.iter().any(|action| action["do"] == "listRadio"));
}

#[tokio::test]
async fn a_new_release_can_be_asked_for() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    // The home page loads the radar with the model.
    let _page = local::page_for(&app, "home").await.unwrap();
    for _ in 0..100 {
        if !app.radar.items().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let items = app.radar.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "High Water");
    // The ask goes to the grab service, and the release is remembered as asked.
    let done = music_engine::local_play::perform(&app, &serde_json::json!({ "do": "getRelease", "id": "r1" }))
        .await
        .unwrap();
    assert_eq!(done["ok"], true);
    assert_eq!(done["message"], "Requested High Water");
    assert!(app.radar.is_requested("r1"));
    // An id the radar does not know fails.
    let done = music_engine::local_play::perform(&app, &serde_json::json!({ "do": "getRelease", "id": "nope" }))
        .await
        .unwrap();
    assert_eq!(done["ok"], false);
    assert_eq!(done["message"], "No such release");
    let record = record.lock().unwrap();
    assert!(
        record.iter().any(|line| line.starts_with("POST /v1/grab/requests")),
        "{record:?}"
    );
}

#[tokio::test]
async fn a_playlist_cover_is_read_and_checked() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    // No id: no such playlist.
    let done = music_engine::local_play::perform(&app, &serde_json::json!({ "do": "playlistCover" }))
        .await
        .unwrap();
    assert_eq!(done["ok"], false);
    assert_eq!(done["message"], "No such playlist");
    // A path that is not there cannot be read.
    let done = music_engine::local_play::perform(&app, &serde_json::json!({ "do": "playlistCover", "id": "pl1" }))
        .await
        .unwrap();
    assert_eq!(done["message"], "Couldn't read that file");
    // A file that is not an image is refused.
    let dir = std::env::temp_dir().join(format!("cover-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("not-an-image.png");
    std::fs::write(&path, b"this is not an image").unwrap();
    let done = music_engine::local_play::perform(
        &app,
        &serde_json::json!({ "do": "playlistCover", "id": "pl1", "text": path.to_str().unwrap() }),
    )
    .await
    .unwrap();
    assert_eq!(done["message"], "That isn't an image");
    // A real image passes the check; the app's store takes it from here.
    let mut png = Vec::new();
    image::DynamicImage::new_rgba8(1, 1)
        .save(&mut std::io::Cursor::new(&mut png), image::ImageFormat::PNG)
        .unwrap();
    let path = dir.join("cover.png");
    std::fs::write(&path, &png).unwrap();
    let done = music_engine::local_play::perform(
        &app,
        &serde_json::json!({ "do": "playlistCover", "id": "pl1", "text": path.to_str().unwrap() }),
    )
    .await
    .unwrap();
    assert_eq!(done["ok"], true);
    assert_eq!(done["message"], "Cover set");
}
