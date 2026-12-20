//! A track's analysis is there offline: kept with its download (apart from the copies in
//! Caches, which are trimmed), moved there when the track is downloaded after its copy was
//! kept, and with the server out of reach, a copy made on this device before stands in.
//! Against a local fake service and a closed port.

use std::sync::Arc;
use std::time::Duration;

use music_core::analysis::{AnalysisStore, Fetched};
use music_core::models::Song;
use music_core::paths::Paths;
use music_core::settings::Settings;
use music_core::sonic::Configuration;
use music_engine::app::App;
use music_engine::track_analyses::TrackAnalyses;
use url::Url;

const ANALYSIS: &str = r#"{"version":3,"duration":12.5,"loudness":{"integrated":-9.5,"range":4.0,"truePeak":-0.3,"samplePeak":-0.5,"rms":-12.0},"levels":[-40.0,-12.0],"tempo":{"bpm":120.0,"confidence":3.9,"beats":[0.5,1.0],"downbeats":[0.5],"meter":4},"key":{"tonic":"A","scale":"minor","strength":0.8},"chords":[{"start":0.0,"end":2.0,"label":"Am"}],"sections":[{"start":0.0,"end":12.5,"group":"A","name":"section"}],"novelty":{"rate":2.0,"values":[0.0]},"energy":{"rate":2.0,"values":[-20.0]},"spectrogram":{"bands":2,"rate":4.0,"lowHz":40.0,"highHz":11000.0,"floorDb":-80.0,"ceilingDb":0.0,"data":"AP8="},"vocals":{"share":0.5,"spans":[{"start":3.0,"end":6.0}],"instrumental":false},"tags":[{"name":"rock","score":0.4}],"fingerprint":{"rate":43.07,"data":"AQAAAA=="},"summary":{"brightness":2000.0,"stereoWidth":0.2,"tuning":-3.0,"silenceAtStart":0.1,"silenceAtEnd":0.2,"intro":null,"outro":null,"peakToLoudness":9.2,"crest":11.5,"energy":0.5,"pitchClasses":[1.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.5,0.0,0.0]}}"#;

/// Answers every request with the analysis above, until the handle is aborted.
async fn service() -> (Url, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = vec![0u8; 8192];
                let mut took = 0;
                while !buf[..took].windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf[took..]).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => took += n,
                    }
                }
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ANALYSIS}",
                    ANALYSIS.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (Url::parse(&format!("http://{addr}")).unwrap(), serving)
}

/// An address nothing listens on.
async fn closed() -> Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    Url::parse(&format!("http://{addr}")).unwrap()
}

fn app() -> (Arc<App>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("offline-analysis-{}", uuid::Uuid::new_v4()));
    (
        App::with(
            Paths::new(Some(dir.join("data")), Some(dir.join("caches"))),
            Settings::memory(),
        ),
        dir,
    )
}

fn point_at(app: &Arc<App>, base_url: &Url) {
    app.sonic.set_configuration(
        app,
        Configuration {
            base_url: base_url.clone(),
            token: None,
        },
    );
}

fn download(app: &Arc<App>, id: &str) {
    let song = Song {
        id: id.to_string(),
        title: "Song A".to_string(),
        suffix: Some("flac".to_string()),
        ..Song::default()
    };
    let file = app.paths.media.join(format!("{id}.flac"));
    let mut bytes = b"fLaC".to_vec();
    bytes.resize(4096, 0);
    std::fs::write(&file, bytes).unwrap();
    app.downloads.lock().unwrap().adopt(&song, &file);
    assert!(app.downloads_center.is_downloaded_id(app, id));
}

#[tokio::test]
async fn a_downloads_analysis_is_kept_with_it_and_read_offline() {
    let (app, dir) = app();
    let (online, serving) = service().await;
    point_at(&app, &online);
    download(&app, "song-a");

    let fetched = app.sonic.analysis(&app, "song-a").await.unwrap();
    assert!(matches!(fetched, Fetched::Server(_)));
    assert!(app.sonic.downloads_analyses(&app).has("song-a"));
    assert!(!AnalysisStore::for_server(&app.paths.caches, online.as_str()).has("song-a"));

    serving.abort();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let fetched = app.sonic.analysis(&app, "song-a").await.unwrap();
    assert!(matches!(fetched, Fetched::Kept(_)));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_copy_kept_in_caches_moves_to_the_download() {
    let (app, dir) = app();
    let (online, _serving) = service().await;
    point_at(&app, &online);
    let fetched = app.sonic.analysis(&app, "song-b").await.unwrap();
    assert!(matches!(fetched, Fetched::Server(_)));
    let caches = AnalysisStore::for_server(&app.paths.caches, online.as_str());
    assert!(caches.has("song-b"));

    download(&app, "song-b");
    assert!(
        !app.sonic.has_analysis(&app, "song-b"),
        "the copy is not with the download yet"
    );
    app.sonic.analysis(&app, "song-b").await.unwrap();
    assert!(app.sonic.has_analysis(&app, "song-b"));
    assert!(!caches.has("song-b"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn out_of_reach_a_copy_made_here_before_stands_in() {
    let (app, dir) = app();
    let offline = closed().await;
    point_at(&app, &offline);
    let analysis = serde_json::from_str(ANALYSIS).unwrap();
    app.sonic.made_here(&app).keep("song-c", &analysis).unwrap();

    TrackAnalyses::request(&app, "song-c");
    let mut waited = Duration::ZERO;
    while app.track_analyses.get("song-c").is_none() && waited < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(50)).await;
        waited += Duration::from_millis(50);
    }
    let held = app
        .track_analyses
        .get("song-c")
        .expect("something is held for the track");
    assert!(matches!(*held, Fetched::Here(_)));
    assert!(!app.track_analyses.failed("song-c"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_servers_analysis_replaces_one_made_here() {
    let (app, dir) = app();
    let (online, _serving) = service().await;
    point_at(&app, &online);
    let analysis = serde_json::from_str(ANALYSIS).unwrap();
    app.sonic.made_here(&app).keep("song-d", &analysis).unwrap();
    TrackAnalyses::hold_here(&app, "song-d", analysis);
    TrackAnalyses::request(&app, "song-d");
    let mut waited = Duration::ZERO;
    while !app
        .track_analyses
        .get("song-d")
        .is_some_and(|held| matches!(*held, Fetched::Server(_)))
        && waited < Duration::from_secs(10)
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
        waited += Duration::from_millis(50);
    }
    let held = app.track_analyses.get("song-d").expect("held");
    assert!(matches!(*held, Fetched::Server(_)), "still the one made here");
    let _ = std::fs::remove_dir_all(dir);
}
