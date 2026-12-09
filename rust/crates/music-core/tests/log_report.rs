//! Send Logs against a local fake server: the report goes up as it is -- POST to
//! `v1/logs`, the source in `X-Log-Source`, the token when one is set, the text as the
//! body. (Swift: LogReportTests' "theReportGoesUpAsItIs".)

use music_core::sonic::{Configuration, SonicClient};
use url::Url;

/// A fake sonic service: records the whole request and answers `{"name": ...}`.
async fn fake_server(answer: &'static str) -> (Url, std::sync::Arc<std::sync::Mutex<String>>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let recorder = seen.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = vec![0u8; 65536];
            let mut total = 0;
            // Read until the headers and the body they promise have arrived.
            let wanted = loop {
                let n = socket.read(&mut buf[total..]).await.unwrap_or(0);
                if n == 0 {
                    break total;
                }
                total += n;
                let text = String::from_utf8_lossy(&buf[..total]).to_string();
                match text.find("\r\n\r\n") {
                    Some(head_end) => {
                        let headers = &text[..head_end];
                        let length: usize = headers
                            .lines()
                            .filter_map(|line| {
                                line.to_ascii_lowercase()
                                    .starts_with("content-length:")
                                    .then(|| line.trim_start_matches(|c: char| c == ' ' || c == ':').parse().ok())
                            })
                            .flatten()
                            .next()
                            .unwrap_or(0);
                        let body_start = head_end + 4;
                        if total >= body_start + length {
                            break total;
                        }
                    }
                    None => {
                        if total >= 4096 {
                            break total;
                        }
                    }
                }
            };
            *recorder.lock().unwrap() = String::from_utf8_lossy(&buf[..wanted]).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                answer.len(),
                answer
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (Url::parse(&format!("http://{addr}")).unwrap(), seen)
}

async fn settle(seen: &std::sync::Arc<std::sync::Mutex<String>>, filled: bool) {
    for _ in 0..100 {
        if (seen.lock().unwrap().len() > 0) == filled {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn the_report_goes_up_as_it_is() {
    let (base, seen) = fake_server(r#"{"name":"kept-1.txt"}"#).await;
    let client = SonicClient::new(Configuration {
        base_url: base,
        token: Some("abc".into()),
    });
    let name = client
        .send_logs("Music logs\nüñí", "linux-gentoo", std::time::Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(name, "kept-1.txt");
    settle(&seen, true).await;
    let request = seen.lock().unwrap().clone();
    assert!(request.starts_with("POST /v1/logs HTTP/1.1"), "{request}");
    assert!(
        request.to_ascii_lowercase().contains("x-log-source: linux-gentoo"),
        "{request}"
    );
    assert!(request.to_ascii_lowercase().contains("x-sonic-token: abc"), "{request}");
    assert!(request.contains("Music logs\nüñí"), "{request}");
}

#[tokio::test]
async fn without_a_token_none_is_sent() {
    let (base, seen) = fake_server(r#"{"name":"kept-2.txt"}"#).await;
    let client = SonicClient::new(Configuration {
        base_url: base,
        token: None,
    });
    client
        .send_logs("x", "ios", std::time::Duration::from_secs(5))
        .await
        .unwrap();
    settle(&seen, true).await;
    let request = seen.lock().unwrap().clone();
    assert!(!request.to_ascii_lowercase().contains("x-sonic-token"), "{request}");
}
#[tokio::test]
async fn a_piece_sent_by_itself_goes_to_the_devices_daily_file() {
    let (base, seen) = fake_server("{}").await;
    let client = SonicClient::new(Configuration {
        base_url: base,
        token: None,
    });
    client
        .send_auto_logs(
            "\n=== 12-04 08:15:02 · every 15 minutes ===\n  (nothing new)\n",
            "linux-desk-ab12",
        )
        .await
        .unwrap();
    settle(&seen, true).await;
    let request = seen.lock().unwrap().clone();
    assert!(request.starts_with("POST /v1/logs/auto HTTP/1.1"), "{request}");
    assert!(
        request.to_ascii_lowercase().contains("x-log-source: linux-desk-ab12"),
        "{request}"
    );
    assert!(request.contains("(nothing new)"), "{request}");
}
