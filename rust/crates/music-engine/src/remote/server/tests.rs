use super::*;
use crate::models::song;
use std::sync::atomic::{AtomicBool, Ordering};

fn state() -> (ServerState, PathBuf) {
    let dir = std::env::temp_dir().join(format!("remote-state-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    (
        ServerState::load(&dir.join(".remote-devices.json")),
        dir.join(".remote-devices.json"),
    )
}

#[test]
fn the_account_token_is_the_password_keyed_hmac() {
    let token = account_token("hunter2", "Test User");
    assert!(token.starts_with("acct-"));
    assert_eq!(token.len(), 5 + 64);
    assert_eq!(token, account_token("hunter2", "test user"));
    assert_ne!(token, account_token("hunter3", "Test User"));
}

#[test]
fn a_pairing_confirms_once_and_wrong_codes_spent() {
    let (mut state, _path) = state();
    let pairing = state.request_pairing("iPhone");
    assert_eq!(pairing.code.len(), 6);
    assert!(pairing.code.chars().all(|c| c.is_ascii_digit()));

    let wrong: String = pairing.code.chars().map(|c| if c == '0' { '1' } else { '0' }).collect();
    assert!(matches!(state.confirm_code(&wrong), CodeResult::Wrong(4)));
    assert!(matches!(state.confirm_code(&pairing.code), CodeResult::Confirmed(_)));
    assert!(state.pairing.is_none());
    assert!(matches!(state.confirm_code(&pairing.code), CodeResult::Gone));
}

#[test]
fn five_wrong_codes_end_it() {
    let (mut state, _path) = state();
    let pairing = state.request_pairing("iPhone");
    let wrong: String = pairing.code.chars().rev().collect();
    let wrong = if wrong == pairing.code { "000000".into() } else { wrong };
    for left in (1..5).rev() {
        assert!(matches!(state.confirm_code(&wrong), CodeResult::Wrong(n) if n == left));
    }
    assert!(matches!(state.confirm_code(&wrong), CodeResult::Wrong(0)));
    assert!(state.pairing.is_none());
}

#[test]
fn a_new_request_replaces_the_old() {
    let (mut state, _path) = state();
    let first = state.request_pairing("iPhone");
    let second = state.request_pairing("iPad");
    assert_ne!(first.code, second.code);
    assert!(matches!(state.confirm_code(&second.code), CodeResult::Confirmed(_)));
}

#[test]
fn devices_are_kept_and_forgotten() {
    let (mut state, path) = state();
    let token = state.token_for("peer-1", "iPhone");
    assert_eq!(state.devices.len(), 1);
    assert_eq!(state.token_for("peer-1", "iPhone"), token);
    state.save(&path);

    let mut reloaded = ServerState::load(&path);
    assert_eq!(reloaded.devices.len(), 1);
    let device = reloaded.devices[0].clone();
    reloaded.forget(&device, &path);
    assert!(ServerState::load(&path).devices.is_empty());
}

#[test]
fn a_token_is_found_or_not() {
    let (mut state, _path) = state();
    let token = state.token_for("peer-1", "iPhone");
    assert!(state.device_for_token(&token).is_some());
    assert!(state.device_for_token("nope").is_none());
    state.account_token = Some(account_token("pw", "user"));
    let account = state.account_token.clone().unwrap();
    assert!(state.device_for_token(&account).is_some());
}

#[test]
fn grant_replaces_an_older_token_for_the_same_peer() {
    let (mut state, path) = state();
    let peer = super::super::RemotePeer {
        id: "peer-1".into(),
        name: "iPhone".into(),
        port: 47823,
        addresses: vec!["192.0.2.2".into()],
        token: "way-back".into(),
    };
    let first = state.grant("iPhone", Some(&peer), Some("192.0.2.30"), &path);
    let second = state.grant("iPhone", Some(&peer), Some("192.0.2.30"), &path);
    // Pairing again replaces the old token rather than leaving it to pile up.
    assert_eq!(state.devices.len(), 1);
    assert_ne!(first.token, second.token);
    assert!(
        state
            .devices
            .iter()
            .filter(|d| d.peer_id.as_deref() == Some("peer-1"))
            .all(|d| d.token == second.token)
    );
}

pub(crate) struct Recorder {
    queue: PlaybackQueue,
    log: Mutex<Vec<String>>,
    sound: Option<Arc<Mutex<SampleBuffer>>>,
    is_playing: Arc<AtomicBool>,
}

impl Recorder {
    pub(crate) fn new(count: usize) -> Self {
        let tracks: Vec<Song> = (0..count)
            .map(|i| song(&format!("s{}", i), &format!("Track {}", i)))
            .collect();
        Self {
            queue: PlaybackQueue {
                tracks,
                order: (0..count).collect(),
                position: 0,
                ..Default::default()
            },
            log: Mutex::new(Vec::new()),
            sound: None,
            is_playing: Arc::default(),
        }
    }
    pub(crate) fn sounding(sound: Arc<Mutex<SampleBuffer>>, is_playing: Arc<AtomicBool>) -> Self {
        Self {
            sound: Some(sound),
            is_playing,
            ..Self::new(1)
        }
    }
    fn note(&self, line: &str) {
        self.log.lock().unwrap().push(line.into());
    }
}

impl Player for Recorder {
    fn queue(&self) -> PlaybackQueue {
        self.queue.clone()
    }
    fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::SeqCst)
    }
    fn sound(&self) -> Option<Arc<Mutex<SampleBuffer>>> {
        self.sound.clone()
    }
    fn is_buffering(&self) -> bool {
        false
    }
    fn play(&self, _handing_off: bool) {
        self.note("play")
    }
    fn pause(&self) {
        self.note("pause")
    }
    fn next(&self) {
        self.note("next")
    }
    fn previous(&self) {
        self.note("previous")
    }
    fn seek(&self, seconds: f64) {
        self.note(&format!("seek {}", seconds))
    }
    fn skip(&self, by: f64) {
        self.note(&format!("skip {}", by))
    }
    fn set_speed(&self, value: f32) {
        self.note(&format!("speed {}", value))
    }
    fn start_over(&self) {
        self.note("startOver")
    }
    fn play_songs(
        &self,
        songs: Vec<Song>,
        index: usize,
        source: &str,
        _shuffled: bool,
        _start_at: f64,
        _station: Option<Station>,
    ) {
        self.note(&format!("playSongs {} from {} ({})", songs.len(), index, source));
    }
    fn adopt(
        &self,
        songs: Vec<Song>,
        current_id: &str,
        _position_seconds: f64,
        _source: &str,
        _station: Option<Station>,
    ) {
        self.note(&format!("adopt {} {}", songs.len(), current_id));
    }
    fn play_next(&self, songs: Vec<Song>) {
        self.note(&format!("playNext {}", songs.len()))
    }
    fn add_to_up_next(&self, songs: Vec<Song>) {
        self.note(&format!("addToUpNext {}", songs.len()))
    }
    fn append(&self, songs: Vec<Song>) {
        self.note(&format!("append {}", songs.len()))
    }
    fn jump(&self, index: usize) {
        self.note(&format!("jump {}", index))
    }
    fn remove_from_queue(&self, index: usize) {
        self.note(&format!("remove {}", index))
    }
    fn move_in_queue(&self, from: usize, to: usize) {
        self.note(&format!("move {} {}", from, to))
    }
    fn clear_queue(&self) {
        self.note("clearQueue")
    }
    fn toggle_shuffle(&self) {
        self.note("toggleShuffle")
    }
    fn cycle_repeat(&self) {
        self.note("cycleRepeat")
    }
    fn volume(&self) -> f64 {
        1.0
    }
    fn set_volume(&self, value: f64) {
        self.note(&format!("volume {}", value))
    }
    fn remote_state(&self) -> RemoteState {
        RemoteState::default()
    }
    fn last_saved_at(&self) -> Option<Date> {
        None
    }
    fn release(&self, _to: Option<&str>) {}
}

#[test]
fn commands_become_player_calls() {
    let recorder = Recorder::new(5);
    assert!(perform(&recorder, &RemoteCommand::seek(12.0)));
    assert!(perform(&recorder, &RemoteCommand::skip(-5.0)));
    assert!(perform(&recorder, &RemoteCommand::volume(2.0))); // clamped to 1
    assert!(perform(&recorder, &RemoteCommand::at(Action::Jump, 4, None)));
    assert!(!perform(&recorder, &RemoteCommand::at(Action::Jump, 5, None))); // out of the queue
    assert!(perform(&recorder, &RemoteCommand::at(Action::Move, 1, Some(3))));
    assert!(!perform(&recorder, &RemoteCommand::at(Action::Move, 9, None)));
    let log = recorder.log.lock().unwrap();
    assert_eq!(*log, vec!["seek 12", "skip -5", "volume 1", "jump 4", "move 1 3"]);
}

#[test]
fn play_songs_clamps_and_defaults() {
    let recorder = Recorder::new(0);
    let songs = vec![song("a", "A"), song("b", "B")];
    assert!(perform(
        &recorder,
        &RemoteCommand::play_songs(songs.clone(), 9, "Mix", false, 0.0, None, false)
    ));
    assert!(!perform(
        &recorder,
        &RemoteCommand::play_songs(vec![], 0, "Mix", false, 0.0, None, false)
    ));
    let log = recorder.log.lock().unwrap();
    assert_eq!(*log, vec!["playSongs 2 from 1 (Mix)"]);
}

#[test]
fn repeat_cycles_until_it_matches() {
    let recorder = Recorder::new(3);
    assert!(perform(&recorder, &RemoteCommand::repeat(RepeatMode::All)));
    assert!(perform(&recorder, &RemoteCommand::repeat(RepeatMode::One)));
    // The fake queue never moves, so each ask cycles once more; the loop is bounded.
    let log = recorder.log.lock().unwrap();
    assert!(log.iter().filter(|line| *line == "cycleRepeat").count() >= 1);
}
