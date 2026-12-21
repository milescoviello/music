use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use music_core::keychain::StoredCredentials;
use music_core::models::Song;
use music_core::paths::Paths;
use music_core::settings::Settings;
use music_engine::app::App;

const LYRICS: &str = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","lyricsList":{"structuredLyrics":[
    {"lang":"eng","synced":false,"line":[{"value":"Line one"},{"value":"Line two"}]}]}}}"#;

async fn server(lyrics_asked: Arc<AtomicUsize>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let lyrics_asked = lyrics_asked.clone();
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
                let request = String::from_utf8_lossy(&buf[..took]).to_string();
                let (status, body) = if request.contains("getLyricsBySongId") {
                    lyrics_asked.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    ("200 OK", LYRICS)
                } else {
                    ("404 Not Found", r#"{"error":"no such endpoint"}"#)
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn two_panes_asking_for_the_same_song_send_one_request() {
    let lyrics_asked = Arc::new(AtomicUsize::new(0));
    let base_url = server(lyrics_asked.clone()).await;
    let dir = std::env::temp_dir().join(format!("lyrics-fetch-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
    app.use_credentials(Some(StoredCredentials {
        base_url,
        username: "tester".into(),
        password: "secret".into(),
    }));
    let song: Song = serde_json::from_str(r#"{"id":"s1","title":"Song A","artist":"Test Artist"}"#).unwrap();

    let (first, second) = tokio::join!(app.lyrics.fetch(&app, &song), app.lyrics.fetch(&app, &song));

    assert_eq!(lyrics_asked.load(Ordering::SeqCst), 1);
    assert_eq!(first.sets.len(), 1);
    assert_eq!(second.sets.len(), 1);
    assert!(!first.unanswered && !second.unanswered);
    let again = app.lyrics.fetch(&app, &song).await;
    assert_eq!(again.kept.len(), 1, "the answer was kept once");
    assert_eq!(lyrics_asked.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(dir);
}
