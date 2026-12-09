use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_core::paths::Paths;
use music_core::stream_cache::{Request, StreamCache};
use music_core::streaming::StreamVariant;

/// Answers `/song/<n>` with n KB of audio bytes, `/error` with a Subsonic JSON error.
fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (kind, body): (&str, Vec<u8>) = if path.starts_with("/error") {
                (
                    "application/json",
                    br#"{"subsonic-response":{"status":"failed"}}"#.to_vec(),
                )
            } else {
                let kb: usize = path.rsplit('/').next().unwrap().parse().unwrap_or(1);
                ("audio/flac", vec![7u8; kb * 1024])
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn song(id: &str) -> Song {
    Song {
        id: id.into(),
        title: format!("Test {id}"),
        suffix: Some("flac".into()),
        ..Default::default()
    }
}

#[test]
fn fetches_in_order_refuses_errors_and_evicts_the_least_used() {
    let root = std::env::temp_dir().join(format!("stream-cache-{}", std::process::id()));
    let paths = Paths::new(Some(root.join("data")), Some(root.join("caches")));
    let cache = StreamCache::new(paths);
    let landed = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = landed.clone();
    cache.set_on_cached(move |s, _| seen.lock().unwrap().push(s.id.clone()));
    let base = server();
    cache.prefetch(vec![
        Request {
            song: song("a"),
            variant: StreamVariant::Original,
            url: format!("{base}/song/100"),
        },
        Request {
            song: song("bad"),
            variant: StreamVariant::Original,
            url: format!("{base}/error"),
        },
        Request {
            song: song("b"),
            variant: StreamVariant::Original,
            url: format!("{base}/song/100"),
        },
    ]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while landed.lock().unwrap().len() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*landed.lock().unwrap(), vec!["a".to_string(), "b".to_string()]);
    assert!(cache.file("a", &StreamVariant::Original).is_some());
    assert!(cache.any_file("bad").is_none(), "an error body is never music");
    // Nothing protected any more, and room for one: the least recently used goes.
    cache.prefetch(vec![]);
    std::thread::sleep(Duration::from_millis(20));
    let _ = cache.file("b", &StreamVariant::Original);
    cache.set_max_bytes(150 * 1024);
    assert!(cache.any_file("a").is_none(), "a was used least recently");
    assert!(cache.any_file("b").is_some());
}
