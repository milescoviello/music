use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use music_core::paths::Paths;
use music_core::settings::Settings;
use music_core::sonic::Configuration;
use music_engine::app::App;
use music_engine::sonic_service::SonicService;
use url::Url;

const STATUS: &str = r#"{"tracks":1,"analysed":1,"analysing":false,"model":"m","version":1}"#;

async fn service(delay: Duration, status: &'static str, body: &'static str) -> Url {
    service_with(delay, move || (status, body)).await
}

async fn service_with(
    delay: Duration,
    answer: impl Fn() -> (&'static str, &'static str) + Send + Sync + 'static,
) -> Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let answer = Arc::new(answer);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let answer = answer.clone();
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
                tokio::time::sleep(delay).await;
                let (status, body) = answer();
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    Url::parse(&format!("http://{addr}")).unwrap()
}

fn point_at(app: &Arc<App>, base_url: Url) {
    app.sonic
        .set_configuration(app, Configuration { base_url, token: None });
}

#[tokio::test]
async fn an_overtaken_check_that_fails_does_not_undo_the_later_answer() {
    let slow = service(Duration::from_millis(400), "500 Broken", r#"{"error":"down"}"#).await;
    let answering = service(Duration::ZERO, "200 OK", STATUS).await;
    let dir = std::env::temp_dir().join(format!("sonic-status-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
    point_at(&app, slow);
    let first = {
        let app = app.clone();
        tokio::spawn(async move { app.sonic.refresh_status(&app, true).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    point_at(&app, answering);
    app.sonic.refresh_status(&app, true).await;
    assert!(app.sonic.status().is_some());
    first.await.unwrap();
    assert!(
        app.sonic.status().is_some(),
        "the slow check's failure came last and won"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_failed_first_check_is_tried_again_until_the_service_answers() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    let recovering = service_with(Duration::ZERO, move || {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            ("503 Starting", r#"{"error":"starting"}"#)
        } else {
            ("200 OK", STATUS)
        }
    })
    .await;
    let dir = std::env::temp_dir().join(format!("sonic-status-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
    point_at(&app, recovering);
    SonicService::keep_checking(&app, Duration::from_millis(50));
    let started = std::time::Instant::now();
    while app.sonic.status().is_none() && started.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(app.sonic.status().is_some(), "still unknown after the service answered");
    assert!(asked.load(Ordering::SeqCst) >= 2);
    let _ = std::fs::remove_dir_all(dir);
}
