//! The HTTP surface of the engine (App/Core/RemoteHTTPServer.swift + the routes of
//! RemoteControlServer.swift): one request per connection, answered and closed, except
//! an event stream, which stays open for writing.
//!
//! Plain HTTP/1.1 through axum/hyper; peers on loopback, private (RFC 1918), link-local
//! and Tailscale (100.64.0.0/10) addresses only -- anything else is closed unanswered,
//! as the Swift server closes it at accept.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use tokio::sync::mpsc;

use super::server::{Device, Player, ServerState, perform};
use super::{
    Action, RemoteCommand, RemoteHandoffQueue, RemoteInfo, RemoteNow, RemotePeer, RemoteRelease, RemoteState, pairing,
};
use crate::dates::Date;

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
/// covers: the desktop's pages as data (PORT.md rule 8). Set by whoever serves them;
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

/// Who an event stream is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A phone's player screens (`/v1/events`).
    Phone,
    /// The engine's local client, the terminal (`/v1/events` with the local token).
    Local,
    /// A paired device following what plays here for a handoff (`/v1/now/events`).
    Watcher,
}

/// One open event stream.
struct Stream {
    kind: Kind,
    tx: mpsc::UnboundedSender<String>,
}

/// The open streams: `events` (the phone's player screens), `now` (a device following
/// this one for a handoff) and the local client's own.
#[derive(Default)]
pub struct Registry {
    streams: Mutex<Vec<(u64, Stream)>>,
    next: AtomicU64,
    /// Bumped by each new follower and watcher: everyone is told the whole picture again.
    joined: AtomicU64,
    watched: AtomicU64,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a stream and hands back its end. The connection ends when the receiver
    /// drops.
    pub fn open(&self, kind: Kind) -> (u64, mpsc::UnboundedReceiver<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        self.streams.lock().unwrap().push((id, Stream { kind, tx }));
        match kind {
            Kind::Watcher => self.watched.fetch_add(1, Ordering::SeqCst),
            _ => self.joined.fetch_add(1, Ordering::SeqCst),
        };
        (id, rx)
    }

    /// How many followers and watchers have joined so far: a change says someone new
    /// needs the whole picture.
    pub fn generations(&self) -> (u64, u64) {
        (self.joined.load(Ordering::SeqCst), self.watched.load(Ordering::SeqCst))
    }

    /// One frame to every device following what plays here for a handoff.
    pub fn send_watchers(&self, frame: String) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            if stream.kind == Kind::Watcher {
                let _ = stream.tx.send(frame.clone());
            }
        }
    }

    /// The keep-alive, to every stream.
    pub fn ping(&self) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            let _ = stream.tx.send(super::events::PING.to_string());
        }
    }

    pub fn watcher_count(&self) -> usize {
        self.streams
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, s)| s.kind == Kind::Watcher)
            .count()
    }

    pub fn close(&self, id: u64) {
        self.streams.lock().unwrap().retain(|(kept, _)| *kept != id);
    }

    /// One frame to every phone and local client following along.
    pub fn send(&self, frame: String) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            if stream.kind != Kind::Watcher {
                let _ = stream.tx.send(frame.clone());
            }
        }
    }

    /// An event for the local clients alone (the terminal): what changed, so a page on
    /// screen is asked for again (PORT.md rule 8).
    pub fn send_local(&self, frame: String) {
        for (_, stream) in self.streams.lock().unwrap().iter() {
            if stream.kind == Kind::Local {
                let _ = stream.tx.send(frame.clone());
            }
        }
    }

    /// How many follow along right now: phones and local clients, as Swift's
    /// `listenerCount` counts them (watchers aside).
    pub fn count(&self) -> usize {
        self.streams
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, s)| s.kind != Kind::Watcher)
            .count()
    }

    /// One frame to one stream: a newcomer's greeting.
    pub fn send_to(&self, id: u64, frame: String) -> bool {
        self.streams
            .lock()
            .unwrap()
            .iter()
            .find(|(kept, _)| *kept == id)
            .is_some_and(|(_, s)| s.tx.send(frame).is_ok())
    }

    /// Every stream ended: listening stopped.
    pub fn close_all(&self) {
        self.streams.lock().unwrap().clear();
    }

    pub fn has_streams(&self) -> bool {
        !self.streams.lock().unwrap().is_empty()
    }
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
        use std::task::Poll;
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
        use std::task::Poll;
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
    /// The engine's own pages for its local clients (PORT.md rule 8).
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
        if cancelled.is_some() {
            if let Some(callback) = &self.on_pairing {
                callback(None);
            }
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
                    if expired {
                        if let Some(callback) = callback {
                            callback(None);
                        }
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
                if let Some(local) = &self.local_route {
                    if self.is_local_token(headers, peer) {
                        if let Some(response) = local(method, path, Some(body)) {
                            return response;
                        }
                    }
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
            if let Some((key, expires)) = &state.link_key {
                if *expires > Date::now() && key == &confirm.code {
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
        }
        let confirmed = {
            let mut state = self.state.lock().unwrap();
            match state.confirm_code(&confirm.code) {
                super::server::CodeResult::Confirmed(device) => Some(device),
                super::server::CodeResult::Wrong(left) => {
                    drop(state);
                    // Out of tries: the code goes from the screen too.
                    if left == 0 {
                        if let Some(callback) = &self.on_pairing {
                            callback(None);
                        }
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
                    .handle(&parts.method.as_str(), &parts.uri.path(), &parts.headers, &body, &peer)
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
mod tests {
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

    fn server(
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
        let handle = tokio::spawn(async move {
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
}
