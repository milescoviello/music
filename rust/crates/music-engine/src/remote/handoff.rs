//! Runs on the app's runtime, never the engine thread: the answers come back as values the caller hands to the
//! player through the [`Player`](super::server::Player) bridge.

use std::future::Future;
use std::time::Duration;

use futures::FutureExt;
use serde::de::DeserializeOwned;

use crate::dates::Date;
use crate::models::Song;

use super::server::Player;
use super::{HandoffChoice, RemoteHandoffQueue, RemoteNow, RemotePeer, choose};

pub const ASK: Duration = Duration::from_millis(1200);
pub const QUIET: Duration = Duration::from_millis(500);
pub const QUIET_AFTER: Duration = Duration::from_secs(300);
pub const QUEUE: Duration = Duration::from_secs(10);
pub const RELEASE: Duration = Duration::from_secs(3);

pub struct Answer {
    pub peer: RemotePeer,
    pub now: RemoteNow,
    pub base: String,
    pub at: Date,
}

fn base_of(address: &str, port: u16) -> String {
    format!("http://{address}:{port}")
}

/// `None` when no address answered in time, or the answer was not the shape asked for.
pub async fn first_answer<T: DeserializeOwned + Send>(
    peer: &RemotePeer,
    path: &str,
    timeout: Duration,
) -> Option<(T, String)> {
    let bases = peer.addresses.iter().map(|address| base_of(address, peer.port));
    first_of(bases.collect(), peer, path, timeout).await
}

async fn first_of<T: DeserializeOwned + Send>(
    bases: Vec<String>,
    peer: &RemotePeer,
    path: &str,
    timeout: Duration,
) -> Option<(T, String)> {
    let client = reqwest::Client::new();
    let attempts: Vec<_> = bases
        .into_iter()
        .map(|base| {
            let client = &client;
            let token = peer.token.clone();
            // Boxed so the race can hold them: what a request holds mid-flight is not always pinned-friendly.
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
    let Ok(Ok(((answer, base), _rest))) = tokio::time::timeout(timeout, futures::future::select_ok(attempts)).await
    else {
        return None;
    };
    Some((answer, base))
}

pub async fn ask(peer: &RemotePeer, timeout: Duration) -> Option<Answer> {
    let (now, base) = first_answer::<RemoteNow>(peer, "v1/now", timeout).await?;
    Some(Answer {
        peer: peer.clone(),
        now,
        base,
        at: Date::now(),
    })
}

pub async fn ask_all(peers: &[RemotePeer], quiet: impl Fn(&RemotePeer) -> bool) -> Vec<Answer> {
    let timeouts: Vec<Duration> = peers.iter().map(|peer| if quiet(peer) { QUIET } else { ASK }).collect();
    let asks: Vec<_> = peers
        .iter()
        .zip(timeouts)
        .map(|(peer, timeout)| async move { ask(peer, timeout).await })
        .collect();
    futures::future::join_all(asks).await.into_iter().flatten().collect()
}

pub async fn fetch_queue(peer: &RemotePeer, answered_at: &str, timeout: Duration) -> Option<RemoteHandoffQueue> {
    let known = vec![answered_at.to_string()];
    let (queue, _) = match first_of::<RemoteHandoffQueue>(known, peer, "v1/queue", timeout).await {
        Some(answer) => answer,
        None => first_answer(peer, "v1/queue", timeout).await?,
    };
    (!queue.songs.is_empty()).then_some(queue)
}

/// Tells the peer the music has moved: it pauses without telling the server, since this device now owns the
/// queue.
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
        if let Ok(response) = sent
            && response.status().is_success()
        {
            return true;
        }
    }
    false
}

pub struct ServerQueue {
    pub songs: Vec<Song>,
    pub current_id: Option<String>,
    pub position_seconds: f64,
    pub changed_at: Option<Date>,
    pub changed_by: String,
}

/// The shared queue from the music server, unless it is this device's own save, came back without a time, or
/// took too long`).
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

/// The answers and the server's queue come back with it, so the caller can ask its own question and carry the
/// music on; nothing here moves anything yet.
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

pub async fn bring(player: &dyn Player, answer: Answer, play: bool, own_name: &str) -> Option<String> {
    let Answer {
        peer,
        mut now,
        base,
        at,
    } = answer;
    let Some(queue) = fetch_queue(&peer, &base, QUEUE).await else {
        if play {
            player.play(false);
        }
        return None;
    };
    let list_id = queue.list_id.clone();
    let mut position = queue.position;
    if (position != now.state.position || Date::now().time_interval_since(at) > 1.0)
        && let Some(again) = ask(&peer, ASK).await
        && again.now.list_id == queue.list_id
    {
        now = again.now;
        position = now.state.position;
    }
    let Some(current_id) = queue.songs.get(position).map(|song| song.id.clone()) else {
        if play {
            player.play(false);
        }
        return None;
    };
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
            release(&peer, own_name).await;
        }
    }
    Some(list_id)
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
        let queue = fetch_queue(&peer, &format!("http://127.0.0.1:{port}"), QUEUE).await;
        assert!(queue.is_some(), "the queue of a playing peer came");
        assert_eq!(queue.unwrap().songs.len(), 3);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_queue_is_asked_for_once_where_the_device_answered() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let counted = asked.clone();
        let queue = RemoteHandoffQueue {
            list_id: "L1".into(),
            songs: vec![crate::models::song("a", "Song A")],
            position: 0,
            source: "Test".into(),
            station: None,
            repeat_mode: Default::default(),
        };
        let body = serde_json::to_string(&queue).unwrap();
        let app = axum::Router::new().route(
            "/v1/queue",
            axum::routing::get(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                std::future::ready(body)
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await });
        let mut peer = peer(port, "any");
        peer.addresses = vec!["127.0.0.1".into(), "localhost".into(), "127.0.0.2".into()];
        let answered_at = format!("http://127.0.0.1:{port}");
        assert!(fetch_queue(&peer, &answered_at, QUEUE).await.is_some());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(fetch_queue(&peer, "http://127.0.0.1:1", QUEUE).await.is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_empty_queue_is_no_queue() {
        let (port, token) = rig(0).await;
        let peer = peer(port, &token);
        assert!(
            fetch_queue(&peer, &format!("http://127.0.0.1:{port}"), QUEUE)
                .await
                .is_none()
        );
    }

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
        assert!(moved.is_some(), "the music moved here");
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
