//! The requests' state as the phone reads it: the snapshot, the monitor's lines, the
//! catalog's results and the thin actions, over a local fake request service with
//! synthetic fixtures only (AGENTS.md: the repository is public).

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use music_core::grab::{GrabAsk, Kind, Library};
use music_core::paths::Paths;
use music_core::settings::Settings;
use music_core::sonic::Configuration;
use music_engine::app::App;
use music_engine::requests_api;
use url::Url;

const LIST: &str = r#"{"items":[{"id":"a1","library":"music","kind":"song","artist":"Glass Harbor","title":"Low Tide","choose":false,"state":"downloading","progress":{"done":50,"total":200},"targets":[]}]}"#;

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

const ONE: &str = r#"{"id":"a1","library":"music","kind":"song","artist":"Glass Harbor","title":"Low Tide","choose":false,"state":"searching","targets":[]}"#;

const CATALOG: &str = r#"{"songs":[{"title":"Low Tide","artist":"Glass Harbor","artists":["Glass Harbor"],
    "album":"Salt Year","albumId":"MPREb_1","seconds":241,"videoId":"abcdefghijk","cover":null,"have":false},
   {"title":"High Water","artist":"Glass Harbor","artists":["Glass Harbor"],
    "album":"Salt Year","albumId":"MPREb_2","seconds":200,"videoId":"zyxwvutsrqpon","cover":null,"have":true}],
  "albums":[{"title":"Salt Year","artist":"Glass Harbor","artists":["Glass Harbor"],"year":"2024","type":"Album",
    "albumId":"MPREb_9","cover":null,"have":false}]}"#;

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
        ("GET", "/v1/grab/requests", _) => (200, LIST),
        ("GET", "/v1/catalog/search", _) => (200, CATALOG),
        ("GET", "/v1/grab/slskd", _) => (200, MONITOR),
        ("POST", "/v1/grab/requests", _) => (200, ONE),
        ("POST", "/v1/grab/requests/a1/retry", _) | ("POST", "/v1/grab/requests/a1/cancel", _) => (200, ONE),
        _ => (404, r#"{"error":"no such endpoint"}"#),
    }
}

fn app(base: Url) -> Arc<App> {
    let dir = std::env::temp_dir().join(format!("requests-api-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir)), Settings::memory());
    app.sonic.set_configuration(
        &app,
        Configuration {
            base_url: base.clone(),
            token: None,
        },
    );
    app
}

fn mode(value: u8) -> Arc<AtomicU8> {
    Arc::new(AtomicU8::new(value))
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
async fn the_snapshot_says_what_was_asked() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    app.grab.refresh_availability(&app, true).await;
    let snapshot = requests_api::snapshot(&app);
    assert_eq!(snapshot["available"], true);
    assert_eq!(snapshot["open_count"], 1);
    assert_eq!(snapshot["monitor_failed"], false);
    let requests = snapshot["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["id"], "a1");
    assert_eq!(requests[0]["title"], "Low Tide");
    assert_eq!(requests[0]["artist"], "Glass Harbor");
    assert_eq!(requests[0]["state"], "downloading");
    assert_eq!(requests[0]["progress"]["done"], 50);
    assert_eq!(requests[0]["progress"]["total"], 200);
}

#[tokio::test]
async fn the_monitor_says_its_lines() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    app.grab.refresh_monitor(&app).await;
    let lines = requests_api::monitor_lines(&app);
    assert_eq!(lines[0]["headline"], "Connected as someone");
    assert_eq!(lines[0]["line"], "Signed in at slskd.example");
    assert_eq!(lines[0]["sharing"], "100 files in 10 folders");
    assert_eq!(lines[0]["uploads"], "1 sending");
    assert_eq!(lines[1]["line"], "1 job following its downloads");
    assert_eq!(lines[2]["line"], "1 downloading");
    let folder = lines.iter().find(|line| line["section"] == "download").unwrap();
    assert_eq!(folder["folder"], "Salt Year");
    assert_eq!(folder["detail"], "1 of 2 files · 200 bytes of 400 bytes · 100 KB/s");
    let import = lines.iter().find(|line| line["section"] == "import").unwrap();
    assert_eq!(import["state"], "done");
    assert_eq!(import["line"], "imported · 1 file");
}

#[tokio::test]
async fn the_catalog_says_what_it_found() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    let found = requests_api::search(&app, "Glass Harbor", 12).await.unwrap();
    let songs = found["songs"].as_array().unwrap();
    assert_eq!(songs.len(), 2);
    assert_eq!(songs[0]["title"], "Low Tide");
    assert_eq!(songs[0]["artist"], "Glass Harbor");
    assert_eq!(songs[0]["have"], false);
    let albums = found["albums"].as_array().unwrap();
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0]["id"], "MPREb_9");
    assert_eq!(albums[0]["year"], "2024");
}

/// The writes go one at a time: the test-copy gate turns on and off around one test's
/// ask, and the others must not be mid-ask while it does.
async fn performing() -> tokio::sync::MutexGuard<'static, ()> {
    static PERFORM: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    PERFORM.lock().await
}

#[tokio::test]
async fn the_actions_ask_retry_and_cancel() {
    let _guard = performing().await;
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    app.grab.refresh_availability(&app, true).await;
    let ask = GrabAsk {
        kind: Kind::Song,
        artist: "Glass Harbor".into(),
        title: "Low Tide".into(),
        library: Library::Music,
        choose: false,
        album: None,
        album_id: None,
        album_too: false,
        year: None,
        tracks: None,
        length: None,
        replace: None,
        video_id: None,
    };
    let asked = requests_api::request(&app, &ask).await.unwrap();
    assert_eq!(asked["title"], "Low Tide");
    settle(&record, 2).await;
    assert!(
        record
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "POST /v1/grab/requests")
    );
    requests_api::retry(&app, "a1").await.unwrap();
    settle(&record, 4).await;
    assert!(
        record
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "POST /v1/grab/requests/a1/retry")
    );
    requests_api::cancel(&app, "a1").await.unwrap();
    settle(&record, 6).await;
    assert!(
        record
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "POST /v1/grab/requests/a1/cancel")
    );
    // An id the list doesn't know is refused, not guessed at.
    assert!(requests_api::cancel(&app, "nope").await.is_err());
}

#[tokio::test]
async fn a_test_copy_does_not_write() {
    let _guard = performing().await;
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone(), mode(0)).await;
    let app = app(base);
    app.grab.refresh_availability(&app, true).await;
    unsafe { std::env::set_var("MUSIC_TEST_COPY", "1") };
    let ask = GrabAsk {
        kind: Kind::Song,
        artist: "Glass Harbor".into(),
        title: "Low Tide".into(),
        library: Library::Music,
        choose: false,
        album: None,
        album_id: None,
        album_too: false,
        year: None,
        tracks: None,
        length: None,
        replace: None,
        video_id: None,
    };
    let error = requests_api::request(&app, &ask).await.unwrap_err();
    assert_eq!(error.to_string(), "A test copy doesn't write to the server.");
    unsafe { std::env::remove_var("MUSIC_TEST_COPY") };
    // The retry goes through once the gate is off.
    requests_api::retry(&app, "a1").await.unwrap();
    settle(&record, 2).await;
    assert!(
        record
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "POST /v1/grab/requests/a1/retry")
    );
}
