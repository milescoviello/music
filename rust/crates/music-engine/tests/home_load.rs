use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use music_core::cache::LibraryScope;
use music_core::keychain::StoredCredentials;
use music_core::paths::Paths;
use music_core::settings::Settings;
use music_engine::app::App;
use music_engine::home::HomeModel;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SLOW: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Delays {
    starred_ms: AtomicU64,
    recent_ms: AtomicU64,
}

fn albums(id: &str) -> String {
    format!(
        r#"{{"subsonic-response":{{"status":"ok","version":"1.16.1","albumList2":{{"album":[{{"id":"{id}","name":"Album {id}","artist":"Test Artist","year":{},"playCount":3}}]}}}}}}"#,
        music_engine::home::last_year()
    )
}

fn answer(target: &str, delays: &Delays) -> (Duration, String) {
    let after = |delay: &AtomicU64| Duration::from_millis(delay.load(Ordering::SeqCst));
    if target.contains("getStarred2") {
        let body = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","starred2":{"song":[{"id":"song","title":"Song A","artist":"Test Artist","isDir":false}]}}}"#;
        return (after(&delays.starred_ms), body.into());
    }
    for (sort, id) in [("recent", "played"), ("newest", "added"), ("frequent", "often")] {
        if target.contains(&format!("type={sort}")) {
            let delay = if sort == "recent" {
                after(&delays.recent_ms)
            } else {
                Duration::ZERO
            };
            return (delay, albums(id));
        }
    }
    (Duration::ZERO, albums("any"))
}

async fn fake_server(delays: Arc<Delays>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let delays = delays.clone();
            tokio::spawn(async move {
                let mut request = vec![0u8; 16_384];
                let read = socket.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]).to_string();
                let target = request.split(' ').nth(1).unwrap_or("/");
                let (delay, body) = answer(target, &delays);
                tokio::time::sleep(delay).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://{address}")
}

async fn app(delays: &Arc<Delays>) -> Arc<App> {
    let dir = std::env::temp_dir().join(format!("home-load-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir)), Settings::memory());
    app.use_credentials(Some(StoredCredentials {
        base_url: fake_server(delays.clone()).await,
        username: "tester".into(),
        password: "secret".into(),
    }));
    app
}

async fn load(app: &Arc<App>, shown: HomeModel) -> Vec<(Duration, HomeModel)> {
    let began = Instant::now();
    let mut steps = Vec::new();
    HomeModel::load(app, &LibraryScope::All, shown, |m| {
        steps.push((began.elapsed(), m.clone()))
    })
    .await;
    steps
}

fn first(steps: &[(Duration, HomeModel)], has: impl Fn(&HomeModel) -> bool) -> Duration {
    steps
        .iter()
        .find(|(_, m)| has(m))
        .map(|(at, _)| *at)
        .expect("never shown")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_request_holds_up_only_its_own_shelf() {
    let delays = Arc::new(Delays::default());
    delays.starred_ms.store(SLOW.as_millis() as u64, Ordering::SeqCst);
    let app = app(&delays).await;
    let steps = load(&app, HomeModel::default()).await;
    assert!(first(&steps, |m| !m.recently_played.is_empty()) < SLOW / 2);
    assert!(first(&steps, |m| !m.recently_added.is_empty()) < SLOW / 2);
    assert!(first(&steps, |m| !m.most_played.is_empty()) < SLOW / 2);
    assert!(first(&steps, |m| !m.best_of_last_year.is_empty()) < SLOW / 2);
    assert!(first(&steps, |m| !m.favorite_songs.is_empty()) >= SLOW);
    assert!(first(&steps, |m| m.has_loaded) >= SLOW, "a shelf was still loading");
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_shelves_show_at_once_and_none_goes_missing_on_the_way() {
    let delays = Arc::new(Delays::default());
    let app = app(&delays).await;
    let whole = load(&app, HomeModel::default()).await.pop().expect("a step").1;

    delays.recent_ms.store(SLOW.as_millis() as u64, Ordering::SeqCst);
    let steps = load(&app, HomeModel::default()).await;
    assert!(
        first(&steps, |m| !m.recently_played.is_empty()
            && !m.favorite_songs.is_empty())
            < SLOW / 2
    );

    for (_, step) in load(&app, whole.clone()).await {
        assert_eq!(step.recently_played.len(), whole.recently_played.len());
        assert_eq!(step.favorite_songs.len(), whole.favorite_songs.len());
        assert_eq!(step.best_of_last_year.len(), whole.best_of_last_year.len());
    }
}
