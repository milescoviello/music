//! The music videos' side of the engine, against a local fake sonic service: YouTube's
//! results, the song's match, the hand pick and the automatic one -- synthetic fixtures
//! only (AGENTS.md: the repository is public).

use std::sync::{Arc, Mutex};

use music_core::models::Song;
use music_core::paths::Paths;
use music_core::settings::Settings;
use music_core::sonic::Configuration;
use music_core::video::VideoQuality;
use music_engine::app::App;
use url::Url;

const SEARCH: &str = r#"{"items":[
    {"id":"AbCdEfGhIj0","title":"Glass Harbor - Low Tide","channel":"GlassHarborVEVO","duration":241.0,"verified":true,"views":1200,"artist":"Glass Harbor","song":"Low Tide"},
    {"id":"XyZaBcDeFg1","title":"Glass Harbor - High Water","channel":"GlassHarborVEVO","duration":200.0}]}"#;

const MATCH: &str = r#"{"video":{"id":"AbCdEfGhIj0","title":"Glass Harbor - Low Tide","channel":"Glass Harbor","duration":241.0},"manual":false,"offset":0.0}"#;

const CHOSEN: &str = r#"{"video":{"id":"AbCdEfGhIj0","title":"Glass Harbor - Low Tide","channel":"Glass Harbor","duration":241.0},"manual":true,"offset":0.0}"#;

const STREAMS: &str = r#"{"id":"AbCdEfGhIj0","title":"Low Tide","channel":"Glass Harbor","duration":241.0,"width":1920,"height":1080,
    "video":"v1/video/AbCdEfGhIj0/137.mp4","audio":"v1/video/AbCdEfGhIj0/251.webm","audioCodec":"opus"}"#;

const STATUS: &str = r#"{"tracks":1,"analysed":1,"analysing":false,"model":"m","version":1}"#;

/// A fake video service: answers each path with its fixture and records every request
/// (`METHOD path`, then the body for a write) in the shared list the test reads.
async fn fake_server(record: Arc<Mutex<Vec<String>>>) -> Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let record = record.clone();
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
                if method != "GET" {
                    record.lock().unwrap().push(body);
                }
                let (status, answer) = answer(&method, &path);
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

fn answer(method: &str, path: &str) -> (u16, &'static str) {
    let path = path.split('?').next().unwrap_or(path);
    match (method, path) {
        ("GET", "/v1/status") => (200, STATUS),
        ("GET", "/v1/video/search") => (200, SEARCH),
        ("GET", "/v1/video/match") => (200, MATCH),
        ("PUT", "/v1/video/match") => (200, CHOSEN),
        ("DELETE", "/v1/video/match") => (200, ""),
        ("GET", "/v1/video/AbCdEfGhIj0/streams") => (200, STREAMS),
        _ => (404, r#"{"error":"no such endpoint"}"#),
    }
}

fn app(base: Url) -> Arc<App> {
    let dir = std::env::temp_dir().join(format!("video-service-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir)), Settings::memory());
    app.sonic.set_configuration(
        &app,
        Configuration {
            base_url: base,
            token: None,
        },
    );
    app
}

fn song() -> Song {
    Song {
        id: "s1".into(),
        title: "Low Tide".into(),
        artist: Some("Glass Harbor".into()),
        ..Default::default()
    }
}

async fn available(app: &Arc<App>) {
    app.sonic.refresh_status(app, true).await;
}

#[tokio::test]
async fn a_search_lists_what_youtube_has() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    available(&app).await;
    let found = app.video.search(&app, "glass harbor").await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].id, "AbCdEfGhIj0");
    assert_eq!(found[0].artist.as_deref(), Some("Glass Harbor"));
    assert_eq!(found[0].subtitle(), "GlassHarborVEVO · 4:01");
}

#[tokio::test]
async fn candidates_offers_a_search_or_a_pasted_link() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    available(&app).await;
    let song = song();
    // With nothing typed, the song's own words are the search.
    let found = app.video.candidates(&app, &song, None).await;
    assert_eq!(found.len(), 2);
    // A pasted link is that one video, from the service's own streams.
    let one = app
        .video
        .candidates(&app, &song, Some("https://youtu.be/AbCdEfGhIj0"))
        .await;
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].id, "AbCdEfGhIj0");
    assert_eq!(one[0].title, "Low Tide");
    assert_eq!(one[0].duration, Some(241.0));
}

#[tokio::test]
async fn a_hand_pick_is_remembered_and_the_automatic_one_returns() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    available(&app).await;
    let song = song();
    let found = app.video.find(&app, &song, true).await;
    assert!(matches!(found, music_engine::video_service::Lookup::Found(_)));
    // The hand pick: the service keeps it, and the song's video is the chosen one.
    let video = found.video().cloned().unwrap();
    let _guard = picking().await;
    assert!(app.video.choose(&app, &song, &video).await);
    {
        let record = record.lock().unwrap();
        assert!(record.contains(&"PUT /v1/video/match".to_string()), "{record:?}");
    }
    let lookup = app.video.lookup(&song.id).unwrap();
    assert!(matches!(lookup, music_engine::video_service::Lookup::Found(ref m) if m.manual));
    // Back to the automatic: the pick is reset and found again.
    assert!(app.video.use_automatic(&app, &song).await);
    let record = record.lock().unwrap();
    assert!(
        record.iter().any(|line| line.starts_with("DELETE /v1/video/match")),
        "{record:?}"
    );
    let lookup = app.video.lookup(&song.id).unwrap();
    assert!(matches!(lookup, music_engine::video_service::Lookup::Found(ref m) if !m.manual));
}

/// The picks go one at a time: the test-copy gate turns on and off around one test's
/// pick, and the others must not be mid-pick while it does.
async fn picking() -> tokio::sync::MutexGuard<'static, ()> {
    static PICK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    PICK.lock().await
}

#[tokio::test]
async fn a_test_copy_refuses_the_pick() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    available(&app).await;
    let song = song();
    let video = music_core::video::Video {
        id: "AbCdEfGhIj0".into(),
        title: "t".into(),
        channel: "c".into(),
        duration: None,
        verified: None,
        views: None,
        artist: None,
        song: None,
    };
    let _guard = picking().await;
    unsafe { std::env::set_var("MUSIC_TEST_COPY", "1") };
    let chosen = app.video.choose(&app, &song, &video).await;
    let automatic = app.video.use_automatic(&app, &song).await;
    unsafe { std::env::remove_var("MUSIC_TEST_COPY") };
    assert!(!chosen);
    assert!(!automatic);
    // Nothing reached the server.
    assert!(
        !record
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.starts_with("PUT") || line.starts_with("DELETE")),
        "{record:?}"
    );
}

#[tokio::test]
async fn the_search_says_nothing_when_the_service_is_away() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    // No status check yet: the service has not answered.
    assert!(app.video.search(&app, "glass harbor").await.is_none());
}

#[tokio::test]
async fn the_quality_is_remembered() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    app.video.set_quality(&app, VideoQuality::P720);
    assert_eq!(app.video.quality(), VideoQuality::P720);
    assert_eq!(app.settings.int("video.quality"), Some(720));
    app.video.set_quality(&app, VideoQuality::Auto);
    assert_eq!(app.video.quality(), VideoQuality::Auto);
    assert_eq!(app.settings.int("video.quality"), Some(0));
}

/// A result whose streams the service does not name: resolving it fails at once (the
/// fake answers its streams path with a 404), and the watch says so.
#[tokio::test]
async fn a_watch_that_cannot_resolve_says_why() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    available(&app).await;
    let found = app.video.search(&app, "glass harbor").await.unwrap();
    // The second result has no streams endpoint on the fake, so it cannot be resolved.
    let video = found.into_iter().nth(1).unwrap();
    app.video.watch(&app, &video).await;
    assert_eq!(app.video.watching().unwrap().id, video.id);
    assert!(app.video.watch_error().is_some());
    let progress = app.video.progress();
    assert!(!progress.is_waiting);
    assert!(!progress.is_playing);
    // Closing clears the watch state.
    app.video.stop_watching(&app);
    assert!(app.video.watching().is_none());
    assert!(app.video.current().is_none());
}

/// The result that does resolve: the watch is kept and waits while the streams open.
#[tokio::test]
async fn a_watch_is_remembered_while_it_opens() {
    let record: Arc<Mutex<Vec<String>>> = Default::default();
    let base = fake_server(record.clone()).await;
    let app = app(base);
    available(&app).await;
    let found = app.video.search(&app, "glass harbor").await.unwrap();
    let video = found.into_iter().next().unwrap();
    app.video.watch(&app, &video).await;
    assert_eq!(app.video.watching().unwrap().id, "AbCdEfGhIj0");
    let progress = app.video.progress();
    assert!(progress.is_waiting);
    assert_eq!(progress.duration, 241.0);
    // Closing it stops the streams being opened and clears the watch.
    app.video.stop_watching(&app);
    assert!(app.video.watching().is_none());
    assert!(app.video.current().is_none());
}
