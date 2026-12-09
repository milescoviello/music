//! What plays here, told to whoever follows it (Swift: `RemoteControlServer`'s `track`,
//! `publish`, `publishNow`, `publishSession`, `ping` and the `uplink`).
//!
//! - The phones' player screens (`/v1/events`): the queue's window when the list or the
//!   window moves, and the state when it says something a listener could not work out.
//! - Devices following this one for a handoff (`/v1/now/events`): `now`, closer than the
//!   remote's second, since lyrics there are lit word by word from it.
//! - The home server (`uplink`, set while `ServerLink` is linked): every frame the others
//!   get, and the shared queue (`session`) while it is this device's to say.
//! - A ping every fifteen seconds while anyone follows, so silence means a dead link.
//!
//! Swift follows the player with Observation; here one thread looks four times a second
//! (or sooner, when poked on a new snapshot) while anyone follows, and sleeps otherwise.

use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use super::http::ControlServer;
use super::{Place, RemoteNow, RemoteQueue, RemoteState, SharedSession, Version, events};
use crate::dates::Date;

/// One frame for the home server: its event name and its JSON data.
pub type UplinkFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// The home server's end of the publisher, and what a newcomer is told the music server
/// is (`RemoteHello.server`).
#[derive(Default)]
pub struct Uplink {
    send: Mutex<Option<UplinkFn>>,
    server: Mutex<Option<String>>,
    wake: (Mutex<bool>, Condvar),
}

impl Uplink {
    pub fn server(&self) -> Option<String> {
        self.server.lock().unwrap().clone()
    }

    pub fn set_server(&self, url: Option<String>) {
        *self.server.lock().unwrap() = url;
    }

    pub fn get(&self) -> Option<UplinkFn> {
        self.send.lock().unwrap().clone()
    }

    /// Something changed: look now rather than at the next tick.
    pub fn poke(&self) {
        let (flag, condvar) = &self.wake;
        *flag.lock().unwrap() = true;
        condvar.notify_one();
    }

    fn wait(&self, timeout: Duration) {
        let (flag, condvar) = &self.wake;
        let mut woken = flag.lock().unwrap();
        if !*woken {
            woken = condvar.wait_timeout(woken, timeout).unwrap().0;
        }
        *woken = false;
    }
}

impl ControlServer {
    /// Linked to the home server, or not any more. A new link is greeted as a follower
    /// is, and told the whole picture. (Swift: `uplink`'s `didSet`.)
    pub fn set_uplink(&self, uplink: Option<UplinkFn>) {
        let fresh = {
            let mut kept = self.uplink.send.lock().unwrap();
            let fresh = kept.is_none() && uplink.is_some();
            *kept = uplink.clone();
            fresh
        };
        if fresh {
            if let Some(send) = uplink {
                let hello = super::RemoteHello {
                    id: self.id.clone(),
                    name: self.name(),
                    server: self.uplink.server(),
                };
                send("hello", &serde_json::to_string(&hello).unwrap_or_default());
            }
        }
        self.uplink.poke();
    }

    /// Asked of this device through the home server (an integration, or another device
    /// with no way here of its own): the routes a relay may use, answered as the HTTP
    /// server would. (Swift: `relayed`.)
    pub fn relayed(&self, method: &str, path: &str, body: Option<&[u8]>) -> (u16, Option<Vec<u8>>) {
        let encode = |value: serde_json::Value| Some(serde_json::to_vec(&value).unwrap_or_default());
        match (method, path) {
            ("GET", "/v1/info") => (
                200,
                encode(
                    serde_json::to_value(super::RemoteInfo {
                        id: self.id.clone(),
                        name: self.name(),
                        version: super::PROTOCOL_VERSION,
                        addresses: Some(self.addresses.clone()),
                    })
                    .unwrap_or_default(),
                ),
            ),
            ("GET", "/v1/now") => (200, encode(serde_json::to_value(self.now()).unwrap_or_default())),
            ("GET", "/v1/queue") => match self.handoff_queue() {
                Some(queue) => (200, encode(serde_json::to_value(queue).unwrap_or_default())),
                None => (404, None),
            },
            ("POST", "/v1/release") => {
                let release: Option<super::RemoteRelease> = body.and_then(|b| serde_json::from_slice(b).ok());
                self.player.release(release.as_ref().and_then(|r| r.to.as_deref()));
                (204, None)
            }
            ("POST", "/v1/command") => {
                let Some(command) = body.and_then(|b| serde_json::from_slice::<super::RemoteCommand>(b).ok()) else {
                    return (400, None);
                };
                // Quitting is the local client's alone.
                if command.action == super::Action::Quit {
                    return (409, None);
                }
                (
                    if super::server::perform(&*self.player, &command) {
                        204
                    } else {
                        409
                    },
                    None,
                )
            }
            // The server already knows every device and where: nothing to keep.
            ("POST", "/v1/peer") => (204, None),
            ("GET", "/v1/clock") => (
                200,
                encode(serde_json::json!({ "uptime": crate::remote::http::system_uptime() })),
            ),
            _ => (404, None),
        }
    }
}

/// What was last said, so only news goes out.
#[derive(Default)]
struct Sent {
    /// The list and the window last sent.
    window: Option<(String, std::ops::Range<usize>)>,
    state: Option<(RemoteState, Instant)>,
    now: Option<(RemoteNow, Instant)>,
    session: Option<(String, usize, usize, bool)>,
    place: Option<Place>,
    joined: u64,
    watched: u64,
    /// The real list id, worked out once per list.
    list: Option<(String, String)>,
}

pub const TICK: Duration = Duration::from_millis(250);

/// Starts following the player for `server`'s followers; ends with the server.
pub fn start(server: &Arc<ControlServer>) {
    let weak: Weak<ControlServer> = Arc::downgrade(server);
    let _ = std::thread::Builder::new()
        .name("remote publish".into())
        .spawn(move || run(weak));
}

fn run(weak: Weak<ControlServer>) {
    let mut sent = Sent::default();
    let mut last_ping = Instant::now();
    loop {
        let Some(server) = weak.upgrade() else { return };
        let uplink = server.uplink.get();
        let followers = server.registry.count() > 0;
        let watchers = server.registry.watcher_count() > 0;
        if !followers && !watchers && uplink.is_none() {
            sent = Sent {
                list: sent.list.take(),
                ..Sent::default()
            };
            last_ping = Instant::now();
        } else {
            let (joined, watched) = server.registry.generations();
            if joined != sent.joined {
                // Everyone is told the whole picture again, which a newcomer needs and
                // the others can take.
                sent.joined = joined;
                sent.window = None;
                sent.state = None;
            }
            if watched != sent.watched {
                sent.watched = watched;
                sent.now = None;
            }
            if (followers || watchers) && last_ping.elapsed().as_secs_f64() >= super::PING_INTERVAL_SECONDS {
                server.registry.ping();
                last_ping = Instant::now();
            }
            publish(&server, &mut sent, uplink.as_ref(), followers, watchers);
        }
        // Sleeps on the server's own bell: a poke (a new snapshot) wakes it sooner.
        server.uplink.wait(TICK);
        drop(server);
        // At most every 50 ms, however often it is poked.
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
}

fn publish(server: &ControlServer, sent: &mut Sent, uplink: Option<&UplinkFn>, followers: bool, watchers: bool) {
    let player = &*server.player;
    let live = player.live();
    let list_id = if live.list.is_empty() {
        String::new()
    } else {
        match &sent.list {
            Some((key, id)) if *key == live.list => id.clone(),
            _ => {
                let id = player.list_id();
                sent.list = Some((live.list.clone(), id.clone()));
                id
            }
        }
    };
    let mut state = player.remote_state();
    state.elapsed = live.elapsed_now;
    let at = Instant::now();

    if watchers || uplink.is_some() {
        publish_now(server, sent, uplink, &live, &list_id, &state, at);
    }
    if let Some(uplink) = uplink {
        publish_session(server, sent, uplink, &live, &list_id, &state);
    }
    if !followers && uplink.is_none() {
        return;
    }
    let range = super::window_range(live.position, live.count);
    if sent.window.as_ref().map(|(list, kept)| (list.as_str(), kept.clone())) != Some((list_id.as_str(), range.clone()))
    {
        sent.window = Some((list_id.clone(), range));
        let window: RemoteQueue = player.window();
        let text = json(&window);
        server.registry.send(events::frame("queue", &text));
        if let Some(uplink) = uplink {
            uplink("queue", &text);
        }
    }
    // Paused, the time stands still, so any move is news: the frame sent at the pause can
    // carry the time from just before the player settled, and nothing would correct it.
    let tolerance = if state.is_playing { 1.0 } else { 0.05 };
    if let Some((previous, when)) = &sent.state {
        if !state.differs_from(previous, at.duration_since(*when).as_secs_f64(), tolerance) {
            return;
        }
    }
    sent.state = Some((state.clone(), at));
    let text = json(&timed(state, &live));
    server.registry.send(events::frame("state", &text));
    if let Some(uplink) = uplink {
        uplink("state", &text);
    }
}

/// `state` as sent, with the car's timing: the song position leaving the speakers now.
/// Kept off the copy compared, since it changes every instant.
fn timed(mut state: RemoteState, live: &super::server::Live) -> RemoteState {
    let latency = 0.0;
    state.media_time = Some((live.elapsed_now - latency).max(0.0));
    state.at_uptime = Some(crate::remote::http::system_uptime());
    state.rate = Some(if state.is_playing && !state.is_buffering {
        state.speed
    } else {
        0.0
    });
    state.output_latency = Some(latency);
    state
}

/// What plays here, to the devices following it, when it is news.
fn publish_now(
    server: &ControlServer,
    sent: &mut Sent,
    uplink: Option<&UplinkFn>,
    live: &super::server::Live,
    list_id: &str,
    state: &RemoteState,
    at: Instant,
) {
    let now = RemoteNow {
        id: server.id.clone(),
        name: server.name(),
        list_id: list_id.to_string(),
        count: live.count,
        state: state.clone(),
        saved_at: server.player.last_saved_at(),
    };
    // Following another device itself, its time is that one's, which the follower can
    // hear from there: only what changes here is news.
    let tolerance = if !state.is_playing && live.is_time_moving {
        f64::INFINITY
    } else {
        0.3
    };
    if let Some((previous, when)) = &sent.now {
        if previous.list_id == now.list_id
            && previous.count == now.count
            && previous.name == now.name
            && !now
                .state
                .differs_from(&previous.state, at.duration_since(*when).as_secs_f64(), tolerance)
        {
            return;
        }
    }
    let text = json(&now);
    sent.now = Some((now, at));
    server.registry.send_watchers(events::frame("now", &text));
    if let Some(uplink) = uplink {
        uplink("now", &text);
    }
}

/// The shared queue, to the home server, when it is this device's to say: playing here,
/// not to another device. News is a new list, a new place in it, play and pause, or the
/// song more than five seconds from where the last one said it would be.
fn publish_session(
    server: &ControlServer,
    sent: &mut Sent,
    uplink: &UplinkFn,
    live: &super::server::Live,
    list_id: &str,
    state: &RemoteState,
) {
    if live.playing_elsewhere || live.count == 0 {
        return;
    }
    let mark = (list_id.to_string(), live.count, live.position, state.is_playing);
    let now = Date::now();
    let jumped = sent
        .place
        .as_ref()
        .is_some_and(|place| place.is_off(live.elapsed_now, state.is_playing, state.speed, now));
    if sent.session.as_ref() == Some(&mark) && !jumped {
        return;
    }
    let Some(queue) = server.handoff_queue() else { return };
    sent.session = Some(mark);
    sent.place = Some(Place {
        elapsed: live.elapsed_now,
        at: now,
    });
    let session = SharedSession {
        version: Version {
            counter: (now.unix() * 1000.0) as i64,
            device: server.id.clone(),
        },
        device: server.id.clone(),
        device_name: server.name(),
        list_id: queue.list_id.clone(),
        count: queue.songs.len(),
        source: queue.source.clone(),
        queue,
        is_playing: state.is_playing,
        elapsed: live.elapsed_now,
        at: now.unix(),
    };
    uplink("session", &json(&session));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::PlaybackQueue;
    use crate::remote::http::{Kind, Registry};
    use crate::remote::server::{Player, ServerState};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A player with three songs queued and the second playing.
    struct Playing {
        playing: AtomicBool,
        commands: Mutex<Vec<String>>,
        started: Instant,
    }

    impl Playing {
        fn queue_of() -> PlaybackQueue {
            let tracks: Vec<_> = ["a", "b", "c"]
                .iter()
                .map(|id| crate::models::song(id, &format!("Song {id}")))
                .collect();
            PlaybackQueue {
                order: (0..tracks.len()).collect(),
                tracks,
                position: 1,
                ..PlaybackQueue::default()
            }
        }
    }

    impl Player for Playing {
        fn queue(&self) -> PlaybackQueue {
            Self::queue_of()
        }
        fn is_playing(&self) -> bool {
            self.playing.load(Ordering::SeqCst)
        }
        fn is_buffering(&self) -> bool {
            false
        }
        fn play(&self, _h: bool) {
            self.playing.store(true, Ordering::SeqCst);
        }
        fn pause(&self) {
            self.commands.lock().unwrap().push("pause".into());
            self.playing.store(false, Ordering::SeqCst);
        }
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
            0.5
        }
        fn set_volume(&self, _v: f64) {}
        fn remote_state(&self) -> RemoteState {
            let queue = Self::queue_of();
            RemoteState {
                song: queue.tracks.get(1).cloned(),
                is_playing: self.is_playing(),
                duration: 200.0,
                // The time runs while playing, as a real player's does.
                elapsed: 12.0
                    + if self.is_playing() {
                        self.started.elapsed().as_secs_f64()
                    } else {
                        0.0
                    },
                speed: 1.0,
                volume: 0.5,
                position: 1,
                ..RemoteState::default()
            }
        }
        fn last_saved_at(&self) -> Option<Date> {
            None
        }
        fn release(&self, _to: Option<&str>) {}
    }

    fn server() -> Arc<ControlServer> {
        let dir = std::env::temp_dir().join(format!("remote-publish-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let devices = dir.join(".remote-devices.json");
        Arc::new(ControlServer {
            id: "this-id".into(),
            name: std::sync::RwLock::new("Test Desk".into()),
            addresses: vec!["192.0.2.10".into()],
            devices_path: devices.clone(),
            state: Arc::new(Mutex::new(ServerState::load(&devices))),
            local_token: "local".into(),
            player: Arc::new(Playing {
                playing: AtomicBool::new(true),
                commands: Mutex::new(Vec::new()),
                started: Instant::now(),
            }),
            registry: Arc::new(Registry::new()),
            on_paired: None,
            on_pairing: None,
            local_route: None,
            on_local_quit: None,
            uplink: Uplink::default(),
        })
    }

    /// The frames that reach `rx` within `wait`.
    fn names(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>, wait: Duration) -> Vec<String> {
        let until = Instant::now() + wait;
        let mut seen = Vec::new();
        while Instant::now() < until {
            match rx.try_recv() {
                Ok(frame) => {
                    let name = frame
                        .lines()
                        .find_map(|l| l.strip_prefix("event: "))
                        .unwrap_or(":ping")
                        .to_string();
                    seen.push(name);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        seen
    }

    #[test]
    fn a_phone_is_told_the_queue_and_the_state_and_a_watcher_now() {
        let server = server();
        start(&server);
        let (_, mut phone) = server.registry.open(Kind::Phone);
        let (_, mut watcher) = server.registry.open(Kind::Watcher);
        server.uplink.poke();
        let phone_saw = names(&mut phone, Duration::from_millis(700));
        assert!(phone_saw.contains(&"queue".to_string()), "{phone_saw:?}");
        assert!(phone_saw.contains(&"state".to_string()), "{phone_saw:?}");
        assert!(
            !phone_saw.contains(&"now".to_string()),
            "phones are not watchers: {phone_saw:?}"
        );
        let watcher_saw = names(&mut watcher, Duration::from_millis(200));
        assert_eq!(watcher_saw.iter().filter(|n| *n == "now").count(), 1, "{watcher_saw:?}");
        assert!(!watcher_saw.contains(&"state".to_string()), "{watcher_saw:?}");
        // Nothing new: nothing more said while the time runs as expected.
        let quiet = names(&mut phone, Duration::from_millis(600));
        assert!(quiet.iter().all(|n| n == ":ping"), "only news goes out: {quiet:?}");
    }

    #[test]
    fn the_home_server_hears_hello_every_frame_and_the_shared_queue() {
        let server = server();
        server.uplink.set_server(Some("http://192.0.2.1:4533".into()));
        let heard: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let into = heard.clone();
        server.set_uplink(Some(Arc::new(move |name: &str, data: &str| {
            into.lock().unwrap().push((name.to_string(), data.to_string()));
        })));
        start(&server);
        std::thread::sleep(Duration::from_millis(500));
        let heard = heard.lock().unwrap().clone();
        let names: Vec<&str> = heard.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names.first(), Some(&"hello"));
        assert!(
            heard[0].1.contains("192.0.2.1:4533"),
            "the music server is said: {}",
            heard[0].1
        );
        for expected in ["now", "session", "queue", "state"] {
            assert!(names.contains(&expected), "{expected} in {names:?}");
        }
        let session: SharedSession =
            serde_json::from_str(&heard.iter().find(|(n, _)| n == "session").unwrap().1).unwrap();
        assert_eq!(session.device, "this-id");
        assert_eq!(session.queue.position, 1);
        assert_eq!(session.count, 3);
    }

    #[test]
    fn a_relayed_command_plays_here_and_quitting_is_refused() {
        let server = server();
        let (status, _) = server.relayed("POST", "/v1/command", Some(br#"{"action":"pause"}"#));
        assert_eq!(status, 204);
        assert!(!server.player.is_playing());
        let (status, _) = server.relayed("POST", "/v1/command", Some(br#"{"action":"quit"}"#));
        assert_eq!(status, 409);
        let (status, body) = server.relayed("GET", "/v1/info", None);
        assert_eq!(status, 200);
        let info: serde_json::Value = serde_json::from_slice(&body.unwrap()).unwrap();
        assert_eq!(info["name"], "Test Desk");
        assert_eq!(server.relayed("GET", "/v1/nothing", None).0, 404);
    }

    #[test]
    fn the_pairing_link_keeps_its_key_until_used() {
        let server = server();
        let first = server.pairing_link(47823, vec!["192.0.2.10".into()]);
        let again = server.pairing_link(47823, vec!["192.0.2.10".into()]);
        assert_eq!(first.key, again.key);
        assert!(first.url().starts_with("music-remote://pair?id=this-id"));
        server.state.lock().unwrap().link_key = None;
        assert_ne!(server.pairing_link(47823, vec![]).key, first.key, "used up: a new one");
    }
}
