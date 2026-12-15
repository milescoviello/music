//! The HTTP surface of the engine (App/Core/RemoteHTTPServer.swift + the routes of
//! RemoteControlServer.swift): one request per connection, answered and closed, except
//! an event stream, which stays open for writing.
//!
//! Plain HTTP/1.1 through axum/hyper; peers on loopback, private (RFC 1918), link-local
//! and Tailscale (100.64.0.0/10) addresses only -- anything else is closed unanswered,
//! as the Swift server closes it at accept.

use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use bytes::Bytes;
use tokio::sync::mpsc;

use super::server::{Device, Player, ServerState, perform};
use super::{Action, RemoteCommand, RemoteHandoffQueue, RemoteInfo, RemoteNow, RemotePeer, RemoteRelease, pairing};
use crate::dates::Date;

mod registry;
pub use registry::{Kind, Registry};

/// Loopback, RFC 1918, link-local, and 100.64.0.0/10, which is Tailscale's: on a network
/// that keeps devices apart, such as a campus's Wi-Fi, the tailnet is how the phone
/// reaches the computer, and only the owner's own devices are on it.
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let a = v4.octets()[0];
            let b = v4.octets()[1];
            a == 127
                || a == 10
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 169 && b == 254)
                || (a == 100 && (64..=127).contains(&b))
        }
        IpAddr::V6(_) => false,
    }
}

/// The monotonic seconds since boot, as `ProcessInfo.systemUptime` gives them
/// (`GET /v1/clock`, for the car to measure its own against).
pub fn system_uptime() -> f64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .next()
                .and_then(|first| first.parse::<f64>().ok())
        })
        .unwrap_or(0.0)
}

/// What the local clients (the terminal, the tests) may ask for that no route here
/// covers: the desktop's pages as data (AGENTS.md: mcli). Set by whoever serves them;
/// asked for a local client's request this server has no route for, answering true when
/// it took it.
pub type LocalRoute = Arc<dyn Fn(&str, &str, Option<&[u8]>) -> Option<Response> + Send + Sync>;

/// The engine's own local route (Swift: `LocalAPI.handle`'s `page`, `menu` and `do`):
/// the requests pages and the actions over them, the row menus (`local_menus`), then
/// the playback surface (`local_play`), answered off the engine's models. The pages,
/// menus and actions are async and the hook is not, so each is driven to its answer
/// here -- the runtime is the app's own, multi-threaded, and `block_in_place` keeps a
/// worker free for the rest while one page is made.
pub fn local_route(app: Arc<crate::app::App>) -> LocalRoute {
    Arc::new(move |method, path, body| {
        let rest = path.strip_prefix("/v1/local/")?;
        let mut parts = rest.split('/');
        match (method, parts.next().unwrap_or("")) {
            ("POST", "page") => {
                let body = body?;
                let ask: serde_json::Value = serde_json::from_slice(body).ok()?;
                let route = ask["route"].as_str().unwrap_or("home").to_string();
                let handle = app.runtime.handle().clone();
                let page = tokio::task::block_in_place(|| handle.block_on(crate::local::page_for(&app, &route)))?;
                Some(json(StatusCode::OK, &page))
            }
            ("POST", "menu") => {
                let body = body?;
                let ask: serde_json::Value = serde_json::from_slice(body).ok()?;
                // The downloads' folders follow the catalog only once something shows
                // them (Swift: `downloadFolders.activate()`).
                app.folders();
                let handle = app.runtime.handle().clone();
                let menu = tokio::task::block_in_place(|| handle.block_on(crate::local_menus::menu(&app, &ask)));
                let menu = serde_json::to_value(menu).unwrap_or_default();
                Some(json(StatusCode::OK, &menu))
            }
            ("POST", "do") => {
                let body = body?;
                let ask: serde_json::Value = serde_json::from_slice(body).ok()?;
                let handle = app.runtime.handle().clone();
                // The requests route first, then the playback surface; neither knows
                // every name, so one tries the other before the 404.
                let done = tokio::task::block_in_place(|| {
                    let answered = handle.block_on(crate::local::perform(&app, &ask));
                    let answered = answered.or_else(|| handle.block_on(crate::local_play::perform(&app, &ask)));
                    let answered = answered.or_else(|| handle.block_on(crate::local_more::perform(&app, &ask)));
                    // Swift's answer for a name nobody knows.
                    Some(answered.unwrap_or_else(|| {
                        crate::local::failed(&format!("No such action: {}", ask["do"].as_str().unwrap_or("")))
                    }))
                })?;
                let ok = done["ok"].as_bool().unwrap_or(false);
                Some(json(if ok { StatusCode::OK } else { StatusCode::CONFLICT }, &done))
            }
            ("GET", "art") => {
                // The cover as RGB pixels: `art/<cover>/<size>`, the size 8...600.
                let (Some(cover), Some(size_text)) = (parts.next(), parts.next()) else {
                    return Some(bad_request());
                };
                let Ok(size) = size_text.parse::<usize>() else {
                    return Some(bad_request());
                };
                if !(8..=600).contains(&size) {
                    return Some(bad_request());
                }
                let app2 = app.clone();
                let cover = cover.to_string();
                let handle = app.runtime.handle().clone();
                let pixels =
                    tokio::task::block_in_place(|| handle.block_on(crate::local_art::pixels(&app2, &cover, size)))?;
                Some(
                    Response::builder()
                        .header(header::CONTENT_TYPE, "application/x-rgb24")
                        .header("X-Width", size.to_string())
                        .header("X-Height", size.to_string())
                        .body(Body::from(pixels))
                        .unwrap(),
                )
            }
            ("GET", "spectrum") => {
                // The live levels, twenty a second, until the terminal's connection
                // drops: the send fails and the task ends with it.
                let (tx, rx) = mpsc::unbounded_channel();
                let app2 = app.clone();
                tokio::spawn(crate::local_spectrum::follow(app2, tx));
                Some(
                    Response::builder()
                        .header(header::CONTENT_TYPE, "text/event-stream")
                        .header(header::CACHE_CONTROL, "no-store")
                        .header(header::CONNECTION, "keep-alive")
                        .body(Body::from_stream(LevelStream { rx }))
                        .unwrap(),
                )
            }
            _ => None,
        }
    })
}

/// An event stream: the frames it is given, nothing more. When the connection ends the
/// receiver drops with it, and the registry entry goes.
struct TrackedStream {
    id: u64,
    registry: Arc<Registry>,
    rx: mpsc::UnboundedReceiver<String>,
}

impl futures_core::Stream for TrackedStream {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.rx
            .poll_recv(cx)
            .map(|frame| frame.map(|frame| Ok(Bytes::from(frame))))
    }
}

impl Drop for TrackedStream {
    fn drop(&mut self) {
        self.registry.close(self.id);
    }
}

/// The terminal's spectrum: the levels frames until the connection drops -- then the
/// receiver goes, the send fails, and the task that fed it ends with it.
struct LevelStream {
    rx: mpsc::UnboundedReceiver<String>,
}

impl futures_core::Stream for LevelStream {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.rx
            .poll_recv(cx)
            .map(|frame| frame.map(|frame| Ok(Bytes::from(frame))))
    }
}

/// The engine's control server: devices, pairing, and the routes.
pub struct ControlServer {
    pub id: String,
    /// What phones see this computer called; renamed in Settings while it listens.
    pub name: std::sync::RwLock<String>,
    pub addresses: Vec<String>,
    pub devices_path: std::path::PathBuf,
    pub state: Arc<Mutex<ServerState>>,
    pub local_token: String,
    pub player: Arc<dyn Player>,
    pub registry: Arc<Registry>,
    /// The device name a code confirm belongs to, for the window to say so.
    pub on_paired: Option<Arc<dyn Fn(String) + Send + Sync>>,
    /// Shows a new pairing's code, and takes it away again when it is nil.
    pub on_pairing: Option<Arc<dyn Fn(Option<super::server::Pairing>) + Send + Sync>>,
    /// The engine's own pages for its local clients (AGENTS.md: mcli).
    pub local_route: Option<LocalRoute>,
    /// The local client's `quit` asks for, when no window is open.
    pub on_local_quit: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The home server, following like any other device would, and the music server
    /// this one plays from (`ServerLink`, `RemoteHello.server`).
    pub uplink: super::publish::Uplink,
}

impl ControlServer {
    /// What phones see this computer called.
    pub fn name(&self) -> String {
        self.name.read().unwrap().clone()
    }

    pub fn set_name(&self, name: &str) {
        *self.name.write().unwrap() = name.to_string();
    }

    /// The pairing code on show taken away: refused by the person, or replaced.
    /// (Swift: `cancelPairing`.)
    pub fn cancel_pairing(&self) {
        let cancelled = self.state.lock().unwrap().cancel_pairing();
        if cancelled.is_some()
            && let Some(callback) = &self.on_pairing
        {
            callback(None);
        }
    }

    /// The pairing link for the QR code, its key good for ten minutes and made again once
    /// it has run out or been used. (Swift: `pairingLink()`.)
    pub fn pairing_link(&self, port: u16, addresses: Vec<String>) -> super::super::remote::PairingLink {
        let key = {
            let mut state = self.state.lock().unwrap();
            let fresh = matches!(&state.link_key, Some((_, expires)) if *expires >= Date::now());
            if !fresh {
                state.link_key = Some((
                    super::server::random_token(),
                    Date::now().adding(super::server::LINK_KEY_SECONDS),
                ));
            }
            state.link_key.as_ref().map(|(key, _)| key.clone()).unwrap_or_default()
        };
        super::super::remote::PairingLink {
            id: self.id.clone(),
            name: self.name(),
            port,
            addresses,
            key,
        }
    }

    /// The bearer token a request carries, or "" for none.
    fn token_of(headers: &HeaderMap) -> String {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or("")
            .to_string()
    }

    /// The paired device a request is from, or the local client's stand-in.
    fn device_for(&self, headers: &HeaderMap, peer: &str) -> Option<Device> {
        let token = Self::token_of(headers);
        if !token.is_empty() && token == self.local_token && peer.starts_with("127.") {
            return Some(Device {
                id: crate::dates::SwiftUuid(uuid::Uuid::parse_str(super::server::LOCAL_DEVICE_ID).ok()?),
                name: "This computer".into(),
                token,
                paired_at: Date::now(),
                last_seen_at: None,
                peer_id: None,
            });
        }
        self.state.lock().unwrap().device_for_token(&token)
    }

    fn is_local_token(&self, headers: &HeaderMap, peer: &str) -> bool {
        let token = Self::token_of(headers);
        !token.is_empty() && token == self.local_token && peer.starts_with("127.")
    }

    /// One request, answered. The whole route table of `RemoteControlServer.handle`.
    pub async fn handle(&self, method: &str, path: &str, headers: &HeaderMap, body: &[u8], peer: &str) -> Response {
        // LAN only: anything off the networks this is for is closed unanswered. The
        // Swift server drops it at accept; here it gets a bare 400 and the connection
        // closes after.
        if !peer_is_local(peer) {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(Body::empty())
                .unwrap();
        }

        let authenticated = self.device_for(headers, peer).is_some();
        match (method, path) {
            ("GET", "/v1/info") => json(
                StatusCode::OK,
                &serde_json::to_value(RemoteInfo {
                    id: self.id.clone(),
                    name: self.name(),
                    version: 1,
                    addresses: Some(self.addresses.clone()),
                })
                .unwrap(),
            ),
            ("POST", "/v1/peer") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                let Ok(peer_info) = serde_json::from_slice::<RemotePeer>(body) else {
                    return status(StatusCode::BAD_REQUEST);
                };
                let device = self.device_for(headers, peer);
                if let Some(device) = device {
                    self.state
                        .lock()
                        .unwrap()
                        .meet(&peer_info, device.id, Some(peer), &self.devices_path());
                }
                status(StatusCode::NO_CONTENT)
            }
            ("GET", "/v1/now") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                json(StatusCode::OK, &serde_json::to_value(self.now()).unwrap())
            }
            ("GET", "/v1/now/events") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                self.sse(Kind::Watcher)
            }
            ("GET", "/v1/queue") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                match self.handoff_queue() {
                    Some(queue) => json(StatusCode::OK, &serde_json::to_value(queue).unwrap()),
                    None => status(StatusCode::NOT_FOUND),
                }
            }
            ("POST", "/v1/release") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                let release: Option<RemoteRelease> = serde_json::from_slice(body).ok();
                self.player_release(release.as_ref().and_then(|r| r.to.as_deref()));
                status(StatusCode::NO_CONTENT)
            }
            ("POST", "/v1/pair/request") => {
                let Ok(request) = serde_json::from_slice::<pairing::Request>(body) else {
                    return status(StatusCode::BAD_REQUEST);
                };
                let pairing = self.state.lock().unwrap().request_pairing(&request.device);
                if let Some(callback) = &self.on_pairing {
                    callback(Some(pairing.clone()));
                }
                // Gone after two minutes unless a newer request has replaced it.
                let state = self.state.clone();
                let callback = self.on_pairing.clone();
                let code = pairing.code.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs_f64(super::server::PAIRING_SECONDS)).await;
                    let expired = {
                        let mut state = state.lock().unwrap();
                        if state.pairing.as_ref().is_some_and(|p| p.code == code) {
                            state.pairing = None;
                            true
                        } else {
                            false
                        }
                    };
                    if expired && let Some(callback) = callback {
                        callback(None);
                    }
                });
                status(StatusCode::ACCEPTED)
            }
            ("POST", "/v1/pair/confirm") => self.confirm(body, peer).await,
            ("DELETE", "/v1/pair") => {
                let Some(device) = self.device_for(headers, peer) else {
                    return status(StatusCode::UNAUTHORIZED);
                };
                self.state.lock().unwrap().forget(&device, &self.devices_path());
                status(StatusCode::NO_CONTENT)
            }
            ("GET", "/v1/events") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                let kind = if self.is_local_token(headers, peer) {
                    Kind::Local
                } else {
                    Kind::Phone
                };
                self.sse(kind)
            }
            ("POST", "/v1/command") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                let Ok(command) = serde_json::from_slice::<RemoteCommand>(body) else {
                    return status(StatusCode::BAD_REQUEST);
                };
                if command.action == Action::Quit {
                    // Only the engine's own local client may end it, and only while no
                    // window is open (`onLocalQuit` checks that).
                    if !self.is_local_token(headers, peer) {
                        return status(StatusCode::CONFLICT);
                    }
                    if let Some(quit) = &self.on_local_quit {
                        quit();
                    }
                    return status(StatusCode::NO_CONTENT);
                }
                let from = self.device_for(headers, peer).map(|d| d.name);
                super::heard::note(&command, from.as_deref().unwrap_or("a paired device"));
                if perform(&*self.player, &command) {
                    status(StatusCode::NO_CONTENT)
                } else {
                    status(StatusCode::CONFLICT)
                }
            }
            ("GET", "/v1/clock") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                json(StatusCode::OK, &serde_json::json!({ "uptime": system_uptime() }))
            }
            ("GET", "/v1/media/index") => {
                if !authenticated {
                    return status(StatusCode::UNAUTHORIZED);
                }
                let ids = self.downloaded_ids();
                json(
                    StatusCode::OK,
                    &serde_json::to_value(super::RemoteMediaIndex { ids }).unwrap(),
                )
            }
            _ => {
                // The car's routes and the local pages come here; neither is wired yet.
                if let Some(local) = &self.local_route
                    && self.is_local_token(headers, peer)
                    && let Some(response) = local(method, path, Some(body))
                {
                    return response;
                }
                status(StatusCode::NOT_FOUND)
            }
        }
    }

    async fn confirm(&self, body: &[u8], peer: &str) -> Response {
        let Ok(confirm) = serde_json::from_slice::<pairing::Confirm>(body) else {
            return status(StatusCode::BAD_REQUEST);
        };
        // The QR code's key: scanned, so nothing was asked for first and nothing to type.
        {
            let mut state = self.state.lock().unwrap();
            if let Some((key, expires)) = &state.link_key
                && *expires > Date::now()
                && key == &confirm.code
            {
                state.link_key = None;
                let name: String = confirm.device.chars().take(60).collect();
                let name = if name.is_empty() { "A phone".to_string() } else { name };
                let device = state.grant(&name, confirm.peer.as_ref(), Some(peer), &self.devices_path());
                if let Some(callback) = &self.on_paired {
                    callback(device.name.clone());
                }
                return json(
                    StatusCode::OK,
                    &serde_json::to_value(pairing::Grant {
                        token: device.token,
                        id: self.id.clone(),
                        name: self.name(),
                    })
                    .unwrap(),
                );
            }
        }
        let confirmed = {
            let mut state = self.state.lock().unwrap();
            match state.confirm_code(&confirm.code) {
                super::server::CodeResult::Confirmed(device) => Some(device),
                super::server::CodeResult::Wrong(left) => {
                    drop(state);
                    // Out of tries: the code goes from the screen too.
                    if left == 0
                        && let Some(callback) = &self.on_pairing
                    {
                        callback(None);
                    }
                    return status(StatusCode::FORBIDDEN);
                }
                super::server::CodeResult::Expired | super::server::CodeResult::Gone => {
                    return status(StatusCode::GONE);
                }
            }
        };
        let Some(device_name) = confirmed else {
            return status(StatusCode::GONE);
        };
        let device = {
            let mut state = self.state.lock().unwrap();
            state.grant(&device_name, confirm.peer.as_ref(), Some(peer), &self.devices_path())
        };
        // Paired: the code on screen has done its job.
        if let Some(callback) = &self.on_pairing {
            callback(None);
        }
        json(
            StatusCode::OK,
            &serde_json::to_value(pairing::Grant {
                token: device.token,
                id: self.id.clone(),
                name: self.name(),
            })
            .unwrap(),
        )
    }

    /// What plays here, for a device deciding whether to take it over.
    pub(crate) fn now(&self) -> RemoteNow {
        let queue = self.player.queue();
        RemoteNow {
            id: self.id.clone(),
            name: self.name(),
            list_id: if queue.order.is_empty() {
                String::new()
            } else {
                queue.list_id()
            },
            count: queue.order.len(),
            state: self.player.remote_state(),
            saved_at: self.player.last_saved_at(),
        }
    }

    pub(crate) fn handoff_queue(&self) -> Option<RemoteHandoffQueue> {
        let queue = self.player.queue();
        if queue.order.is_empty() {
            return None;
        }
        let mut songs = Vec::new();
        let mut position = 0;
        for (place, index) in queue.order.iter().enumerate() {
            if let Some(song) = queue.tracks.get(*index) {
                if place == queue.position {
                    position = songs.len();
                }
                songs.push(song.clone());
            }
        }
        Some(RemoteHandoffQueue {
            list_id: queue.list_id(),
            songs,
            position,
            source: queue.source_description.clone(),
            station: queue.station.clone(),
            repeat_mode: queue.repeat_mode,
        })
    }

    fn player_release(&self, to: Option<&str>) {
        self.player.release(to);
    }

    fn downloaded_ids(&self) -> Vec<String> {
        Vec::new()
    }

    fn devices_path(&self) -> std::path::PathBuf {
        self.devices_path.clone()
    }

    /// Begins an event stream: the headers, and then whatever `send` is given.
    fn sse(&self, kind: Kind) -> Response {
        let (id, rx) = self.registry.open(kind);
        // A follower is greeted at once: who this is, and the music server it plays from.
        if kind != Kind::Watcher {
            let hello = super::RemoteHello {
                id: self.id.clone(),
                name: self.name(),
                server: self.uplink.server(),
            };
            let _ = self.registry.send_to(
                id,
                super::events::frame("hello", &serde_json::to_string(&hello).unwrap_or_default()),
            );
        }
        let body = TrackedStream {
            id,
            registry: self.registry.clone(),
            rx,
        };
        Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::CONNECTION, "keep-alive")
            .body(Body::from_stream(body))
            .unwrap()
    }
}

fn peer_is_local(peer: &str) -> bool {
    peer.parse::<IpAddr>().map(is_local).unwrap_or(false)
}

fn status(code: StatusCode) -> Response {
    Response::builder().status(code).body(Body::empty()).unwrap()
}

fn bad_request() -> Response {
    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .body(Body::empty())
        .unwrap()
}

fn json(code: StatusCode, value: &serde_json::Value) -> Response {
    let body = serde_json::to_vec(value).unwrap_or_default();
    Response::builder()
        .status(code)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, body.len().to_string())
        .body(Body::from(body))
        .unwrap()
}

/// The router mcli and the phone talk to.
pub fn router(server: Arc<ControlServer>) -> Router {
    Router::new()
        .fallback(move |req: axum::extract::Request| {
            let server = server.clone();
            async move {
                let (mut parts, body) = req.into_parts();
                let peer = parts
                    .extensions
                    .remove::<ConnectInfo<std::net::SocketAddr>>()
                    .map(|info| info.0.ip().to_string())
                    .unwrap_or_default();
                let body = axum::body::to_bytes(body, 64 << 20).await.unwrap_or_default();
                server
                    .handle(parts.method.as_str(), parts.uri.path(), &parts.headers, &body, &peer)
                    .await
            }
        })
        .with_state(())
}

/// Listens on `preferred`, or on any free port if that is taken (Swift's
/// `HTTPServer.start`), and serves from the runtime this runs on. Returns the port
/// taken, so the caller can write the engine's card with it.
pub async fn listen(server: Arc<ControlServer>, preferred: u16) -> Option<u16> {
    listen_until(server, preferred).await.map(|(port, stop)| {
        // Never stopped: the server lives as long as the runtime.
        std::mem::forget(stop);
        port
    })
}

/// As `listen`, with the way to stop again: send on (or drop) the sender and the socket
/// closes, and every open event stream with it (Swift's `stopListening`).
pub async fn listen_until(
    server: Arc<ControlServer>,
    preferred: u16,
) -> Option<(u16, tokio::sync::oneshot::Sender<()>)> {
    for candidate in [preferred, 0] {
        let Ok(listener) = tokio::net::TcpListener::bind(("0.0.0.0", candidate)).await else {
            continue;
        };
        let port = listener.local_addr().ok()?.port();
        let service = router(server.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let registry = server.registry.clone();
        let for_stop = server.clone();
        tokio::spawn(async move {
            let shutdown = async move {
                let _ = stopped.await;
                // The streams end, so their connections can: a graceful stop waits for them.
                registry.close_all();
                for_stop.cancel_pairing();
            };
            if let Err(error) = axum::serve(listener, service).with_graceful_shutdown(shutdown).await {
                music_player::log::record("remote", &format!("could not listen for phones: {error}"));
            }
        });
        return Some((port, stop));
    }
    None
}

#[cfg(test)]
mod tests;
