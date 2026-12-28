use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;

/// A raw HTTP/1.1 request over a fresh connection, as any client sends it.
fn request(port: u16, raw: &str) -> (u16, Vec<String>, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    stream.write_all(raw.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    eprintln!("raw response: {:?}", &text[..text.len().min(200)]);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let headers: Vec<String> = lines.map(str::to_string).collect();
    (code, headers, body.to_string())
}

fn post(port: u16, path: &str, body: &str, token: Option<&str>) -> (u16, Vec<String>, String) {
    let mut raw = format!(
        "POST {} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n",
        path,
        body.len()
    );
    if let Some(token) = token {
        raw.push_str(&format!("Authorization: Bearer {}\r\n", token));
    }
    raw.push_str("\r\n");
    raw.push_str(body);
    request(port, &raw)
}

fn get(port: u16, path: &str, token: Option<&str>) -> (u16, Vec<String>, String) {
    let mut raw = format!("GET {} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n", path);
    if let Some(token) = token {
        raw.push_str(&format!("Authorization: Bearer {}\r\n", token));
    }
    raw.push_str("\r\n");
    request(port, &raw)
}

struct Recorder;
use crate::remote::server::Player as _Player;
impl _Player for Recorder {
    fn queue(&self) -> crate::queue::PlaybackQueue {
        crate::queue::PlaybackQueue::default()
    }
    fn is_playing(&self) -> bool {
        false
    }
    fn is_buffering(&self) -> bool {
        false
    }
    fn play(&self, _h: bool) {}
    fn pause(&self) {}
    fn next(&self) {}
    fn previous(&self) {}
    fn seek(&self, _s: f64) {}
    fn skip(&self, _b: f64) {}
    fn set_speed(&self, _v: f32) {}
    fn start_over(&self) {}
    fn play_songs(
        &self,
        _s: Vec<crate::models::Song>,
        _i: usize,
        _src: &str,
        _sh: bool,
        _at: f64,
        _st: Option<crate::stations::Station>,
    ) {
    }
    fn adopt(
        &self,
        _s: Vec<crate::models::Song>,
        _id: &str,
        _pos: f64,
        _src: &str,
        _st: Option<crate::stations::Station>,
    ) {
    }
    fn play_next(&self, _s: Vec<crate::models::Song>) {}
    fn add_to_up_next(&self, _s: Vec<crate::models::Song>) {}
    fn append(&self, _s: Vec<crate::models::Song>) {}
    fn jump(&self, _i: usize) {}
    fn remove_from_queue(&self, _i: usize) {}
    fn move_in_queue(&self, _f: usize, _t: usize) {}
    fn clear_queue(&self) {}
    fn toggle_shuffle(&self) {}
    fn cycle_repeat(&self) {}
    fn volume(&self) -> f64 {
        1.0
    }
    fn set_volume(&self, _v: f64) {}
    fn remote_state(&self) -> crate::remote::RemoteState {
        crate::remote::RemoteState::default()
    }
    fn last_saved_at(&self) -> Option<crate::dates::Date> {
        None
    }
    fn release(&self, _to: Option<&str>) {}
}

pub(crate) fn server(
    dir: &std::path::Path,
    on_pairing: Option<Arc<dyn Fn(Option<crate::remote::server::Pairing>) + Send + Sync>>,
) -> ControlServer {
    ControlServer {
        id: "test-id".into(),
        name: std::sync::RwLock::new("TestHost".into()),
        addresses: vec!["192.0.2.10".into()],
        devices_path: dir.join(".remote-devices.json"),
        state: Arc::new(std::sync::Mutex::new(crate::remote::server::ServerState::load(
            &dir.join(".remote-devices.json"),
        ))),
        local_token: "local-tok".into(),
        player: Arc::new(Recorder),
        registry: Arc::new(Registry::new()),
        on_paired: None,
        on_pairing,
        local_route: None,
        on_local_quit: None,
        uplink: Default::default(),
    }
}

async fn start(server: Arc<ControlServer>) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = router(server).into_make_service_with_connect_info::<std::net::SocketAddr>();
    let _handle = tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            eprintln!("serve error: {:?}", error);
        }
    });
    // Let the server task start before the first request.
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_whole_pairing_and_command_flow() {
    let dir = std::env::temp_dir().join(format!("remote-http-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let codes: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let capture = codes.clone();
    let cleared = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cleared_by = cleared.clone();
    let on_pairing: Arc<dyn Fn(Option<crate::remote::server::Pairing>) + Send + Sync> =
        Arc::new(move |pairing: Option<crate::remote::server::Pairing>| match pairing {
            Some(pairing) => {
                assert_eq!(pairing.code.len(), 6);
                capture.lock().unwrap().push(pairing.code);
            }
            // The code goes from the screen once it has done its job.
            None => {
                cleared_by.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
    let port = start(Arc::new(server(&dir, Some(on_pairing)))).await;

    // Info, unauthenticated.
    let (code, _headers, body) = get(port, "/v1/info", None);
    assert_eq!(code, 200);
    let info: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["id"], "test-id");
    assert_eq!(info["name"], "TestHost");
    assert_eq!(info["version"], 1);

    // A command without a token is refused.
    let (code, _, _) = post(port, "/v1/command", r#"{"action":"play"}"#, None);
    assert_eq!(code, 401);

    // Pairing: request, then the code confirms.
    let (code, _, _) = post(port, "/v1/pair/request", r#"{"device":"iPhone"}"#, None);
    assert_eq!(code, 202);
    let pairing_code = codes.lock().unwrap().last().cloned().expect("a code was shown");
    let (code, _, body) = post(
        port,
        "/v1/pair/confirm",
        &format!(r#"{{"device":"iPhone","code":"{}"}}"#, pairing_code),
        None,
    );
    assert_eq!(code, 200);
    assert_eq!(
        cleared.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the code left the screen once paired"
    );
    let grant: serde_json::Value = serde_json::from_str(&body).unwrap();
    let token = grant["token"].as_str().unwrap().to_string();
    assert_eq!(grant["id"], "test-id");
    assert_eq!(grant["name"], "TestHost");

    // The token now commands.
    let (code, _, _) = post(port, "/v1/command", r#"{"action":"pause"}"#, Some(&token));
    assert_eq!(code, 204);
    // A wrong token is nobody.
    let (code, _, _) = post(port, "/v1/command", r#"{"action":"pause"}"#, Some("wrong"));
    assert_eq!(code, 401);

    // The clock answers anyone paired.
    let (code, _, body) = get(port, "/v1/clock", Some(&token));
    assert_eq!(code, 200);
    assert!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["uptime"].is_number());

    // Forgetting it on the phone's side clears it here.
    let (code, _, _) = request_port_delete(&port, &token);
    assert_eq!(code, 204);
    let (code, _, _) = post(port, "/v1/command", r#"{"action":"pause"}"#, Some(&token));
    assert_eq!(code, 401);
    // And the clock, which is for paired devices only (RemoteControlServer.swift).
    let (code, _, _) = get(port, "/v1/clock", Some(&token));
    assert_eq!(code, 401);
}

fn request_port_delete(port: &u16, token: &str) -> (u16, Vec<String>, String) {
    let raw = format!(
        "DELETE /v1/pair HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {}\r\n\r\n",
        token
    );
    request(*port, &raw)
}

#[test]
fn local_networks_only() {
    assert!(is_local("127.0.0.1".parse().unwrap()));
    assert!(is_local("10.1.2.3".parse().unwrap()));
    assert!(is_local("172.16.0.1".parse().unwrap()));
    assert!(is_local("172.31.255.254".parse().unwrap()));
    assert!(!is_local("172.15.0.1".parse().unwrap()));
    assert!(!is_local("172.32.0.1".parse().unwrap()));
    assert!(is_local("192.168.0.20".parse().unwrap()));
    assert!(is_local("169.254.1.2".parse().unwrap()));
    assert!(is_local("100.64.0.7".parse().unwrap()));
    assert!(is_local("100.127.255.255".parse().unwrap()));
    assert!(!is_local("100.128.0.1".parse().unwrap()));
    assert!(!is_local("8.8.8.8".parse().unwrap()));
}

#[test]
fn the_uptime_is_read() {
    assert!(system_uptime() >= 0.0);
}
