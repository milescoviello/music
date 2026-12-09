//! Asking the other computers what they play, and taking it over (Swift: `Handoff`'s
//! asking, `RemotePlayers.ask` and `bring`). The decision itself is [`choose`], kept
//! apart from the network; this is the network around it: every address a peer lists at
//! once, the first good answer winning, and the queue fetched whole from the peer that
//! answered.
//!
//! Runs on the app's runtime, never the engine thread: the answers come back as values
//! the caller hands to the player through the [`Player`](super::server::Player) bridge.

use std::future::Future;
use std::time::Duration;

use futures::FutureExt;
use serde::de::DeserializeOwned;

use crate::dates::Date;
use crate::models::Song;

use super::server::Player;
use super::{HandoffChoice, RemoteHandoffQueue, RemoteNow, RemotePeer, choose};

/// How long a press waits for a device (Swift: 1.2 seconds), and half that for one that
/// went quiet a moment ago -- asked, but not waited on.
pub const ASK: Duration = Duration::from_millis(1200);
pub const QUIET: Duration = Duration::from_millis(500);
/// A device that has not answered for five minutes counts as quiet (Swift: 300).
pub const QUIET_AFTER: Duration = Duration::from_secs(300);
/// The queue is the whole list and takes a while to come (Swift: 10 seconds).
pub const QUEUE: Duration = Duration::from_secs(10);
/// Releasing a device it has handed over to (Swift: 3 seconds).
pub const RELEASE: Duration = Duration::from_secs(3);

/// One peer's answer: what it says it plays, and the address that answered -- the one
/// later calls go to. `at` is when it came, by this clock: the place it describes is
/// extrapolated from there.
pub struct Answer {
    pub peer: RemotePeer,
    pub now: RemoteNow,
    pub base: String,
    pub at: Date,
}

fn base_of(address: &str, port: u16) -> String {
    format!("http://{address}:{port}")
}

/// GETs `path` from every address the peer lists, the first good answer winning
/// (Swift: `RemotePlayers.firstAnswer`). `None` when no address answered in time, or
/// the answer was not the shape asked for.
pub async fn first_answer<T: DeserializeOwned + Send>(
    peer: &RemotePeer,
    path: &str,
    timeout: Duration,
) -> Option<(T, String)> {
    let client = reqwest::Client::new();
    let attempts: Vec<_> = peer
        .addresses
        .iter()
        .map(|address| {
            let client = &client;
            let base = base_of(address, peer.port);
            let token = peer.token.clone();
            // Boxed so the race can hold them: what a request holds mid-flight is not
            // always pinned-friendly.
            async move {
                let response = client
                    .get(format!("{base}/{path}"))
                    .bearer_auth(token)
                    .send()
                    .await
                    .map_err(|_| ())?;
                if !response.status().is_success() {
                    return Err(());
                }
                let bytes = response.bytes().await.map_err(|_| ())?;
                let answer: T = serde_json::from_slice(&bytes).map_err(|_| ())?;
                Ok((answer, base))
            }
            .boxed()
        })
        .collect();
    if attempts.is_empty() {
        return None;
    }
    // The first address to answer well wins; the rest are dropped with it.
    let Ok(Ok(((answer, base), _rest))) = tokio::time::timeout(timeout, futures::future::select_ok(attempts)).await
    else {
        return None;
    };
    Some((answer, base))
}

/// Asks one peer what it plays. The timeout the caller picks: the quiet ones get the
/// shorter one (Swift's `askAll`).
pub async fn ask(peer: &RemotePeer, timeout: Duration) -> Option<Answer> {
    let (now, base) = first_answer::<RemoteNow>(peer, "v1/now", timeout).await?;
    Some(Answer {
        peer: peer.clone(),
        now,
        base,
        at: Date::now(),
    })
}

/// Asks every paired player at once; the ones that answered (Swift: `askAll`). `quiet`
/// says which of them went quiet a moment ago and is asked quicker.
pub async fn ask_all(peers: &[RemotePeer], quiet: impl Fn(&RemotePeer) -> bool) -> Vec<Answer> {
    // Each peer's own timeout, decided before the asking starts.
    let timeouts: Vec<Duration> = peers.iter().map(|peer| if quiet(peer) { QUIET } else { ASK }).collect();
    let asks: Vec<_> = peers
        .iter()
        .zip(timeouts)
        .map(|(peer, timeout)| async move { ask(peer, timeout).await })
        .collect();
    futures::future::join_all(asks).await.into_iter().flatten().collect()
}

/// The whole queue of the peer that answered, for the one taking over (Swift:
/// `bring`'s fetch). `None` when it could not be had -- then the press plays here.
pub async fn fetch_queue(peer: &RemotePeer, timeout: Duration) -> Option<RemoteHandoffQueue> {
    let (queue, _base) = first_answer::<RemoteHandoffQueue>(peer, "v1/queue", timeout).await?;
    if queue.songs.is_empty() {
        return None;
    }
    Some(queue)
}

/// Tells the peer the music has moved: it pauses without telling the server, since this
/// device now owns the queue (Swift: `release`, `to` the taking-over device's name).
pub async fn release(peer: &RemotePeer, to: &str) -> bool {
    let client = reqwest::Client::new();
    let body = serde_json::to_string(&serde_json::json!({ "to": to })).unwrap_or_default();
    for address in &peer.addresses {
        let sent = client
            .post(format!("{}/v1/release", base_of(address, peer.port)))
            .bearer_auth(&peer.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.clone())
            .send()
            .await;
        if let Ok(response) = sent {
            if response.status().is_success() {
                return true;
            }
        }
    }
    false
}

/// The shared queue as another device left it (Swift: `QueueSync.Remote`).
pub struct ServerQueue {
    pub songs: Vec<Song>,
    pub current_id: Option<String>,
    pub position_seconds: f64,
    pub changed_at: Option<Date>,
    pub changed_by: String,
}

/// The shared queue from the music server, unless it is this device's own save, came
/// back without a time, or took too long (Swift: `QueueSync.newest(notSavedBy:within:)`).
pub async fn server_queue(
    client: &music_core::subsonic::SubsonicClient,
    own: &str,
    timeout: Duration,
) -> Option<ServerQueue> {
    let saved = tokio::time::timeout(timeout, client.saved_queue()).await.ok()?.ok()?;
    let songs = saved.entry.filter(|songs| !songs.is_empty())?;
    let changed_at = music_core::server_date::ServerDate::parse(saved.changed.as_deref())
        .map(|at| Date::from_unix(at.timestamp() as f64))?;
    let changed_by = saved.changed_by.unwrap_or_default();
    if changed_by == own {
        return None;
    }
    Some(ServerQueue {
        songs,
        current_id: saved.current,
        position_seconds: saved.position.unwrap_or(0) as f64 / 1000.0,
        changed_at: Some(changed_at),
        changed_by,
    })
}

/// The press-time flow (Swift: `Handoff.move`): the paired devices and the shared queue
/// asked at once, the decision made. The answers and the server's queue come back with
/// it, so the caller can ask its own question and carry the music on; nothing here moves
/// anything yet.
pub async fn decide(
    peers: &[RemotePeer],
    player: &dyn Player,
    quiet: impl Fn(&RemotePeer) -> bool,
    server: impl Future<Output = Option<ServerQueue>> + Send,
) -> (Vec<Answer>, Option<ServerQueue>, HandoffChoice) {
    let (answers, server) = futures::future::join(ask_all(peers, quiet), server).await;
    let nows: Vec<RemoteNow> = answers.iter().map(|answer| answer.now.clone()).collect();
    let server_saved_at = server.as_ref().and_then(|queue| queue.changed_at);
    let choice = choose(&nows, server_saved_at, player.last_saved_at());
    (answers, server, choice)
}

/// Carries the music on from the peer that answered (Swift: `bring`): the queue fetched
/// whole, the place asked once more when the queue took a while, adopted -- and played,
/// if asked to. The peer is released when it had been playing and this one took over.
/// `true` when the music moved here.
pub async fn bring(player: &dyn Player, answer: Answer, play: bool, own_name: &str) -> bool {
    let Answer {
        peer,
        mut now,
        base: _,
        at,
    } = answer;
    let queue = match fetch_queue(&peer, QUEUE).await {
        Some(queue) => queue,
        None => {
            if play {
                player.play(false);
            }
            return false;
        }
    };
    // A long queue takes a while to come: where the other has got to, once more.
    let mut position = queue.position;
    if position != now.state.position || Date::now().time_interval_since(at) > 1.0 {
        if let Some(again) = ask(&peer, ASK).await {
            if again.now.list_id == queue.list_id {
                now = again.now;
                position = now.state.position;
            }
        }
    }
    let Some(current_id) = queue.songs.get(position).map(|song| song.id.clone()) else {
        if play {
            player.play(false);
        }
        return false;
    };
    // Where the other has got to by now, not where it said it was.
    let their_place = now.state.elapsed_after(Date::now().time_interval_since(at));
    let source = if queue.source.is_empty() {
        peer.name.clone()
    } else {
        queue.source.clone()
    };
    let taking_over = now.state.is_playing;
    player.adopt(queue.songs, &current_id, their_place, &source, queue.station);
    if play {
        player.play(false);
        if taking_over {
            // It had been playing: it is paused now, since this device owns the queue.
            // (Swift waits for the track to open and sound before releasing; the
            // engine's own fades cover the gap until they do.)
            release(&peer, own_name).await;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::remote::http::{ControlServer, Registry, router};
    use crate::remote::server::{ServerState, random_token, tests::Recorder};

    fn peer(port: u16, token: &str) -> RemotePeer {
        RemotePeer {
            id: "peer-1".into(),
            name: "Other computer".into(),
            port,
            addresses: vec!["127.0.0.1".into()],
            token: token.into(),
        }
    }

    /// A server with `count` tracks and a token, on a free port; the port and the token
    /// the peer card carries.
    async fn rig(count: usize) -> (u16, String) {
        rig_with(count, "peer-1", "Other computer").await
    }

    async fn rig_with(count: usize, id: &str, name: &str) -> (u16, String) {
        let dir = std::env::temp_dir().join(format!("handoff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let devices = dir.join(".remote-devices.json");
        let token = random_token();
        let mut state = ServerState::load(&devices);
        state.devices.push(crate::remote::server::Device {
            id: crate::dates::SwiftUuid::new_v4(),
            name: name.into(),
            token: token.clone(),
            paired_at: crate::dates::Date::now(),
            last_seen_at: None,
            peer_id: Some(id.into()),
        });
        state.save(&devices);
        let server = Arc::new(ControlServer {
            id: id.into(),
            name: std::sync::RwLock::new(name.to_string()),
            addresses: vec!["127.0.0.1".into()],
            devices_path: devices,
            state: Arc::new(std::sync::Mutex::new(state)),
            local_token: "local".into(),
            player: Arc::new(Recorder::new(count)),
            registry: Arc::new(Registry::new()),
            on_paired: None,
            on_pairing: None,
            local_route: None,
            on_local_quit: None,
            uplink: Default::default(),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = router(server).into_make_service_with_connect_info::<std::net::SocketAddr>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (port, token)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_answer_comes_from_the_peer_that_answers() {
        let (port, token) = rig(0).await;
        let peer = peer(port, &token);
        let answer = ask(&peer, ASK).await;
        assert!(answer.is_some(), "the paired peer answered");
        let answer = answer.unwrap();
        assert_eq!(answer.now.id, "peer-1");
        assert_eq!(answer.base, format!("http://127.0.0.1:{port}"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_wrong_token_is_no_answer() {
        let (port, _token) = rig(0).await;
        let peer = peer(port, "not-the-token");
        assert!(ask(&peer, ASK).await.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_queue_comes_whole_from_the_one_that_plays() {
        let (port, token) = rig(3).await;
        let peer = peer(port, &token);
        let queue = fetch_queue(&peer, QUEUE).await;
        assert!(queue.is_some(), "the queue of a playing peer came");
        assert_eq!(queue.unwrap().songs.len(), 3);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_empty_queue_is_no_queue() {
        let (port, token) = rig(0).await;
        let peer = peer(port, &token);
        assert!(fetch_queue(&peer, QUEUE).await.is_none());
    }

    /// A player that remembers what it was asked to do.
    struct Memo {
        lines: std::sync::Mutex<Vec<String>>,
    }

    impl Player for Memo {
        fn queue(&self) -> crate::queue::PlaybackQueue {
            crate::queue::PlaybackQueue::default()
        }
        fn is_playing(&self) -> bool {
            false
        }
        fn is_buffering(&self) -> bool {
            false
        }
        fn play(&self, handing_off: bool) {
            self.note(format!("play {handing_off}"));
        }
        fn pause(&self) {
            self.note("pause".into());
        }
        fn next(&self) {}
        fn previous(&self) {}
        fn seek(&self, seconds: f64) {
            self.note(format!("seek {seconds}"));
        }
        fn skip(&self, _by: f64) {}
        fn set_speed(&self, _value: f32) {}
        fn start_over(&self) {}
        fn play_songs(
            &self,
            songs: Vec<crate::models::Song>,
            index: usize,
            _source: &str,
            _shuffled: bool,
            _start_at: f64,
            _station: Option<crate::stations::Station>,
        ) {
            self.note(format!("playSongs {} from {}", songs.len(), index));
        }
        fn adopt(
            &self,
            songs: Vec<crate::models::Song>,
            current_id: &str,
            _position: f64,
            _source: &str,
            _station: Option<crate::stations::Station>,
        ) {
            self.note(format!("adopt {} {}", songs.len(), current_id));
        }
        fn play_next(&self, _songs: Vec<crate::models::Song>) {}
        fn add_to_up_next(&self, _songs: Vec<crate::models::Song>) {}
        fn append(&self, _songs: Vec<crate::models::Song>) {}
        fn jump(&self, _order_index: usize) {}
        fn remove_from_queue(&self, _order_index: usize) {}
        fn move_in_queue(&self, _from: usize, _to: usize) {}
        fn clear_queue(&self) {}
        fn toggle_shuffle(&self) {}
        fn cycle_repeat(&self) {}
        fn volume(&self) -> f64 {
            1.0
        }
        fn set_volume(&self, _value: f64) {}
        fn remote_state(&self) -> crate::remote::RemoteState {
            crate::remote::RemoteState::default()
        }
        fn last_saved_at(&self) -> Option<crate::dates::Date> {
            None
        }
        fn release(&self, _to: Option<&str>) {}
    }

    impl Memo {
        fn note(&self, line: String) {
            self.lines.lock().unwrap().push(line);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bring_adopts_the_quiet_peers_queue() {
        let (port, token) = rig(3).await;
        let peer = peer(port, &token);
        let answer = ask(&peer, ASK).await.unwrap();
        let memo = Memo {
            lines: Default::default(),
        };
        let moved = bring(&memo, answer, true, "This computer").await;
        assert!(moved, "the music moved here");
        let lines = memo.lines.lock().unwrap().clone();
        assert!(
            lines.iter().any(|line| line.starts_with("adopt 3 ")),
            "the queue was adopted: {lines:?}"
        );
        assert!(lines.iter().any(|line| line == "play false"), "and played: {lines:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_press_with_nothing_answers_plays_here() {
        let memo = Memo {
            lines: Default::default(),
        };
        let (_answers, _server, choice) = decide(&[], &memo, |_| false, std::future::ready(None)).await;
        assert_eq!(choice, HandoffChoice::Here);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_peer_is_asked_at_once() {
        let (port_a, token_a) = rig_with(0, "peer-a", "A").await;
        let (port_b, token_b) = rig_with(0, "peer-b", "B").await;
        let peers = vec![
            RemotePeer {
                id: "peer-a".into(),
                name: "A".into(),
                port: port_a,
                addresses: vec!["127.0.0.1".into()],
                token: token_a,
            },
            RemotePeer {
                id: "peer-b".into(),
                name: "B".into(),
                port: port_b,
                addresses: vec!["127.0.0.1".into()],
                token: token_b,
            },
        ];
        let answers = ask_all(&peers, |_| false).await;
        assert_eq!(answers.len(), 2);
        let mut ids: Vec<&str> = answers.iter().map(|a| a.now.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["peer-a", "peer-b"]);
    }
}
