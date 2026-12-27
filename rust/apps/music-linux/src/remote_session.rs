//! The stream is retried, sooner at first and every ten seconds after that, so a computer that drops off Wi-Fi
//! for a moment comes back by itself. One silent for longer than [`PATIENCE`], or one a command cannot reach at
//! all, is given up on: this computer goes back to playing itself rather than sending every press to one whose
//! app was closed.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_engine::dates::Date;
use music_engine::remote::players::Computer;
use music_engine::remote::{
    Action, RemoteCommand, RemoteHello, RemoteInfo, RemoteMirror, RemoteNow, RemotePeer, events, pairing,
};
use music_engine::runtime::EngineHandle;
use music_player::sample_buffer::SampleBuffer;
use music_player::sound_frame::SoundFrame;

use crate::remote::Remote;

mod play_on;
mod terminal;

pub use play_on::PlayOnState;
pub use terminal::TerminalDevices;

pub const PATIENCE: Duration = Duration::from_secs(20);
const NO_SOUND_THERE: Duration = Duration::from_secs(30);

/// How a command went: there, or never left for want of a way to the computer (its app closed, the network
/// gone), or not known (it timed out, perhaps after arriving).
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
    pub mirror: Mutex<RemoteMirror>,
    pushed_list: AtomicU64,
    is_hearing: AtomicBool,
    commands: tokio::sync::mpsc::UnboundedSender<RemoteCommand>,
    commands_rx: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<RemoteCommand>>>,
    pending_volume: Mutex<Option<f64>>,
    queued: AtomicU64,
    posted: AtomicU64,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    on_unauthorized: Mutex<Option<Box<dyn Fn() + Send>>>,
    on_lost: Mutex<Option<Box<dyn Fn(Option<RemoteCommand>) + Send>>>,
    last_heard: Mutex<Instant>,
    lost: AtomicBool,
    /// Told when anything the picker or the banner shows changes.
    on_change: Arc<dyn Fn() + Send + Sync>,
    client: reqwest::Client,
}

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
            pushed_list: AtomicU64::new(0),
            is_hearing: AtomicBool::new(false),
            commands,
            commands_rx: Mutex::new(Some(commands_rx)),
            pending_volume: Mutex::new(None),
            queued: AtomicU64::new(0),
            posted: AtomicU64::new(0),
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

    fn push(&self) {
        let (new_list, state) = {
            let mirror = self.mirror.lock().unwrap();
            let version = mirror.list_version();
            let is_new = self.pushed_list.swap(version, Ordering::SeqCst) != version;
            (is_new.then(|| mirror.queue().clone()), mirror.mirrored(Date::now()))
        };
        self.engine.send(move |e| {
            e.playback.mirror(new_list, state);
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
                let is_playing = ticking.mirror.lock().unwrap().state().is_playing;
                if is_playing {
                    ticking.push();
                    ticking.clone().hear_while_watched();
                }
            }
        }));
        if let Some(mut rx) = self.commands_rx.lock().unwrap().take() {
            let sending = self.clone();
            // Each command waits for the one before, so a seek and a play arrive in the order they were made.
            tasks.push(runtime.spawn(async move {
                while let Some(command) = rx.recv().await {
                    if !sending.lost.load(Ordering::SeqCst) && sending.post(&command).await == Delivery::Unreachable {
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

    fn hear_while_watched(self: Arc<Self>) {
        let engine = self.engine.clone();
        tokio::spawn(async move {
            let ring = tokio::task::spawn_blocking(move || engine.ask(|e| e.playback.spectrum()).flatten());
            let Some(ring) = ring.await.ok().flatten() else { return };
            let is_wanted = ring.lock().unwrap().is_watched();
            if !is_wanted || self.is_hearing.swap(true, Ordering::SeqCst) {
                return;
            }
            self.hear(&ring).await;
            self.is_hearing.store(false, Ordering::SeqCst);
        });
    }

    async fn hear(&self, ring: &Mutex<SampleBuffer>) {
        let request = self
            .client
            .get(format!("{}/v1/sound", self.base))
            .bearer_auth(&self.token);
        let Ok(mut response) = request.send().await else { return };
        if !response.status().is_success() {
            tokio::time::sleep(NO_SOUND_THERE).await;
            return;
        }
        let mut parser = events::Parser::new();
        let mut pending: Vec<u8> = Vec::new();
        while let Ok(Ok(Some(chunk))) = tokio::time::timeout(PATIENCE, response.chunk()).await {
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                let raw: Vec<u8> = pending.drain(..=end).collect();
                let event = parser.feed(String::from_utf8_lossy(&raw[..end]).as_ref());
                let frame = event.and_then(|event| SoundFrame::from_hex(&event.data));
                if let Some(frame) = frame {
                    ring.lock().unwrap().hear_from_afar(frame);
                }
            }
            let is_wanted = ring.lock().unwrap().is_watched();
            if !is_wanted || self.lost.load(Ordering::SeqCst) {
                return;
            }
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

    /// Volume follows a finger, so only the latest value is sent once the one before it has gone, rather than
    /// every step of the drag.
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

    /// Waits until every command sent so far has been delivered or has failed (at most a few seconds: a computer
    /// gone quiet must not hold the way back here).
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

#[cfg(test)]
mod tests {
    use super::*;
    use music_engine::controller::{PlaybackController, PlaybackPolicy};
    use music_engine::queue_store::PlaybackQueueStore;
    use music_engine::runtime::{self, Engine};
    use music_player::backend::Backend;
    use music_player::backend::null::NullBackend;
    use music_player::queue_output::QueueOutput;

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

    /// A list chosen to play on a computer whose app has closed comes back to be played here, rather than going
    /// nowhere.
    #[test]
    fn a_play_that_cannot_reach_the_computer_is_handed_back() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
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
        assert!(handed_back.recv_timeout(Duration::from_millis(300)).is_err());
        session.stop();
    }
}
