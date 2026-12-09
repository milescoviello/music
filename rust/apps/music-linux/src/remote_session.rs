//! Playing to another computer: one computer's event stream followed into the player, and
//! the player's commands sent to it, in order (Swift: `RemoteSession`); and choosing,
//! pairing with and forgetting the computers Play On lists (Swift: `RemotePlayers`'
//! `select`, `playHere`, `beginPairing`, `finishPairing`, `forget`, `add`).
//!
//! The stream is retried, sooner at first and every ten seconds after that, so a computer
//! that drops off Wi-Fi for a moment comes back by itself. One silent for longer than
//! [`PATIENCE`], or one a command cannot reach at all, is given up on: this computer goes
//! back to playing itself rather than sending every press to one whose app was closed.
//! Between events the elapsed time is moved on here, four times a second.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_engine::dates::Date;
use music_engine::remote::players::Computer;
use music_engine::remote::{
    Action, RemoteCommand, RemoteHello, RemoteInfo, RemoteMirror, RemoteNow, RemotePeer, events, pairing,
};
use music_engine::runtime::EngineHandle;

use crate::remote::Remote;

/// How long a computer played to may be out of reach before it is given up on.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// How a command went: there, or never left for want of a way to the computer (its app
/// closed, the network gone), or not known (it timed out, perhaps after arriving).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delivery {
    Delivered,
    Unreachable,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    Reconnecting,
    Unreachable,
}

pub struct Session {
    pub computer: Computer,
    base: String,
    token: String,
    engine: EngineHandle,
    pub status: Mutex<Status>,
    pub hello: Mutex<Option<RemoteHello>>,
    /// What the computer last said, and what the player shows of it.
    pub mirror: Mutex<RemoteMirror>,
    commands: tokio::sync::mpsc::UnboundedSender<RemoteCommand>,
    commands_rx: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<RemoteCommand>>>,
    pending_volume: Mutex<Option<f64>>,
    /// Commands queued and delivered (or failed), for `finish_sending`.
    queued: std::sync::atomic::AtomicU64,
    posted: std::sync::atomic::AtomicU64,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The computer refused the token: it has forgotten this one.
    on_unauthorized: Mutex<Option<Box<dyn Fn() + Send>>>,
    /// The computer has stopped answering: its stream silent past [`PATIENCE`], or a command
    /// that could not reach it, given here to be done on this computer instead. Once.
    on_lost: Mutex<Option<Box<dyn Fn(Option<RemoteCommand>) + Send>>>,
    /// When the computer was last heard from: any line of its stream, a ping included.
    last_heard: Mutex<Instant>,
    lost: AtomicBool,
    /// Told when anything the picker or the banner shows changes.
    on_change: Arc<dyn Fn() + Send + Sync>,
    client: reqwest::Client,
}

/// The player's way to the session: every command goes there instead of to the speakers.
struct Link(Arc<Session>);

impl music_engine::controller::RemoteLink for Link {
    fn send(&self, command: RemoteCommand) {
        if command.action == Action::Volume
            && let Some(value) = command.value
        {
            self.0.set_volume(value);
            return;
        }
        self.0.send(command);
    }
}

impl Session {
    fn new(
        computer: Computer,
        base: String,
        token: String,
        engine: EngineHandle,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        let (commands, commands_rx) = tokio::sync::mpsc::unbounded_channel();
        Arc::new(Self {
            computer,
            base,
            token,
            engine,
            status: Mutex::new(Status::Connecting),
            hello: Mutex::new(None),
            mirror: Mutex::new(RemoteMirror::default()),
            commands,
            commands_rx: Mutex::new(Some(commands_rx)),
            pending_volume: Mutex::new(None),
            queued: std::sync::atomic::AtomicU64::new(0),
            posted: std::sync::atomic::AtomicU64::new(0),
            tasks: Mutex::new(Vec::new()),
            on_unauthorized: Mutex::new(None),
            on_lost: Mutex::new(None),
            last_heard: Mutex::new(Instant::now()),
            lost: AtomicBool::new(false),
            on_change,
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(8))
                .build()
                .unwrap_or_default(),
        })
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    /// 0...1, the computer's own volume for the app.
    pub fn volume(&self) -> f64 {
        self.mirror.lock().unwrap().state().volume
    }

    fn set_status(&self, status: Status) {
        let moved = {
            let mut kept = self.status.lock().unwrap();
            let moved = *kept != status;
            *kept = status;
            moved
        };
        if moved {
            (self.on_change)();
        }
    }

    /// The mirror, into the player.
    fn push(&self) {
        let (queue, state, elapsed) = {
            let mirror = self.mirror.lock().unwrap();
            (
                mirror.queue().clone(),
                mirror.state().clone(),
                mirror.elapsed(Date::now()),
            )
        };
        self.engine.send(move |e| {
            e.playback.mirror(
                queue,
                state.is_playing,
                state.is_buffering,
                state.can_add_to_up_next,
                state.duration,
                state.speed as f32,
                elapsed,
            )
        });
    }

    fn start(self: &Arc<Self>, runtime: &tokio::runtime::Handle) {
        let mut tasks = self.tasks.lock().unwrap();
        let following = self.clone();
        tasks.push(runtime.spawn(async move { following.follow().await }));
        let ticking = self.clone();
        tasks.push(runtime.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if ticking.mirror.lock().unwrap().state().is_playing {
                    ticking.push();
                }
            }
        }));
        if let Some(mut rx) = self.commands_rx.lock().unwrap().take() {
            let sending = self.clone();
            // Each command waits for the one before, so a seek and a play arrive in the
            // order they were made.
            tasks.push(runtime.spawn(async move {
                while let Some(command) = rx.recv().await {
                    if !sending.lost.load(Ordering::SeqCst) && sending.post(&command).await == Delivery::Unreachable {
                        // Once more after a moment: a blip is not a computer gone.
                        tokio::time::sleep(Duration::from_millis(700)).await;
                        if !sending.lost.load(Ordering::SeqCst) && sending.post(&command).await == Delivery::Unreachable
                        {
                            sending.lose(Some(command));
                        }
                    }
                    sending.posted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }));
        }
    }

    /// Given up on, once: told to whoever chose it.
    fn lose(&self, undelivered: Option<RemoteCommand>) {
        if self.lost.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(lost) = self.on_lost.lock().unwrap().as_ref() {
            lost(undelivered);
        }
    }

    pub fn stop(&self) {
        self.lost.store(true, Ordering::SeqCst);
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }

    async fn follow(self: Arc<Self>) {
        let mut failures: u32 = 0;
        let silence = Duration::from_secs_f64(music_engine::remote::SILENCE_SECONDS);
        loop {
            let request = self
                .client
                .get(format!("{}/v1/events", self.base))
                .bearer_auth(&self.token)
                .send();
            if let Ok(Ok(mut response)) = tokio::time::timeout(silence, request).await {
                if response.status().as_u16() == 401 {
                    if let Some(lost) = self.on_unauthorized.lock().unwrap().as_ref() {
                        lost();
                    }
                    return;
                }
                if response.status().is_success() {
                    let mut parser = events::Parser::new();
                    let mut pending: Vec<u8> = Vec::new();
                    while let Ok(Ok(Some(chunk))) = tokio::time::timeout(silence, response.chunk()).await {
                        pending.extend_from_slice(&chunk);
                        *self.last_heard.lock().unwrap() = Instant::now();
                        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                            let raw: Vec<u8> = pending.drain(..=end).collect();
                            let line = String::from_utf8_lossy(&raw[..raw.len() - 1]).into_owned();
                            let Some(event) = parser.feed(&line) else {
                                continue;
                            };
                            if self.status() != Status::Connected {
                                failures = 0;
                                self.set_status(Status::Connected);
                            }
                            self.receive(&event);
                        }
                    }
                }
            }
            failures += 1;
            self.set_status(if failures >= 3 {
                Status::Unreachable
            } else {
                Status::Reconnecting
            });
            if failures >= 3 && self.last_heard.lock().unwrap().elapsed() >= PATIENCE {
                self.lose(None);
                return;
            }
            tokio::time::sleep(Duration::from_secs_f64((failures as f64 * 2.0).min(10.0))).await;
        }
    }

    fn receive(&self, event: &events::Event) {
        match event.name.as_str() {
            "hello" => {
                *self.hello.lock().unwrap() = serde_json::from_str(&event.data).ok();
                (self.on_change)();
                return;
            }
            "queue" => {
                let Ok(window) = serde_json::from_str(&event.data) else {
                    return;
                };
                self.mirror.lock().unwrap().apply_window(window);
            }
            "state" => {
                let Ok(state) = serde_json::from_str(&event.data) else {
                    return;
                };
                self.mirror.lock().unwrap().apply_state(state, Date::now());
            }
            _ => return,
        }
        self.push();
    }

    pub fn send(&self, command: RemoteCommand) {
        // Out of reach a while already: what was asked is done here, not lost on the way.
        if self.status() == Status::Unreachable && self.last_heard.lock().unwrap().elapsed() >= Duration::from_secs(5) {
            self.lose(Some(command));
            return;
        }
        let translated = {
            let mut mirror = self.mirror.lock().unwrap();
            let translated = mirror.translate(command.clone());
            mirror.anticipate(&command, Date::now());
            translated
        };
        self.push();
        self.enqueue(translated);
    }

    fn enqueue(&self, command: RemoteCommand) {
        self.queued.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _ = self.commands.send(command);
    }

    /// Volume follows a finger, so only the latest value is sent once the one before it has
    /// gone, rather than every step of the drag.
    pub fn set_volume(&self, value: f64) {
        self.mirror
            .lock()
            .unwrap()
            .anticipate(&RemoteCommand::volume(value), Date::now());
        let first = self.pending_volume.lock().unwrap().replace(value).is_none();
        if first {
            self.enqueue(RemoteCommand::new(Action::Volume));
        }
    }

    async fn post(&self, command: &RemoteCommand) -> Delivery {
        let mut command = command.clone();
        if command.action == Action::Volume && command.value.is_none() {
            // The coalesced volume: whatever the slider says now.
            let Some(value) = self.pending_volume.lock().unwrap().take() else {
                return Delivery::Delivered;
            };
            command.value = Some(value);
        }
        let sent = self
            .client
            .post(format!("{}/v1/command", self.base))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(10))
            .json(&command)
            .send()
            .await;
        match sent {
            Ok(response) => {
                *self.last_heard.lock().unwrap() = Instant::now();
                if response.status().as_u16() == 401
                    && let Some(lost) = self.on_unauthorized.lock().unwrap().as_ref()
                {
                    lost();
                }
                Delivery::Delivered
            }
            Err(error) if error.is_connect() => Delivery::Unreachable,
            Err(_) => Delivery::Unknown,
        }
    }

    /// Waits until every command sent so far has been delivered or has failed (at most
    /// a few seconds: a computer gone quiet must not hold the way back here).
    async fn finish_sending(&self) {
        use std::sync::atomic::Ordering;
        let wanted = self.queued.load(Ordering::SeqCst);
        for _ in 0..125 {
            if self.posted.load(Ordering::SeqCst) >= wanted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
}

/// This computer's name, as the other one's pairing dialog shows it.
pub fn device_name() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "Desktop".into())
}

/// What the picker shows and changes.
#[derive(Default)]
pub struct PlayOnState {
    pub session: Option<Arc<Session>>,
    /// The computer whose code is being typed in.
    pub pairing: Option<Computer>,
    /// The last thing that went wrong, for the picker to say.
    pub problem: Option<String>,
}

impl Remote {
    pub fn session(&self) -> Option<Arc<Session>> {
        self.play_on_state.lock().unwrap().session.clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.play_on_state.lock().unwrap().problem.clone()
    }

    pub fn pairing_with(&self) -> Option<Computer> {
        self.play_on_state.lock().unwrap().pairing.clone()
    }

    fn set_problem(&self, problem: Option<String>) {
        self.play_on_state.lock().unwrap().problem = problem;
        self.changed();
    }

    pub fn changed(&self) {
        let _ = self.play_on_changed.0.try_send(());
    }

    /// The computers, as the picker lists them.
    pub fn computers(
        &self,
    ) -> (
        Vec<Computer>,
        std::collections::HashSet<String>,
        std::collections::HashSet<String>,
    ) {
        let state = self.server.state.lock().unwrap();
        (
            state.players.computers.clone(),
            state.players.nearby.clone(),
            state.players.linked_through_server.clone(),
        )
    }

    pub fn has_account(&self) -> bool {
        self.server.state.lock().unwrap().account_token.is_some()
    }

    pub fn paired_computers(&self) -> Vec<Computer> {
        let state = self.server.state.lock().unwrap();
        state.players.paired(&self.server.id, state.account_token.is_some())
    }

    pub fn start_browsing(&self) {
        let keep = self.session().map(|s| s.computer.id.clone());
        self.server
            .state
            .lock()
            .unwrap()
            .players
            .start_browsing(keep.as_deref());
        // The browser keeps running; what it last saw comes back at once.
        let seen: Vec<music_engine::remote::players::Sighting> = self
            .play_on
            .lock()
            .unwrap()
            .iter()
            .map(|s| music_engine::remote::players::Sighting {
                id: s.id.clone(),
                name: s.name.clone(),
                host: Some(s.host.clone()),
                port: Some(s.port),
            })
            .collect();
        self.server.state.lock().unwrap().players.found(&seen);
    }

    /// Every way to a device, each with the token it takes: its own addresses with its
    /// pairing token or the account's, then the home server's relay while it is linked.
    fn routes(&self, computer: &Computer) -> Vec<(String, String)> {
        let account = self.server.state.lock().unwrap().account_token.clone();
        let mut routes: Vec<(String, String)> = Vec::new();
        if let Some(token) = computer.token.clone().or(account) {
            routes = computer
                .candidates()
                .into_iter()
                .map(|base| (base, token.clone()))
                .collect();
        }
        if let Some((relay, key)) = self.link.relay(&computer.id) {
            routes.push((relay.as_str().trim_end_matches('/').to_string(), key));
        }
        routes
    }

    /// The first route to answer `GET path` with a 200; a 401 says the token is refused.
    async fn ask_now(&self, computer: &Computer, timeout: Duration) -> Option<(RemoteNow, String, String)> {
        let routes = self.routes(computer);
        if routes.is_empty() {
            return None;
        }
        let client = reqwest::Client::new();
        let asks = routes.into_iter().map(|(base, token)| {
            let client = client.clone();
            Box::pin(async move {
                let answer = client
                    .get(format!("{base}/v1/now"))
                    .bearer_auth(&token)
                    .timeout(timeout)
                    .send()
                    .await
                    .ok()?;
                let status = answer.status().as_u16();
                if status == 401 && !base.contains("/v2/devices/") {
                    return Some(Err(()));
                }
                if status != 200 {
                    return None;
                }
                let now: RemoteNow = answer.json().await.ok()?;
                Some(Ok((now, base, token)))
            })
        });
        let mut pending: Vec<_> = asks.collect();
        let mut refused = false;
        while !pending.is_empty() {
            let (answer, _, rest) = futures::future::select_all(pending).await;
            pending = rest;
            match answer {
                Some(Ok((now, base, token))) => {
                    if !base.contains("/v2/devices/")
                        && let Some(host) = url::Url::parse(&base)
                            .ok()
                            .and_then(|u| u.host_str().map(str::to_string))
                    {
                        self.server.state.lock().unwrap().players.answered(&computer.id, &host);
                    }
                    return Some((now, base, token));
                }
                Some(Err(())) => refused = true,
                None => {}
            }
        }
        if refused {
            self.server.state.lock().unwrap().players.refused_by(&computer.id);
        }
        None
    }

    /// This device as a player, with a token for the way back: pairing once lets either
    /// end take the music from the other. (Swift: `introduction(for:named:)`.)
    fn introduction(&self, peer_id: &str, peer_name: &str) -> Option<RemotePeer> {
        let port = self.port()?;
        let token = self.server.state.lock().unwrap().token_for(peer_id, peer_name);
        Some(RemotePeer {
            id: self.server.id.clone(),
            name: self.server.name(),
            port,
            addresses: crate::remote::local_addresses(),
            token,
        })
    }

    /// Plays to `computer` from now on, pairing first if need be. With `moving`, what is
    /// playing here goes with it, at the same place in the same track.
    pub async fn select(self: &Arc<Self>, computer: Computer, moving: bool) {
        if self.session().is_some_and(|s| s.computer.id == computer.id) {
            return;
        }
        // Only one that answers now is played to: a paired computer's old address was once
        // taken on trust, and one whose app was closed then took every press made here,
        // playing nowhere.
        let reached = self.ask_now(&computer, Duration::from_secs(3)).await;
        let Some((base, token)) = reached.map(|(_, base, token)| (base, token)) else {
            let refused = self.server.state.lock().unwrap().players.refused.contains(&computer.id);
            if refused || !self.has_account() {
                self.begin_pairing(computer).await;
            } else {
                self.app
                    .log("remote", &format!("{} didn't answer: not played to", computer.name));
                self.set_problem(Some(format!(
                    "{} isn't answering. Open Music there, then try again.",
                    computer.name
                )));
            }
            return;
        };
        // Read before `control`, which empties the player's queue.
        let handover = if moving { self.handover() } else { None };
        if let Some(old) = self.play_on_state.lock().unwrap().session.take() {
            old.stop();
        }
        let notify = self.play_on_changed.0.clone();
        let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = notify.try_send(());
        });
        let session = Session::new(computer.clone(), base, token, self.engine.clone(), on_change);
        {
            let weak = Arc::downgrade(self);
            let lost = computer.clone();
            *session.on_unauthorized.lock().unwrap() = Some(Box::new(move || {
                if let Some(remote) = weak.upgrade() {
                    remote.lost_pairing(&lost);
                }
            }));
            let weak = Arc::downgrade(self);
            let gone = Arc::downgrade(&session);
            *session.on_lost.lock().unwrap() = Some(Box::new(move |undelivered| {
                let (Some(remote), Some(session)) = (weak.upgrade(), gone.upgrade()) else {
                    return;
                };
                remote.lost(&session, undelivered);
            }));
        }
        self.app.log(
            "remote",
            &format!(
                "playing to {}{}",
                computer.name,
                if moving { ", moving what was playing" } else { "" }
            ),
        );
        self.play_on_state.lock().unwrap().session = Some(session.clone());
        self.play_on_state.lock().unwrap().problem = None;
        let link = Link(session.clone());
        self.engine.send(move |e| e.playback.control(Box::new(link)));
        session.start(self.app.runtime.handle());
        if let Some(handover) = handover {
            session.send(handover);
        }
        self.changed();
    }

    /// The queue playing here, as one command to start it there.
    fn handover(&self) -> Option<RemoteCommand> {
        let (queue, elapsed) = self
            .engine
            .ask(|e| (e.playback.queue().clone(), e.playback.elapsed_now()))?;
        if queue.order.is_empty() {
            return None;
        }
        let songs: Vec<_> = queue
            .order
            .iter()
            .filter_map(|i| queue.tracks.get(*i).cloned())
            .collect();
        let source = if queue.source_description.is_empty() {
            "Queue".to_string()
        } else {
            queue.source_description.clone()
        };
        Some(RemoteCommand::play_songs(
            songs,
            queue.position,
            &source,
            false,
            elapsed,
            queue.station.clone(),
            false,
        ))
    }

    /// Plays here again. With `moving`, what the computer was playing comes here -- the part
    /// of its queue this one was shown -- and the computer pauses.
    pub async fn play_here(self: &Arc<Self>, moving: bool) {
        let Some(session) = self.play_on_state.lock().unwrap().session.take() else {
            return;
        };
        let (queue, elapsed) = {
            let mirror = session.mirror.lock().unwrap();
            (mirror.queue().clone(), mirror.elapsed(Date::now()))
        };
        if moving {
            session.send(RemoteCommand::new(Action::Pause));
        }
        session.finish_sending().await;
        session.stop();
        self.engine.send(|e| e.playback.control_locally());
        self.changed();
        if !moving || queue.order.is_empty() {
            return;
        }
        let songs: Vec<_> = queue
            .order
            .iter()
            .filter_map(|i| queue.tracks.get(*i).cloned())
            .collect();
        let source = if queue.source_description.is_empty() {
            "Queue".to_string()
        } else {
            queue.source_description.clone()
        };
        let (position, station) = (queue.position, queue.station.clone());
        self.engine
            .send(move |e| e.playback.play_songs(songs, position, &source, false, elapsed, station));
    }

    /// The computer played to stopped answering (its app closed, its network gone): back to
    /// this computer and its own queue, said so, and a song or list just chosen played here
    /// rather than lost on the way.
    fn lost(self: &Arc<Self>, session: &Arc<Session>, undelivered: Option<RemoteCommand>) {
        {
            let mut state = self.play_on_state.lock().unwrap();
            if !state.session.as_ref().is_some_and(|s| Arc::ptr_eq(s, session)) {
                return;
            }
            state.session = None;
        }
        let name = session.computer.name.clone();
        session.stop();
        self.engine.send(|e| e.playback.control_locally());
        let replay = undelivered.filter(|c| {
            c.action == Action::PlaySongs && c.paused != Some(true) && c.songs.as_ref().is_some_and(|s| !s.is_empty())
        });
        if let Some(command) = replay {
            self.app.log(
                "remote",
                &format!("{name} stopped answering: playing here again, and what was chosen plays here"),
            );
            let songs = command.songs.unwrap_or_default();
            let index = command.index.unwrap_or(0).min(songs.len().saturating_sub(1));
            let source = command.source.unwrap_or_else(|| "Queue".into());
            let (shuffled, start_at, station) = (
                command.shuffled.unwrap_or(false),
                command.seconds.unwrap_or(0.0),
                command.station,
            );
            self.engine.send(move |e| {
                e.playback
                    .play_songs(songs, index, &source, shuffled, start_at, station)
            });
            self.set_problem(Some(format!("{name} isn't answering, so this is playing here.")));
        } else {
            self.app
                .log("remote", &format!("{name} stopped answering: playing here again"));
            self.set_problem(Some(format!("Lost {name}: back to this computer.")));
        }
    }

    /// The computer stopped accepting this one's token: forgotten there.
    fn lost_pairing(self: &Arc<Self>, computer: &Computer) {
        {
            let mut state = self.server.state.lock().unwrap();
            if let Some(index) = state.players.index(&computer.id) {
                state.players.computers[index].token = None;
                state.players.save();
            }
        }
        self.set_problem(Some(format!(
            "{} has forgotten this computer. Choose it to pair again.",
            computer.name
        )));
        let remote = self.clone();
        self.app.runtime.spawn(async move { remote.play_here(false).await });
    }

    /// Asks the computer to show a code.
    pub async fn begin_pairing(&self, computer: Computer) {
        let Some(base) = computer.base_url() else {
            self.set_problem(Some(format!(
                "{} hasn't been found on this network yet.",
                computer.name
            )));
            return;
        };
        let body = pairing::Request { device: device_name() };
        let answer = reqwest::Client::new()
            .post(format!("{base}/v1/pair/request"))
            .timeout(Duration::from_secs(8))
            .json(&body)
            .send()
            .await;
        match answer {
            Ok(response) if response.status().as_u16() == 202 => {
                self.play_on_state.lock().unwrap().pairing = Some(computer);
                self.changed();
            }
            _ => self.set_problem(Some(format!("Couldn't reach {}.", computer.name))),
        }
    }

    /// Sends the code typed in, and plays to the computer once it is paired.
    pub async fn finish_pairing(self: &Arc<Self>, code: &str) {
        let Some(computer) = self.play_on_state.lock().unwrap().pairing.take() else {
            return;
        };
        let Some(base) = computer.base_url() else {
            return;
        };
        let peer = self.introduction(&computer.id, &computer.name);
        let body = pairing::Confirm {
            device: device_name(),
            code: code.to_string(),
            peer: peer.clone(),
        };
        let answer = reqwest::Client::new()
            .post(format!("{base}/v1/pair/confirm"))
            .timeout(Duration::from_secs(8))
            .json(&body)
            .send()
            .await;
        let Ok(response) = answer else {
            self.set_problem(Some(format!("Couldn't reach {}.", computer.name)));
            return;
        };
        match response.status().as_u16() {
            200 => {
                let Ok(grant) = response.json::<pairing::Grant>().await else {
                    self.set_problem(Some(format!("Couldn't reach {}.", computer.name)));
                    return;
                };
                let updated = {
                    let mut state = self.server.state.lock().unwrap();
                    state.players.paired_with(&computer.id, &grant.token, &grant.name, None);
                    if peer.is_some() {
                        state.players.introduced.insert(computer.id.clone());
                    }
                    state
                        .players
                        .index(&computer.id)
                        .map(|i| state.players.computers[i].clone())
                };
                if let Some(updated) = updated {
                    self.select(updated, false).await;
                }
            }
            403 => self.set_problem(Some(format!(
                "That isn't the code {} showed. Choose it to get a new one.",
                computer.name
            ))),
            _ => self.set_problem(Some(format!(
                "The code on {} has expired. Choose it to get a new one.",
                computer.name
            ))),
        }
    }

    /// Forgets a computer here and, if it can be reached, there too.
    pub async fn forget_computer(self: &Arc<Self>, computer: Computer) {
        if self.session().is_some_and(|s| s.computer.id == computer.id) {
            self.play_here(false).await;
        }
        if let (Some(base), Some(token)) = (computer.base_url(), computer.token.clone()) {
            let _ = reqwest::Client::new()
                .delete(format!("{base}/v1/pair"))
                .bearer_auth(token)
                .timeout(Duration::from_secs(8))
                .send()
                .await;
        }
        self.server.state.lock().unwrap().players.forget(&computer.id);
        self.changed();
    }

    /// Adds a computer by the address its Remote Control settings show: `192.168.0.20`, or
    /// with `:port`.
    pub async fn add_address(self: &Arc<Self>, text: &str) {
        let trimmed = text.trim();
        let mut parts = trimmed.split(':');
        let host = parts.next().unwrap_or("").to_string();
        let port = match parts.next() {
            Some(port) => port.parse::<u16>().ok(),
            None => Some(music_engine::remote::DEFAULT_PORT),
        };
        let (false, Some(port)) = (host.is_empty(), port) else {
            self.set_problem(Some("That doesn't look like an address.".into()));
            return;
        };
        let answer = reqwest::Client::new()
            .get(format!(
                "{}/v1/info",
                music_engine::remote::players::base_of(&host, port)
            ))
            .timeout(Duration::from_secs(8))
            .send()
            .await;
        let info = match answer {
            Ok(response) if response.status().as_u16() == 200 => {
                response.json::<RemoteInfo>().await.map_err(|e| e.to_string())
            }
            Ok(response) => Err(format!("it said {}", response.status().as_u16())),
            Err(error) => Err(error.to_string()),
        };
        let info = match info {
            Ok(info) => info,
            Err(why) => {
                self.set_problem(Some(format!(
                    "Nothing at {host} answered ({why}). Is Music open there, with Remote Control on?"
                )));
                return;
            }
        };
        let computer = {
            let mut state = self.server.state.lock().unwrap();
            match state.players.index(&info.id) {
                Some(index) => {
                    let computer = &mut state.players.computers[index];
                    computer.host = Some(host.clone());
                    computer.port = Some(port);
                    computer.name = info.name.clone();
                }
                None => {
                    let mut computer = Computer::new(&info.id, &info.name);
                    computer.host = Some(host.clone());
                    computer.port = Some(port);
                    state.players.computers.push(computer);
                }
            }
            state.players.save();
            state
                .players
                .index(&info.id)
                .map(|i| state.players.computers[i].clone())
        };
        self.changed();
        if let Some(computer) = computer.filter(|c| !c.is_paired()) {
            self.begin_pairing(computer).await;
        }
    }

    /// Whether the computer being played to plays from a different server than this one:
    /// its songs' ids would mean nothing there.
    pub fn plays_from_another_server(&self) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        let Some(server) = session.hello.lock().unwrap().as_ref().and_then(|h| h.server.clone()) else {
            return false;
        };
        let Some(ours) = self.app.base_url() else {
            return false;
        };
        server.trim_end_matches('/') != ours.trim_end_matches('/')
    }
}

/// What the terminal's devices pages show and do, from this app's Play On and server.
/// (Swift: `LocalMorePages.devices` and the remote parts of `LocalSettingsPages`.)
pub struct TerminalDevices(pub Arc<Remote>);

impl music_engine::local_more::Devices for TerminalDevices {
    fn page(&self, has_queue: bool) -> serde_json::Value {
        use music_engine::local::action;
        use serde_json::json;
        let remote = &self.0;
        remote.start_browsing();
        let session = remote.session();
        let (computers, nearby, _) = remote.computers();
        let choice = |label: &str, value: bool| json!({ "label": label, "value": value });
        let mut here = json!({
            "title": "This Computer",
            "detail": if session.is_none() { json!("Playing here now") } else { serde_json::Value::Null },
            "item": { "kind": "device", "id": "here", "title": "This Computer" },
            "marks": if session.is_none() { json!(["playing"]) } else { serde_json::Value::Null },
        });
        if session.is_some() {
            let mut act = action("Play Here", "playHere", json!({}));
            if has_queue {
                act["ask"] = json!("choice");
                act["prompt"] = json!("Play Here");
                act["choices"] = json!([
                    choice("Move What's Playing Here", true),
                    choice("Play Here Separately", false)
                ]);
            }
            here["do"] = act;
        }
        let mut rows = vec![here];
        for computer in computers.iter().filter(|c| c.id != remote.server.id) {
            let is_current = session.as_ref().is_some_and(|s| s.computer.id == computer.id);
            let detail = if is_current {
                match session.as_ref().unwrap().status() {
                    Status::Connecting => "Connecting…".to_string(),
                    Status::Connected if remote.plays_from_another_server() => "Signed in to a different server".into(),
                    Status::Connected => "Playing here now".into(),
                    Status::Reconnecting => "Reconnecting…".into(),
                    Status::Unreachable => "Can't be reached".into(),
                }
            } else if computer.is_paired() {
                if nearby.contains(&computer.id) {
                    "Paired".into()
                } else {
                    "Paired, not seen on this network".into()
                }
            } else if nearby.contains(&computer.id) {
                "On this network: choose it to connect".into()
            } else {
                "Choose it to connect".into()
            };
            let mut row = json!({
                "title": computer.name, "detail": detail,
                "item": { "kind": "device", "id": computer.id, "title": computer.name },
                "marks": if is_current { json!(["playing"]) } else { serde_json::Value::Null },
            });
            if !is_current {
                let mut act = action(
                    &format!("Play on {}", computer.name),
                    "playOn",
                    json!({ "device": computer.id }),
                );
                if has_queue && session.is_none() {
                    act["ask"] = json!("choice");
                    act["prompt"] = json!(format!("Play on {}", computer.name));
                    act["choices"] = json!([choice("Move What's Playing", true), choice("Just Control It", false)]);
                }
                row["do"] = act;
            }
            rows.push(row);
        }
        let mut page = json!({
            "route": "devices", "title": "Play On",
            "sections": [{ "rows": rows, "footer": remote.problem() }],
            "actions": [
                music_engine::local::action_asked("Add by Address…", "addComputer", json!({}), "text",
                    "Its address is in Settings → Remote Control on that computer."),
                action("Remote Control Settings", "open", json!({ "route": "settings/remote" })),
            ],
        });
        if let Some(pairing) = remote.pairing_with() {
            page["banner"] = json!(format!("Type the code {} is showing", pairing.name));
            let ask = music_engine::local::action_asked(
                "Enter the Code",
                "pairCode",
                json!({}),
                "text",
                &format!("The code {} shows", pairing.name),
            );
            page["actions"].as_array_mut().unwrap().insert(0, ask);
        }
        page
    }

    fn perform(
        &self,
        name: String,
        ask: serde_json::Value,
    ) -> futures::future::BoxFuture<'static, Option<serde_json::Value>> {
        use serde_json::json;
        let remote = self.0.clone();
        Box::pin(async move {
            let said = |m: &str| json!({ "ok": true, "message": m });
            let failed = |m: &str| json!({ "ok": false, "message": m });
            let find = |id: &str| remote.computers().0.into_iter().find(|c| c.id == id);
            Some(match name.as_str() {
                "playOn" => {
                    let Some(computer) = ask["device"].as_str().and_then(find) else {
                        return Some(failed("No such device"));
                    };
                    let moving = ask["value"].as_bool().unwrap_or(false);
                    remote.select(computer.clone(), moving).await;
                    match remote.problem() {
                        Some(problem) if remote.session().is_none() => failed(&problem),
                        _ => said(&format!("Playing on {}", computer.name)),
                    }
                }
                "playHere" => {
                    remote.play_here(ask["value"].as_bool().unwrap_or(true)).await;
                    said("Playing here")
                }
                "addComputer" => {
                    let Some(address) = ask["text"].as_str().filter(|a| !a.is_empty()) else {
                        return Some(failed("An address, please"));
                    };
                    remote.add_address(address).await;
                    match remote.problem() {
                        Some(problem) => failed(&problem),
                        None => said("Added"),
                    }
                }
                "pairCode" => {
                    let Some(code) = ask["text"].as_str() else {
                        return Some(failed("The code, please"));
                    };
                    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                    remote.finish_pairing(&digits).await;
                    match remote.problem() {
                        Some(problem) => failed(&problem),
                        None => said("Paired"),
                    }
                }
                "forgetComputer" => {
                    let Some(computer) = ask["device"].as_str().and_then(find) else {
                        return Some(failed("No such device"));
                    };
                    let name = computer.name.clone();
                    remote.forget_computer(computer).await;
                    said(&format!("Forgot {name}"))
                }
                "forgetPaired" => {
                    let id = ask["device"].as_str().unwrap_or("");
                    let Some(device) = remote
                        .devices()
                        .into_iter()
                        .find(|d| d.id.0.to_string().eq_ignore_ascii_case(id))
                    else {
                        return Some(failed("No such device"));
                    };
                    remote.forget(&device);
                    said(&format!("Forgot {}", device.name))
                }
                "makeKey" => {
                    let text = ask["text"].as_str().unwrap_or("");
                    let powers = ["read", "library", "play", "grab", "admin"];
                    let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
                    let scopes: Vec<String> = words
                        .iter()
                        .filter(|w| powers.contains(w))
                        .map(|w| w.to_string())
                        .collect();
                    let title = words
                        .iter()
                        .filter(|w| !powers.contains(w))
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if title.is_empty() {
                        return Some(failed("Name the key first: what it's for."));
                    }
                    let scopes = if scopes.is_empty() {
                        vec!["read".to_string()]
                    } else {
                        scopes
                    };
                    match remote.link.make_key(&title, &scopes).await {
                        Ok((_, token)) => {
                            json!({ "ok": true, "message": "Copy it now: it isn't shown again.", "value": token })
                        }
                        Err(why) => failed(&why.0),
                    }
                }
                "revokeKey" => {
                    let Some(id) = ask["id"].as_str() else {
                        return Some(failed("Which key?"));
                    };
                    match remote.link.revoke_key(id).await {
                        Ok(()) => said("Revoked"),
                        Err(why) => failed(&why.0),
                    }
                }
                _ => return None,
            })
        })
    }

    fn set_remote(&self, key: &str, value: &serde_json::Value) -> bool {
        match key {
            "remote.enabled" => match value.as_bool() {
                Some(on) => {
                    self.0.set_enabled(on);
                    true
                }
                None => false,
            },
            "remote.name" => match value.as_str() {
                Some(name) => {
                    self.0.set_name(name);
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn remote_sections(&self) -> Vec<serde_json::Value> {
        use serde_json::json;
        let remote = &self.0;
        let addresses = crate::remote::local_addresses();
        let address = match remote.port() {
            Some(port) if addresses.is_empty() => format!("Port {port}"),
            Some(port) => addresses
                .iter()
                .map(|a| format!("{a}:{port}"))
                .collect::<Vec<_>>()
                .join(", "),
            None => {
                if remote.app.remote_enabled() {
                    "Not listening".into()
                } else {
                    "Off".into()
                }
            }
        };
        let devices = remote.devices();
        vec![
            json!({ "style": "facts", "rows": [
                { "title": "Address", "detail": address },
                { "title": "Connected Now", "detail": remote.listener_count().to_string() },
                { "title": "Home Server", "detail": if remote.link.status() == music_engine::server_link::Status::Linked { "Linked" } else { "Not linked" } },
            ]}),
            json!({ "title": "Paired Devices", "rows": devices.iter().map(|d| json!({
                "title": d.name,
                "subtitle": format!("Paired {}", chrono::DateTime::<chrono::Local>::from(std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(d.paired_at.unix().max(0.0))).format("%-d %b %Y")),
                "do": music_engine::local::action_confirmed("Forget", "forgetPaired", json!({ "device": d.id.0.to_string().to_uppercase() }),
                    &format!("Forget {}?", d.name), true),
            })).collect::<Vec<_>>(),
            "footer": if devices.is_empty() { json!("No other devices yet. Your own devices need no pairing.") } else { serde_json::Value::Null } }),
        ]
    }

    fn api_page(&self) -> futures::future::BoxFuture<'static, serde_json::Value> {
        use serde_json::json;
        let remote = self.0.clone();
        Box::pin(async move {
            let link = &remote.link;
            let linked = link.status() == music_engine::server_link::Status::Linked;
            let mut sections = vec![json!({ "style": "facts", "rows": [
                { "title": "Server", "detail": if linked { if link.is_admin() { "Linked" } else { "Linked, can't make keys" } } else { "Not linked" } },
            ], "footer": "The server is an MCP server at /mcp. Make a key named for it, then: claude mcp add --transport http music <server>/mcp --header \"Authorization: Bearer <key>\"." })];
            if let Ok(keys) = link.keys().await {
                let rows: Vec<serde_json::Value> = keys
                    .iter()
                    .map(|key| {
                        let used = key
                            .last_used
                            .map(|at| {
                                format!(
                                    "Used {}",
                                    chrono::DateTime::<chrono::Local>::from(
                                        std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(at.max(0.0))
                                    )
                                    .format("%-d %b %Y")
                                )
                            })
                            .unwrap_or_else(|| "Not used".into());
                        let mine = key.device.as_deref() == Some(remote.server.id.as_str());
                        json!({
                            "title": key.name, "subtitle": key.scopes.join(", "), "detail": used,
                            "do": if mine { serde_json::Value::Null } else {
                                music_engine::local::action_confirmed("Revoke", "revokeKey", json!({ "id": key.id }),
                                    &format!("Revoke {}? Anything using it stops working.", key.name), true)
                            },
                        })
                    })
                    .collect();
                let empty = rows.is_empty();
                sections.push(json!({ "title": "Keys", "rows": rows, "footer": if empty { json!("No keys yet") } else { serde_json::Value::Null } }));
            }
            let mut page =
                json!({ "route": "settings/api", "title": "Server API", "sections": sections, "actions": [] });
            if link.is_admin() {
                page["actions"] = json!([music_engine::local::action_asked(
                    "Make a Key",
                    "makeKey",
                    json!({}),
                    "text",
                    "Name, then its powers: read library play grab admin (e.g. \"laptop scripts read play\")"
                )]);
            }
            page
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use music_engine::controller::{PlaybackController, PlaybackPolicy};
    use music_engine::queue_store::PlaybackQueueStore;
    use music_engine::runtime::{self, Engine};
    use music_player::backend::Backend;
    use music_player::backend::null::NullBackend;
    use music_player::queue_output::QueueOutput;

    /// An engine with no sound and no app behind it, and the sender that keeps its event
    /// channel open while the test runs.
    fn engine() -> (
        EngineHandle,
        crossbeam_channel::Sender<music_player::output::PlayerEvent>,
    ) {
        let app = music_engine::context::no_app();
        let backend: Arc<dyn Backend> = Arc::new(NullBackend::new(48_000));
        let (events, _) = std::sync::mpsc::channel();
        let (keep_open, player_events) = crossbeam_channel::unbounded();
        let policy = PlaybackPolicy::new(app.clone());
        let output = QueueOutput::new(backend, policy.clone(), events);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("session-test-{}-{stamp}", std::process::id()));
        let handle = runtime::start(player_events, move |jobs| {
            Engine::new(PlaybackController::new(
                Box::new(output),
                app,
                policy,
                PlaybackQueueStore::new(&dir, None),
                jobs,
            ))
        });
        (handle, keep_open)
    }

    fn computer() -> Computer {
        Computer {
            id: "computer".into(),
            name: "Test Computer".into(),
            host: Some("127.0.0.1".into()),
            port: None,
            token: Some("token".into()),
            via_account: None,
            addresses: None,
        }
    }

    /// A list chosen to play on a computer whose app has closed comes back to be played
    /// here, rather than going nowhere.
    #[test]
    fn a_play_that_cannot_reach_the_computer_is_handed_back() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        // A port nothing listens on: bound, then let go.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (engine, _keep_open) = engine();
        let session = Session::new(
            computer(),
            format!("http://127.0.0.1:{port}"),
            "token".into(),
            engine,
            Arc::new(|| {}),
        );
        let (lost, handed_back) = std::sync::mpsc::channel();
        *session.on_lost.lock().unwrap() = Some(Box::new(move |command| {
            let _ = lost.send(command);
        }));
        session.start(runtime.handle());
        let song = music_core::models::Song {
            id: "a".into(),
            title: "Song A".into(),
            ..Default::default()
        };
        session.send(RemoteCommand::play_songs(
            vec![song],
            0,
            "Album",
            false,
            0.0,
            None,
            false,
        ));
        let command = handed_back.recv_timeout(Duration::from_secs(10)).expect("given up on");
        assert_eq!(command.map(|c| c.action), Some(Action::PlaySongs));
        // Once only: nothing more is sent to it.
        assert!(handed_back.recv_timeout(Duration::from_millis(300)).is_err());
        session.stop();
    }
}
