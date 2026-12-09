//! Following a paired device that plays, while this one is idle (Swift: `Handoff`'s
//! `watch`/`listen`/`heard`/`consider`/`keepUp`/`tick`). One watch per paired device:
//! asked once a while (`v1/now`), then told over the open stream (`v1/now/events`) whenever
//! what it plays changes; out of reach, asked again less and less often, to every fifteen
//! seconds. What it plays becomes this device's own queue, paused, and the time moves
//! here as it moves there.
//!
//! The watch runs on the app's runtime. The bookkeeping the press also reads -- who went
//! quiet, who last said it was playing -- is the press's own [`State`], so the two never
//! disagree.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use music_engine::app::App;
use music_engine::dates::Date;
use music_engine::remote::bridge::EnginePlayer;
use music_engine::remote::handoff::{self, Answer};
use music_engine::remote::{RemoteNow, RemotePeer};
use music_engine::runtime::EngineHandle;

use crate::handoff::State;

/// The device being followed: its id, the address that answered, its last word and when
/// it was read (the place is extrapolated from there).
struct Followed {
    peer_id: String,
    base: String,
    now: RemoteNow,
    read_at: Date,
}

/// The queue taken over from a peer, so later news can tell it still holds that queue.
#[derive(Clone)]
struct Taken {
    peer_id: String,
    list_id: String,
}

/// What the following keeps: the last word of every watched device, the news not yet
/// acted on, the device being followed and the queue taken from it.
#[derive(Default)]
struct Inner {
    latest: HashMap<String, RemoteNow>,
    news: Vec<Answer>,
    catching_up: bool,
    followed: Option<Followed>,
    taken: Option<Taken>,
}

pub struct Hub {
    inner: Mutex<Inner>,
    state: Arc<Mutex<State>>,
    app: Arc<App>,
    engine: EngineHandle,
}

impl Hub {
    pub fn new(app: Arc<App>, engine: EngineHandle, state: Arc<Mutex<State>>) -> Arc<Hub> {
        Arc::new(Hub {
            inner: Mutex::new(Inner::default()),
            state,
            app,
            engine,
        })
    }

    /// Whether this device watches at all: idle here, with somewhere to show it.
    async fn should_watch(&self, peer_id: &str) -> bool {
        // Playing here, or playing to another device: no watching. (Swift: `isIdle`.)
        let playing = !self
            .app
            .engine_ask(|e| e.playback.is_idle_here())
            .await
            .unwrap_or(false);
        let paired = crate::handoff::paired_peers(&self.app).iter().any(|p| p.id == peer_id);
        !playing && paired
    }

    fn following(&self, peer_id: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .followed
            .as_ref()
            .map(|f| f.peer_id == peer_id)
            .unwrap_or(false)
    }

    fn is_quiet(&self, peer_id: &str) -> bool {
        self.state.lock().unwrap().is_quiet(peer_id)
    }

    /// News from a watched device, in order: noted for the press, then acted on one at a
    /// time (a take-over fetches the queue, during which more may come).
    fn heard(self: &Arc<Hub>, answer: Answer) {
        let playing = answer.now.state.is_playing;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.latest.insert(answer.peer.id.clone(), answer.now.clone());
            let any_playing = inner.latest.values().any(|s| s.state.is_playing);
            inner.news.push(answer);
            drop(inner);
            let mut state = self.state.lock().unwrap();
            state.noted_heard(playing, !any_playing);
        }
        let mut inner = self.inner.lock().unwrap();
        if inner.catching_up {
            return;
        }
        inner.catching_up = true;
        drop(inner);
        let hub = self.clone();
        self.app.runtime.spawn(async move {
            loop {
                let next = {
                    let mut inner = hub.inner.lock().unwrap();
                    if inner.news.is_empty() {
                        inner.catching_up = false;
                        break;
                    }
                    inner.news.remove(0)
                };
                hub.consider(next).await;
            }
        });
    }

    /// What was heard, acted on: following it keeps up; a device newly playing is taken
    /// over (paused) and followed.
    async fn consider(&self, answer: Answer) {
        if !(self.should_watch(&answer.peer.id).await) {
            return;
        }
        let following = {
            let inner = self.inner.lock().unwrap();
            inner.followed.as_ref().map(|f| f.peer_id.clone())
        };
        let followed_playing = {
            let inner = self.inner.lock().unwrap();
            inner.followed.as_ref().map(|f| f.now.state.is_playing).unwrap_or(false)
        };
        if following.as_deref() == Some(answer.peer.id.as_str()) {
            self.keep_up(answer).await;
        } else if answer.now.state.is_playing && answer.now.count > 0 && (following.is_none() || !followed_playing) {
            self.keep_up(answer).await;
        }
    }

    /// Shows what the followed device says: its track at its place, paused. The same list
    /// still held: moved to the place it moved to. Another list there, or this one changed:
    /// the whole of it, once, taken over paused.
    async fn keep_up(&self, answer: Answer) {
        let peer_id = answer.peer.id.clone();
        let now = answer.now.clone();
        let read_at = answer.at;
        let place = now.state.elapsed_after(Date::now().time_interval_since(read_at));
        let index = now.state.position;
        // This device's queue, as it stands.
        let local = self
            .app
            .engine_ask(move |e| {
                let queue = e.playback.queue();
                let track = queue
                    .order
                    .get(index)
                    .and_then(|i| queue.tracks.get(*i))
                    .map(|s| s.id.clone());
                (queue.list_id(), queue.order.len(), track)
            })
            .await;
        let Some((list_id, order_len, track_id)) = local else {
            return;
        };
        let taken = self.inner.lock().unwrap().taken.clone();
        let holds_theirs = taken
            .map(|t| t.peer_id == peer_id && t.list_id == now.list_id)
            .unwrap_or(false)
            && list_id == now.list_id
            && order_len == now.count;
        if holds_theirs && track_id.as_deref() == now.state.song.as_ref().map(|s| s.id.as_str()) {
            // The place it moved to: shown there, paused.
            let index = now.state.position;
            let place = place;
            self.app.engine_send(move |e| e.playback.follow(index, place));
        } else {
            // The whole of it, once: fetched and adopted, paused.
            let taken_answer = Answer {
                peer: answer.peer.clone(),
                now: answer.now.clone(),
                base: answer.base.clone(),
                at: answer.at,
            };
            let volume = Arc::new(std::sync::Mutex::new(1.0));
            let set_volume: Arc<dyn Fn(f64) + Send + Sync> = Arc::new(|_| {});
            let player = EnginePlayer::new(self.engine.clone(), volume, set_volume);
            if handoff::bring(&player, taken_answer, false, &self.app.device_name()).await {
                let list_id: String = self
                    .app
                    .engine_ask(|e| e.playback.queue().list_id())
                    .await
                    .unwrap_or_default();
                let mut inner = self.inner.lock().unwrap();
                inner.taken = Some(Taken {
                    peer_id: peer_id.clone(),
                    list_id,
                });
            }
        }
        let mut inner = self.inner.lock().unwrap();
        inner.followed = Some(Followed {
            peer_id,
            base: answer.base,
            now,
            read_at,
        });
        drop(inner);
        self.tick();
    }

    /// The followed device went quiet: its last word stays on screen, standing still.
    fn stand_still(&self, peer_id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(followed) = inner.followed.as_mut() {
            if followed.peer_id == peer_id {
                followed.now.state.is_playing = false;
                followed.now.state.is_buffering = false;
            }
        }
        drop(inner);
        self.tick();
    }

    /// The music moved here: the device followed is let go, and the following ends.
    async fn clear_follow(&self) {
        let peer_id = self.inner.lock().unwrap().followed.as_ref().map(|f| f.peer_id.clone());
        {
            let mut inner = self.inner.lock().unwrap();
            inner.followed = None;
            inner.taken = None;
            inner.latest.clear();
        }
        if let Some(peer_id) = peer_id {
            let peers = crate::handoff::paired_peers(&self.app);
            if let Some(peer) = peers.into_iter().find(|p| p.id == peer_id) {
                handoff::release(&peer, &self.app.device_name()).await;
            }
        }
        self.tick();
    }

    /// The time, four times a second, as the player's own ticks would move it: only while
    /// a device being followed is playing.
    fn tick(&self) {
        let inner = self.inner.lock().unwrap();
        let Some(followed) = inner.followed.as_ref() else {
            self.app.engine_send(|e| e.playback.end_following());
            return;
        };
        let playing = followed.now.state.is_playing && !followed.now.state.is_buffering;
        let seconds = followed
            .now
            .state
            .elapsed_after(Date::now().time_interval_since(followed.read_at));
        drop(inner);
        self.app
            .engine_send(move |e| e.playback.show_followed(seconds, playing));
    }
}

/// The watch of one paired device: asked where it answers, then told over its stream;
/// out of reach, asked again less and less often, to every fifteen seconds.
async fn watch(hub: Arc<Hub>, peer_id: String) {
    let mut wait: f64 = 3.0;
    let mut streams = true;
    loop {
        let peers = crate::handoff::paired_peers(&hub.app);
        let Some(peer) = peers.into_iter().find(|p| p.id == peer_id) else {
            return;
        };
        if !hub.should_watch(&peer_id).await {
            // Playing here, or gone from the pairing: the watch ends; the manager notes it.
            return;
        }
        let quiet = hub.is_quiet(&peer_id);
        let reply = handoff::ask(&peer, if quiet { handoff::QUIET } else { handoff::ASK }).await;
        if let Some(answer) = reply {
            {
                let mut state = hub.state.lock().unwrap();
                state.noted_answer(&peer_id);
            }
            wait = 3.0;
            let base = answer.base.clone();
            hub.heard(answer);
            if streams {
                let started = Instant::now();
                streams = listen(&peer, &base, &hub).await;
                // Ended after a good while: asked again at once. Straight away, or not
                // there to listen to: a second's rest, so nothing spins.
                wait = if streams && started.elapsed() > Duration::from_secs(10) {
                    0.0
                } else {
                    1.0
                };
            } else {
                // An older build: asked each second while followed.
                wait = if hub.following(&peer_id) { 1.0 } else { 3.0 };
            }
        } else {
            {
                let mut state = hub.state.lock().unwrap();
                state.noted_silent(&peer_id);
            }
            if hub.following(&peer_id) {
                hub.stand_still(&peer_id);
            }
            wait = (wait.max(1.5) * 2.0).min(15.0);
        }
        if wait > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        }
    }
}

/// Listens to one device's news until the stream ends. False when it has no such stream,
/// being an older build (a 404); true when it ended for any other reason.
async fn listen(peer: &RemotePeer, base: &str, hub: &Arc<Hub>) -> bool {
    let client = reqwest::Client::new();
    let response = match client
        .get(format!("{base}/v1/now/events"))
        .bearer_auth(&peer.token)
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => return true,
    };
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return false;
    }
    if !response.status().is_success() {
        return true;
    }
    let mut stream = response.bytes_stream();
    let mut event = String::new();
    let mut data = String::new();
    // Whole lines only: a frame may come split across chunks. Silence past the remote's
    // limit (pings come every fifteen seconds) is a dead link.
    let mut pending: Vec<u8> = Vec::new();
    let silence = std::time::Duration::from_secs_f64(music_engine::remote::SILENCE_SECONDS);
    while let Ok(Some(chunk)) = tokio::time::timeout(silence, stream.next()).await {
        let Ok(chunk) = chunk else { break };
        pending.extend_from_slice(&chunk);
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let raw: Vec<u8> = pending.drain(..=end).collect();
            let text = String::from_utf8_lossy(&raw[..raw.len() - 1]);
            let line = text.strip_suffix('\r').unwrap_or(&text);
            if let Some(rest) = line.strip_prefix("event:") {
                event = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(rest.trim_start());
            } else if line.is_empty() {
                if event == "now" {
                    if let Ok(now) = serde_json::from_str::<RemoteNow>(&data) {
                        hub.heard(Answer {
                            peer: peer.clone(),
                            now,
                            base: base.to_string(),
                            at: Date::now(),
                        });
                    }
                }
                event.clear();
                data.clear();
            }
            // A `: ping` and anything else passes by.
        }
    }
    true
}

/// Keeps the watching in step: a watch for every paired device while this one is idle,
/// none while it plays -- and the device followed is let go when the music moves here.
pub fn start(hub: Arc<Hub>) {
    let hub2 = hub.clone();
    hub.app.runtime.spawn(async move {
        let mut running: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
        loop {
            let peers = crate::handoff::paired_peers(&hub2.app);
            // The ones gone from the pairing, and the one that started playing here.
            // Playing here, or playing to another device (whose music must never read as
            // having moved here): the watching stands down. (Swift: `isIdle`.)
            let playing = !hub2.app.engine_ask(|e| e.playback.is_idle_here()).await.unwrap_or(true);
            if playing {
                hub2.clear_follow().await;
            }
            running.retain(|id, handle| {
                let still = peers.iter().any(|p| &p.id == id);
                if !still {
                    handle.abort();
                }
                still
            });
            if !playing {
                for peer in peers {
                    if running.contains_key(&peer.id) {
                        continue;
                    }
                    // The runtime stays out of the move: one clone spawns on it, another
                    // goes into the watch.
                    let spawner = hub2.clone();
                    let watched = hub2.clone();
                    let id = peer.id.clone();
                    running.insert(peer.id.clone(), spawner.app.runtime.spawn(watch(watched, id)));
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}
