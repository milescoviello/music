use music_core::subsonic::{ClientError, Credentials, SubsonicClient};
use url::Url;

async fn fake_server(body: &'static str) -> (Url, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    fake_server_answering(move |_| body.to_string()).await
}

async fn fake_server_answering(
    answer: impl Fn(&str) -> String + Send + 'static,
) -> (Url, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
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
            let mut buf = vec![0u8; 8192];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let line = request.lines().next().unwrap_or("").to_string();
            let body = answer(&line);
            recorder.lock().unwrap().push(line);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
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

fn credentials(base: Url) -> Credentials {
    Credentials {
        base_url: base,
        username: "testuser".into(),
        password: "secret".into(),
    }
}

const OK: &str = r#"{"subsonic-response":{"status":"ok","v":"1.16.1"}}"#;
const REFUSED: &str = r#"{"subsonic-response":{"status":"failed","error":{"code":50,"message":"no such album"}}}"#;
const ALBUMS: &str =
    r#"{"subsonic-response":{"status":"ok","albumList2":{"album":[{"id":"a1","name":"Undertow Hours","year":2020}]}}}"#;

#[tokio::test]
async fn ping_succeeds_and_the_query_carries_the_auth() {
    let (base, seen) = fake_server(OK).await;
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials(base.clone())));
    client.ping().await.unwrap();
    settle(&seen, 1).await;
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let query = seen[0].split('?').nth(1).unwrap();
    assert!(query.contains("u=testuser"), "{query}");
    assert!(query.contains("v=1.16.1"), "{query}");
    assert!(query.contains("c=Music"), "{query}");
    assert!(query.contains("f=json"), "{query}");
    assert!(
        query.split('&').any(|p| p.starts_with("s=") && p[2..].len() == 12),
        "{query}"
    );
}

#[tokio::test]
async fn a_refusal_is_rejected_not_transport() {
    let (base, _seen) = fake_server(REFUSED).await;
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials(base)));
    let err = client.ping().await.unwrap_err();
    assert!(
        matches!(err, ClientError::Rejected(ref m) if m == "no such album"),
        "{err:?}"
    );
    assert!(!err.is_transport());
}

#[tokio::test]
async fn an_unreadable_answer_is_a_server_error() {
    let (base, _seen) = fake_server("<html>captive portal</html>").await;
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials(base)));
    let err = client.ping().await.unwrap_err();
    assert!(matches!(err, ClientError::Server(_)), "{err:?}");
}

#[tokio::test]
async fn a_decoded_payload_comes_through_its_key() {
    let (base, _seen) = fake_server(ALBUMS).await;
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials(base)));
    let albums = client.albums("newest", 100, 0, None).await.unwrap();
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0].id, "a1");
}

#[tokio::test]
async fn not_configured_is_its_own_error() {
    let client = SubsonicClient::new();
    let err = client.ping().await.unwrap_err();
    assert!(matches!(err, ClientError::NotConfigured));
}

/// The write block (AGENTS.md: a test copy never writes): with MUSIC_TEST_COPY=1, scrobbles never leave.
/// This runs in its own test binary so the env change cannot race other tests.
#[tokio::test]
async fn a_test_copy_sends_no_scrobbles() {
    // SAFETY: this integration-test binary runs this test alone.
    unsafe { std::env::set_var("MUSIC_TEST_COPY", "1") };
    let (base, seen) = fake_server(OK).await;
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials(base.clone())));
    client.scrobble("s1", true, Some(1_793_473_337_000)).await.unwrap();
    let _ = client.albums("newest", 10, 0, None).await;
    settle(&seen, 1).await;
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "only the read reached the server: {seen:?}");
    assert!(seen[0].contains("getAlbumList2"), "{:?}", seen[0]);
    unsafe { std::env::remove_var("MUSIC_TEST_COPY") };
}

#[tokio::test]
async fn the_live_server_answers_a_read() {
    let Some(base) = std::env::var("MUSIC_SERVER").ok().filter(|s| !s.is_empty()) else {
        eprintln!("MUSIC_SERVER not set; skipping");
        return;
    };
    let Some(key) = std::env::var("MUSIC_KEY").ok().filter(|s| !s.is_empty()) else {
        eprintln!("MUSIC_KEY not set; skipping");
        return;
    };
    let url = format!(
        "{}/v2/subsonic/getAlbumList2?type=newest&size=1",
        base.trim_end_matches('/')
    );
    let answer = reqwest::Client::new()
        .get(&url)
        .header("x-music-key", &key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(answer.contains("albumList2"), "{answer}");
}

fn ids_in(line: &str) -> Vec<String> {
    let address = line.split(' ').nth(1).unwrap_or("");
    let url = Url::parse("http://server").unwrap().join(address).unwrap();
    url.query_pairs()
        .filter(|(name, _)| name == "id")
        .map(|(_, id)| id.into_owned())
        .collect()
}

#[tokio::test]
async fn many_songs_come_a_hundred_per_request_in_the_order_asked() {
    let (base, seen) = fake_server_answering(|line| {
        let songs: Vec<_> = ids_in(line)
            .iter()
            .filter(|id| *id != "song-7")
            .map(|id| serde_json::json!({"id": id, "title": "Song"}))
            .collect();
        serde_json::json!({"subsonic-response": {"status": "ok", "songs": {"song": songs}}}).to_string()
    })
    .await;
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials(base)));
    let ids: Vec<String> = (0..250).map(|n| format!("song-{n}")).collect();

    let found: Vec<String> = client.songs(&ids).await.unwrap().into_iter().map(|s| s.id).collect();

    let expected: Vec<String> = ids.iter().filter(|id| *id != "song-7").cloned().collect();
    assert_eq!(found, expected);
    let mut sizes: Vec<usize> = seen.lock().unwrap().iter().map(|line| ids_in(line).len()).collect();
    sizes.sort();
    assert_eq!(sizes, [50, 100, 100]);
}

#[tokio::test]
async fn no_songs_asked_for_is_no_request() {
    let (base, seen) = fake_server(REFUSED).await;
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials(base)));
    assert!(client.songs(&[]).await.unwrap().is_empty());
    assert!(seen.lock().unwrap().is_empty());
}
