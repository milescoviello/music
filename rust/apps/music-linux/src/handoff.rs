//! Moving the music between this device and the paired ones, at the press (Swift:
//! `Handoff`'s claim/move/ask/answer). The engine's `ask_all`/`server_queue`/`choose`/
//! `bring` do the work; this keeps the state the press needs -- who answered, who went
//! quiet, the question on screen -- and says what the player screens draw.
//!
//! A press of play with nothing playing here asks every paired device what it plays.
//! One is playing: the question goes up ("move it here, or play here separately?") and
//! the answer carries the music over or leaves it there. None is, but one was listened
//! to more recently: its queue, at the exact place it was paused. None answers: the
//! queue on the server, if another device saved it more recently. Otherwise this
//! device's own queue, as before -- and whether another has newer music is looked at as
//! it plays.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_engine::app::App;
use music_engine::remote::bridge::EnginePlayer;
use music_engine::remote::handoff::{self, Answer};
use music_engine::remote::server::Player;
use music_engine::remote::{HandoffChoice, RemoteNow, RemotePeer};
use music_engine::runtime::EngineHandle;

/// The question on screen: move the music here, or play here separately? His choice
/// (12-03: "Ask"). The player screens show it.
#[derive(Clone, Debug)]
pub struct Question {
    pub device_name: String,
    pub song: Option<String>,
    pub artist: Option<String>,
}

/// The state a press keeps: who went quiet, when the last answer came, the question up.
#[derive(Default)]
pub struct State {
    /// Paired devices that did not answer the last time, and when: asked again, but not
    /// waited for as long, so a laptop asleep in a bag does not slow down every press.
    silent_since: HashMap<String, Instant>,
    /// When a paired device last answered, and last said it was playing: lately, a press
    /// of play asks before playing, to take the music over at the same second.
    last_answer_at: Option<Instant>,
    last_playing_at: Option<Instant>,
    /// Moving: a press while this is true waits for it, then asks again.
    is_moving: bool,
    /// The question up, and the answer it waits for.
    question: Option<Question>,
    asked: Option<Answer>,
    /// The play the press carries -- songs, the place, the source, shuffled: what "Play
    /// Here Separately" plays. (Swift: `pendingPlay`.)
    pending: Option<(Vec<Song>, usize, String, bool)>,
    /// Told when the question goes up or comes down, so the window shows or drops it.
    wake: Option<async_channel::Sender<()>>,
    /// When the server's queue was last looked at.
    server_look_at: Option<Instant>,
}

impl State {
    /// The channel the window listens on, for the question going up or down.
    pub fn set_wake(&mut self, wake: async_channel::Sender<()>) {
        self.wake = Some(wake);
    }

    /// Notes that the question changed, up or down: the window finds out from this.
    fn note_question(&mut self) {
        if let Some(wake) = &self.wake {
            let _ = wake.try_send(());
        }
    }

    /// The play the press carries, for "Play Here Separately".
    pub fn set_pending(&mut self, songs: Vec<Song>, index: usize, source: String, shuffled: bool) {
        self.pending = Some((songs, index, source, shuffled));
    }

    pub fn take_pending(&mut self) -> Option<(Vec<Song>, usize, String, bool)> {
        self.pending.take()
    }

    /// Whether a device went quiet lately (asked again, but not waited on as long).
    pub fn is_quiet(&self, id: &str) -> bool {
        self.silent_since
            .get(id)
            .map(|at| at.elapsed() < Duration::from_secs(300))
            .unwrap_or(false)
    }

    /// Notes a device answered: its quiet mark is lifted.
    pub fn noted_answer(&mut self, id: &str) {
        self.silent_since.remove(id);
    }

    /// Notes a device that did not answer, when it had not already.
    pub fn noted_silent(&mut self, id: &str) {
        if !self.silent_since.contains_key(id) {
            self.silent_since.insert(id.to_string(), Instant::now());
        }
    }

    /// Notes what a watched device said: playing, or every device idle (Swift: `heard`).
    pub fn noted_heard(&mut self, is_playing: bool, none_playing: bool) {
        if is_playing {
            self.last_playing_at = Some(Instant::now());
        } else if none_playing {
            self.last_playing_at = None;
        }
    }
}

impl State {
    /// A press of play with nothing playing here: true when this takes the press over, to
    /// play once it knows from where; false to play this device's own queue straight away.
    /// (Swift: `claimPlay`.)
    pub fn claim(&mut self, has_peers: bool, followed_plays: bool) -> bool {
        if self.is_moving {
            return true;
        }
        // A paired device playing lately -- followed, or so it said to a look -- is asked
        // first, so the music is taken over at the same second. One that only answered,
        // idle, is not waited on: that was every press of play with the desktop open, the
        // second or two before the music.
        let recently_playing = self
            .last_playing_at
            .map(|at| at.elapsed() < Duration::from_secs(120))
            .unwrap_or(false);
        has_peers && (followed_plays || recently_playing)
    }

    /// Notes who answered and who went quiet, after an ask. (Swift: `askAll`.)
    fn note(&mut self, answers: &[Answer], peers: &[RemotePeer]) {
        let answered: Vec<String> = answers.iter().map(|a| a.peer.id.clone()).collect();
        for peer in peers {
            if answered.contains(&peer.id) {
                self.silent_since.remove(&peer.id);
            } else if !self.silent_since.contains_key(&peer.id) {
                self.silent_since.insert(peer.id.clone(), Instant::now());
            }
        }
        if !answers.is_empty() {
            self.last_answer_at = Some(Instant::now());
        }
        if answers.iter().any(|a| a.now.state.is_playing) {
            self.last_playing_at = Some(Instant::now());
        } else if answers.len() == peers.len() {
            self.last_playing_at = None;
        }
    }

    fn server_stale(&self) -> bool {
        self.server_look_at
            .map(|at| at.elapsed() > Duration::from_secs(60))
            .unwrap_or(true)
    }

    fn mark_server_looked(&mut self) {
        self.server_look_at = Some(Instant::now());
    }
}

/// The devices that went quiet lately, asked with the shorter timeout. (Swift:
/// `askAll`'s `silentSince`, five minutes.)
fn quiet_ids(state: &State) -> Vec<String> {
    let mut ids: Vec<String> = state
        .silent_since
        .iter()
        .filter(|(_, since)| since.elapsed() < Duration::from_secs(300))
        .map(|(id, _)| id.clone())
        .collect();
    // And those the home server says are not linked: their apps closed, most likely.
    for id in crate::remote::away_ids() {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// What a press of play put on: the songs, where in them, from what, and shuffled or not.
#[derive(Clone, Debug, Default)]
pub struct Pressed {
    pub songs: Vec<Song>,
    pub index: usize,
    pub source: String,
    pub shuffled: bool,
}

/// The press path: the devices asked, the server only when none of them is playing and
/// it has not been asked lately; the decision made. (Swift: `move(play: true)`.)
pub async fn press(
    app: &Arc<App>,
    engine: EngineHandle,
    volume: Arc<Mutex<f64>>,
    set_volume: Arc<dyn Fn(f64) + Send + Sync>,
    state: Arc<Mutex<State>>,
    pressed: Pressed,
) {
    let player = EnginePlayer::new(engine, volume, set_volume);
    let peers = paired_peers(app);
    let quiet = quiet_ids(&state.lock().unwrap());
    let answers = handoff::ask_all(&peers, move |peer: &RemotePeer| quiet.contains(&peer.id)).await;
    {
        let mut state = state.lock().unwrap();
        state.note(&answers, &peers);
    }
    // While this was asking, something may have started here, or another device been
    // chosen to play to: then it stays.
    if !app.engine_ask(|e| e.playback.is_idle_here()).await.unwrap_or(false) {
        return;
    }
    let none_playing = !answers.iter().any(|a| a.now.state.is_playing);
    let mut server = None;
    if none_playing {
        let stale = state.lock().unwrap().server_stale();
        if stale {
            let client = app.tasks_client();
            server = handoff::server_queue(&client, &app.remote_id(), Duration::from_millis(1500)).await;
            state.lock().unwrap().mark_server_looked();
        }
    }
    let nows: Vec<RemoteNow> = answers.iter().map(|a| a.now.clone()).collect();
    let choice = music_engine::remote::choose(
        &nows,
        server.as_ref().and_then(|queue| queue.changed_at),
        player.last_saved_at(),
    );
    carry(app, &player, answers, server, choice, pressed, state).await;
}

/// The look: the app came to the front, or the window was focused -- or a press went
/// ahead and this checks whether another has newer music (`expect_list`: the queue the
/// press put on, which the carry waits for). With nothing playing here, the player catches
/// up with wherever the music is, paused. (Swift: `look` + `checkAfterPlaying`.)
pub async fn look(
    app: &Arc<App>,
    engine: EngineHandle,
    volume: Arc<Mutex<f64>>,
    set_volume: Arc<dyn Fn(f64) + Send + Sync>,
    state: Arc<Mutex<State>>,
    expect_list: Option<String>,
) {
    let player = EnginePlayer::new(engine, volume, set_volume);
    if !app.engine_ask(|e| e.playback.is_idle_here()).await.unwrap_or(false) {
        return;
    }
    // Only over the press it followed: not if something else has been put on since.
    if let Some(expect) = expect_list {
        let list_id: String = app
            .engine_ask(|e| e.playback.queue().list_id())
            .await
            .unwrap_or_default();
        if list_id != expect {
            return;
        }
    }
    let peers = paired_peers(app);
    let quiet = quiet_ids(&state.lock().unwrap());
    let client = app.tasks_client();
    let (answers, server, choice) = handoff::decide(
        &peers,
        &player,
        move |peer: &RemotePeer| quiet.contains(&peer.id),
        handoff::server_queue(&client, &app.remote_id(), Duration::from_secs(4)),
    )
    .await;
    {
        let mut state = state.lock().unwrap();
        state.note(&answers, &peers);
    }
    carry(app, &player, answers, server, choice, Pressed::default(), state).await;
}

/// The decision carried out: the question when another device is playing, the carry
/// when the music moves, the server's queue when that is the newest, this device's own
/// otherwise. (Swift: `move`'s switch.)
async fn carry(
    app: &Arc<App>,
    player: &EnginePlayer,
    answers: Vec<Answer>,
    server: Option<handoff::ServerQueue>,
    choice: HandoffChoice,
    pressed: Pressed,
    state: Arc<Mutex<State>>,
) {
    let Pressed {
        songs: played,
        index,
        source,
        shuffled,
    } = pressed;
    match choice {
        HandoffChoice::TakeOver { peer } | HandoffChoice::ContinueFrom { peer } => {
            let answer = match answers.into_iter().find(|a| a.peer.id == peer) {
                Some(answer) => answer,
                None => return,
            };
            if answer.now.state.is_playing {
                // Another device is playing: asked, never taken from it unasked.
                let song = answer.now.state.song.as_ref();
                let question = Question {
                    device_name: answer.peer.name.clone(),
                    song: song.map(|s| s.title.clone()),
                    artist: song.and_then(|s| s.artist.clone()),
                };
                let mut state = state.lock().unwrap();
                state.question = Some(question);
                state.asked = Some(answer);
                state.note_question();
                return;
            }
            {
                let mut guard = state.lock().unwrap();
                guard.is_moving = true;
            }
            handoff::bring(player, answer, !played.is_empty(), &app.device_name()).await;
            state.lock().unwrap().is_moving = false;
        }
        HandoffChoice::Server => {
            let Some(server) = server else { return };
            {
                let mut guard = state.lock().unwrap();
                guard.is_moving = true;
            }
            player.adopt(
                server.songs,
                server.current_id.as_deref().unwrap_or(""),
                server.position_seconds,
                &source,
                None,
            );
            player.play(false);
            state.lock().unwrap().is_moving = false;
        }
        HandoffChoice::Here => {
            if !played.is_empty() {
                play_here(app, played, index, &source, shuffled);
            }
        }
    }
}

/// Plays this device's own queue straight away. (Swift: `player.play(handingOff: false)`.)
fn play_here(app: &Arc<App>, songs: Vec<Song>, index: usize, source: &str, shuffled: bool) {
    let source = source.to_string();
    app.engine_send(move |e| e.playback.play_songs(songs, index, &source, shuffled, 0.0, None));
}

/// The answer to the question: true moves the music here and pauses the other device;
/// false plays this device's own queue here and leaves the other playing.
/// (Swift: `answer(moveHere:)`.)
pub async fn answer(
    app: &Arc<App>,
    engine: EngineHandle,
    volume: Arc<Mutex<f64>>,
    set_volume: Arc<dyn Fn(f64) + Send + Sync>,
    state: Arc<Mutex<State>>,
    move_here: bool,
    pressed: Pressed,
) {
    let Pressed {
        songs: played,
        index,
        source,
        shuffled,
    } = pressed;
    let answer = {
        let mut state = state.lock().unwrap();
        state.question = None;
        state.asked = None;
        state.note_question();
        state.asked.take()
    };
    let Some(answer) = answer else { return };
    if move_here {
        let player = EnginePlayer::new(engine, volume, set_volume);
        {
            let mut guard = state.lock().unwrap();
            guard.is_moving = true;
        }
        handoff::bring(&player, answer, true, &app.device_name()).await;
        state.lock().unwrap().is_moving = false;
    } else if !played.is_empty() {
        // Play here separately; the other plays on.
        play_here(app, played, index, &source, shuffled);
    }
}

/// Neither: the question goes, nothing changes. (Swift: `dismissQuestion`.)
pub fn dismiss(state: &Arc<Mutex<State>>) {
    let mut state = state.lock().unwrap();
    state.question = None;
    state.asked = None;
    state.note_question();
}

/// The question on screen, for the player screens to draw.
pub fn question(state: &Arc<Mutex<State>>) -> Option<Question> {
    state.lock().unwrap().question.clone()
}

/// The paired devices, from the file beside the app's own. (Swift: `players.paired`.)
pub fn paired_peers(app: &Arc<App>) -> Vec<RemotePeer> {
    let account = crate::remote::account_token(app);
    match crate::remote::shared() {
        Some(server) => server
            .state
            .lock()
            .unwrap()
            .players
            .paired_peers(&server.id, account.as_deref()),
        None if app.is_test_copy() => Vec::new(),
        None => music_engine::remote::players::Players::load(&app.paths.root.join(music_engine::remote::players::FILE))
            .paired_peers(&app.remote_id(), account.as_deref()),
    }
}
