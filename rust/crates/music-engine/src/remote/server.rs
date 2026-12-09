//! The played-to half of remote players (App/Core/RemoteControlServer.swift): another
//! device's commands played here, and what plays here told to it.
//!
//! Every command is a call the desktop's own screens make, on the same `Player`, so a
//! phone playing an album does exactly what a click on it would -- Sweet Fades,
//! Autoplay, the recently played shelf and all.

use std::path::{Path, PathBuf};

use rand::Rng;
use serde::{Deserialize, Serialize};

use super::{Action, RemoteCommand, RemoteState};
use crate::dates::{Date, SwiftUuid};
use crate::models::{RepeatMode, Song};
use crate::queue::PlaybackQueue;
use crate::stations::Station;

/// A phone that may control this computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: SwiftUuid,
    pub name: String,
    pub token: String,
    pub paired_at: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<Date>,
    /// The device's own id as a player (`RemoteInfo.id`), when it is one too: the token
    /// it was given for a handoff's way back. Nil for a pairing older than that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "peerID")]
    pub peer_id: Option<String>,
}

/// A pairing waiting for its code.
#[derive(Clone, Debug)]
pub struct Pairing {
    pub device: String,
    pub code: String,
    pub expires_at: Date,
    pub tries_left: u32,
}

pub const PAIRING_SECONDS: f64 = 120.0;
pub const PAIRING_TRIES: u32 = 5;
pub const LINK_KEY_SECONDS: f64 = 600.0;
/// The id local clients are known by: none of them is kept.
pub const LOCAL_DEVICE_ID: &str = "00000000-0000-4000-8000-0000000cafe0";
/// The id every device of the account is known by: none of them is kept.
pub const ACCOUNT_DEVICE_ID: &str = "00000000-0000-4000-8000-0000000acc07";

/// The account is the pairing (docs/CONNECT.md, "Trust"): every app signed in to the
/// same music server account is one of its owner's devices. The token is HMAC-SHA256,
/// keyed by the account's password, of the user name (App/Core/AccountTrust.swift).
pub fn account_token(password: &str, username: &str) -> String {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    type HmacSha256 = Hmac<Sha256>;
    let message = format!("music-connect/1|{}", username.to_lowercase());
    let mut mac = HmacSha256::new_from_slice(password.as_bytes()).expect("HMAC takes any key length");
    mac.update(message.as_bytes());
    let code = mac.finalize().into_bytes();
    let mut out = String::from("acct-");
    for byte in code {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}

/// A random 32-byte hex token, as Swift's `randomToken()`.
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill(&mut bytes[..]);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Compared in full whatever the first difference, so the time taken says nothing
/// (Swift's `equal`).
fn tokens_equal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// What the player does with a command. `PlaybackController` implements it; the fake
/// in the tests records.
pub trait Player: Send + Sync {
    fn queue(&self) -> PlaybackQueue;
    fn is_playing(&self) -> bool;
    fn is_buffering(&self) -> bool;
    fn play(&self, handing_off: bool);
    fn pause(&self);
    fn next(&self);
    fn previous(&self);
    fn seek(&self, seconds: f64);
    fn skip(&self, by: f64);
    fn set_speed(&self, value: f32);
    fn start_over(&self);
    #[allow(clippy::too_many_arguments)]
    fn play_songs(
        &self,
        songs: Vec<Song>,
        index: usize,
        source: &str,
        shuffled: bool,
        start_at: f64,
        station: Option<Station>,
    );
    /// Loads without playing, as a queue picked up from another device is.
    fn adopt(&self, songs: Vec<Song>, current_id: &str, position_seconds: f64, source: &str, station: Option<Station>);
    fn play_next(&self, songs: Vec<Song>);
    fn add_to_up_next(&self, songs: Vec<Song>);
    fn append(&self, songs: Vec<Song>);
    fn jump(&self, order_index: usize);
    fn remove_from_queue(&self, order_index: usize);
    fn move_in_queue(&self, from: usize, to: usize);
    fn clear_queue(&self);
    fn toggle_shuffle(&self);
    fn cycle_repeat(&self);
    /// The app's own volume, 0...1, as the other device's slider sets it.
    fn volume(&self) -> f64;
    fn set_volume(&self, value: f64);
    /// What a player screen shows, as of the moment it was read.
    fn remote_state(&self) -> RemoteState;
    /// When this device's queue last changed or moved: who listened last.
    fn last_saved_at(&self) -> Option<Date>;
    /// Where a handoff is going: pause without telling the server, since the new device
    /// now owns the queue.
    fn release(&self, to: Option<&str>);

    /// What the publisher checks four times a second, cheaply: which list, where in it,
    /// and the time to the instant. (Swift reads these off the player directly.)
    fn live(&self) -> Live {
        let queue = self.queue();
        let state = self.remote_state();
        Live {
            list: if queue.order.is_empty() {
                String::new()
            } else {
                queue.list_id()
            },
            position: queue.position,
            count: queue.order.len(),
            elapsed_now: state.elapsed,
            playing_elsewhere: false,
            is_time_moving: state.is_playing,
        }
    }

    /// The stretch of the queue a phone's player screen shows (`RemoteQueue`).
    fn window(&self) -> super::RemoteQueue {
        super::RemoteQueue::from_queue(&self.queue())
    }

    /// The list's change key as other devices compare it (`PlaybackQueue.list_id`): a
    /// pass over the whole queue, so asked only when `live().list` moves.
    fn list_id(&self) -> String {
        let queue = self.queue();
        if queue.order.is_empty() {
            String::new()
        } else {
            queue.list_id()
        }
    }
}

/// See `Player::live`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    /// Changes with the list (or its version), never with the time.
    pub list: String,
    pub position: usize,
    pub count: usize,
    pub elapsed_now: f64,
    /// Playing to another device, so the shared queue is that one's to say.
    pub playing_elsewhere: bool,
    /// The time moves: playing here, or followed from a device that plays.
    pub is_time_moving: bool,
}

/// The command switch (Swift `perform`). False for a command that cannot apply: a place
/// no longer in the queue.
pub fn perform(player: &dyn Player, command: &RemoteCommand) -> bool {
    let count = player.queue().order.len();
    let valid = |index: Option<usize>| index.filter(|index| *index < count);

    match command.action {
        // Another device's own commands: played here as they are, never taken for a
        // press of play here, which would look for a device to take the music from.
        Action::Play => player.play(false),
        Action::Pause => player.pause(),
        Action::Toggle => {
            if player.is_playing() {
                player.pause()
            } else {
                player.play(false)
            }
        }
        Action::Next => player.next(),
        Action::Previous => player.previous(),
        Action::Seek => {
            let Some(seconds) = command.seconds else {
                return false;
            };
            player.seek(seconds.max(0.0));
        }
        Action::Skip => {
            let Some(seconds) = command.seconds else {
                return false;
            };
            player.skip(seconds);
        }
        Action::Speed => {
            let Some(value) = command.value else {
                return false;
            };
            player.set_speed(value as f32);
        }
        Action::Volume => {
            let Some(value) = command.value else {
                return false;
            };
            player.set_volume(value.clamp(0.0, 1.0));
        }
        Action::StartOver => player.start_over(),
        Action::PlaySongs => {
            let Some(songs) = &command.songs else {
                return false;
            };
            if songs.is_empty() {
                return false;
            }
            let index = (command.index.unwrap_or(0)).min(songs.len() - 1);
            let source = command.source.clone().unwrap_or_else(|| "Queue".into());
            if command.paused == Some(true) {
                player.adopt(
                    songs.clone(),
                    &songs[index].id,
                    command.seconds.unwrap_or(0.0),
                    &source,
                    None,
                );
            } else {
                player.play_songs(
                    songs.clone(),
                    index,
                    &source,
                    command.shuffled.unwrap_or(false),
                    command.seconds.unwrap_or(0.0),
                    command.station.clone(),
                );
            }
        }
        Action::PlayNext => {
            let Some(songs) = &command.songs else {
                return false;
            };
            player.play_next(songs.clone());
        }
        Action::AddToUpNext => {
            let Some(songs) = &command.songs else {
                return false;
            };
            player.add_to_up_next(songs.clone());
        }
        Action::Append => {
            let Some(songs) = &command.songs else {
                return false;
            };
            player.append(songs.clone());
        }
        Action::Jump => {
            let Some(index) = valid(command.index) else {
                return false;
            };
            player.jump(index);
        }
        Action::Remove => {
            let Some(index) = valid(command.index) else {
                return false;
            };
            player.remove_from_queue(index);
        }
        Action::Move => {
            let Some(index) = valid(command.index) else {
                return false;
            };
            let Some(destination) = command.to else {
                return false;
            };
            // `count` is the end: the destination is counted before the row is lifted out.
            player.move_in_queue(index, destination.min(count));
        }
        Action::ClearQueue => player.clear_queue(),
        Action::Shuffle => {
            let Some(on) = command.shuffled else {
                return false;
            };
            if player.queue().is_shuffled != on {
                player.toggle_shuffle();
            }
        }
        Action::Repeat => {
            let Some(mode) = command.repeat_mode else {
                return false;
            };
            for _ in RepeatMode::ALL {
                if player.queue().repeat_mode == mode {
                    break;
                }
                player.cycle_repeat();
            }
        }
        // `playItem` needs the car's provider; the server routes it (see `car` below).
        Action::PlayItem => return false,
        // Handled in `handle`, for the local client only; anyone else gets a 409.
        Action::Quit => return false,
    }
    true
}

/// The server's own state: devices, the pairing on show, and the streams.
pub struct ServerState {
    pub devices: Vec<Device>,
    /// The computers this one can hand playback to and play to: what a pairing or an
    /// introduction brings, what the network and the home server show (Swift:
    /// `RemotePlayers`' persisted `computers`, `.remote-players.json`).
    pub players: super::players::Players,
    pub pairing: Option<Pairing>,
    /// The key in the QR code now on show, good for ten minutes.
    pub link_key: Option<(String, Date)>,
    /// The paired device a token is; or, for the account's own token, one of its owner's
    /// devices, which needs no pairing.
    pub account_token: Option<String>,
}

/// Where the computers live, beside the devices.
fn players_path(devices_path: &Path) -> PathBuf {
    devices_path.with_file_name(super::players::FILE)
}

pub(crate) fn write_json<T: serde::Serialize>(path: &Path, value: &T) {
    let data = serde_json::to_vec(value).unwrap_or_default();
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let temporary = path.with_extension("json.new");
    if std::fs::write(&temporary, data).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
        }
        let _ = std::fs::rename(&temporary, path);
    }
}

impl ServerState {
    pub fn load(path: &Path) -> Self {
        let devices = std::fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice::<Vec<Device>>(&data).ok())
            .unwrap_or_default();
        let players = super::players::Players::load(&players_path(path));
        Self {
            devices,
            players,
            pairing: None,
            link_key: None,
            account_token: None,
        }
    }

    pub fn save(&self, path: &Path) {
        write_json(path, &self.devices);
    }

    /// The token `peer_id` may use here, made the first time it is asked for.
    pub fn token_for(&mut self, peer_id: &str, peer_name: &str) -> String {
        if let Some(device) = self
            .devices
            .iter()
            .find(|device| device.peer_id.as_deref() == Some(peer_id))
        {
            return device.token.clone();
        }
        let device = Device {
            id: SwiftUuid::new_v4(),
            name: peer_name.into(),
            token: random_token(),
            paired_at: Date::now(),
            last_seen_at: None,
            peer_id: Some(peer_id.into()),
        };
        let token = device.token.clone();
        self.devices.push(device);
        token
    }

    /// The paired device a token is; the account's own token answers as one of its
    /// owner's devices. Writes `last_seen_at` on the paired device (kept for the settings
    /// page; saved with the next change rather than on every request).
    pub fn device_for_token(&mut self, given: &str) -> Option<Device> {
        if let Some(index) = self
            .devices
            .iter()
            .position(|device| tokens_equal(&device.token, given))
        {
            self.devices[index].last_seen_at = Some(Date::now());
            return Some(self.devices[index].clone());
        }
        if let Some(account) = &self.account_token
            && tokens_equal(account, given)
        {
            return Some(Device {
                id: SwiftUuid::parse_str(ACCOUNT_DEVICE_ID).ok()?,
                name: "One of your devices".into(),
                token: given.into(),
                paired_at: Date::distant_past(),
                last_seen_at: None,
                peer_id: None,
            });
        }
        None
    }

    pub fn forget(&mut self, device: &Device, path: &Path) {
        self.devices.retain(|kept| kept.id != device.id);
        self.save(path);
    }

    /// A new token for a device that has just paired, and, if it plays too, it added to
    /// the devices this one plays to, with the token it gave for the way back. Pairing
    /// again replaces the old token rather than leaving it to pile up.
    pub fn grant(
        &mut self,
        name: &str,
        peer: Option<&super::RemotePeer>,
        address: Option<&str>,
        path: &Path,
    ) -> Device {
        if let Some(peer) = peer {
            self.devices
                .retain(|device| device.peer_id.as_deref() != Some(peer.id.as_str()));
            self.players.met(peer, address);
        }
        let device = Device {
            id: SwiftUuid::new_v4(),
            name: name.into(),
            token: random_token(),
            paired_at: Date::now(),
            last_seen_at: None,
            peer_id: peer.map(|peer| peer.id.clone()),
        };
        self.devices.push(device.clone());
        self.save(path);
        device
    }

    /// A paired device saying who it is as a player, where, and with what token.
    pub fn meet(&mut self, peer: &super::RemotePeer, device_id: SwiftUuid, address: Option<&str>, path: &Path) {
        if let Some(index) = self.devices.iter().position(|device| device.id == device_id)
            && self.devices[index].peer_id != Some(peer.id.clone())
        {
            self.devices[index].peer_id = Some(peer.id.clone());
            self.save(path);
        }
        // The introduction is kept whatever the devices say: the addresses move.
        self.players.met(peer, address);
    }

    /// A pairing waiting for its code: two minutes, five wrong tries, a new request
    /// replaces it.
    pub fn request_pairing(&mut self, device: &str) -> Pairing {
        let device: String = device.chars().take(60).collect();
        let code = format!("{:06}", rand::rng().random_range(0..1_000_000u32));
        let pairing = Pairing {
            device: if device.is_empty() { "A phone".into() } else { device },
            code,
            expires_at: Date::now().adding(PAIRING_SECONDS),
            tries_left: PAIRING_TRIES,
        };
        self.pairing = Some(pairing.clone());
        pairing
    }

    pub fn cancel_pairing(&mut self) -> Option<Pairing> {
        self.pairing.take()
    }

    /// The code check: digits only, compared in full.
    pub fn confirm_code(&mut self, code: &str) -> CodeResult {
        let Some(pairing) = self.pairing.as_mut() else {
            return CodeResult::Gone;
        };
        if pairing.expires_at <= Date::now() {
            self.pairing = None;
            return CodeResult::Expired;
        }
        let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits != pairing.code {
            pairing.tries_left = pairing.tries_left.saturating_sub(1);
            if pairing.tries_left == 0 {
                self.pairing = None;
                return CodeResult::Wrong(0);
            }
            return CodeResult::Wrong(pairing.tries_left);
        }
        let device = pairing.device.clone();
        self.pairing = None;
        CodeResult::Confirmed(device)
    }
}

#[derive(Debug)]
pub enum CodeResult {
    /// The code was right: the pairing is spent and the device name is this.
    Confirmed(String),
    /// Wrong, with this many tries left.
    Wrong(u32),
    /// Expired or gone: nothing to confirm against.
    Expired,
    Gone,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::models::song;
    use std::sync::Mutex;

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
        // The same account, any case: the same token.
        assert_eq!(token, account_token("hunter2", "test user"));
        assert_ne!(token, account_token("hunter3", "Test User"));
    }

    #[test]
    fn a_pairing_confirms_once_and_wrong_codes_spent() {
        let (mut state, _path) = state();
        let pairing = state.request_pairing("iPhone");
        assert_eq!(pairing.code.len(), 6);
        assert!(pairing.code.chars().all(|c| c.is_ascii_digit()));

        // Wrong, but not the last try.
        let wrong: String = pairing.code.chars().map(|c| if c == '0' { '1' } else { '0' }).collect();
        assert!(matches!(state.confirm_code(&wrong), CodeResult::Wrong(4)));
        // Right.
        assert!(matches!(state.confirm_code(&pairing.code), CodeResult::Confirmed(_)));
        assert!(state.pairing.is_none());
        // Gone: a second confirm finds nothing.
        assert!(matches!(state.confirm_code(&pairing.code), CodeResult::Gone));
    }

    #[test]
    fn five_wrong_codes_end_it() {
        let (mut state, _path) = state();
        let pairing = state.request_pairing("iPhone");
        // A code guaranteed wrong: the pairing's own, reversed where it can be.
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
        // The same peer asks again: the same token.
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
            addresses: vec!["10.0.0.2".into()],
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

    // MARK: - The command switch

    pub(crate) struct Recorder {
        queue: PlaybackQueue,
        log: Mutex<Vec<String>>,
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
            false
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
        // off -> all: one cycle.
        assert!(perform(&recorder, &RemoteCommand::repeat(RepeatMode::One)));
        // The fake queue never moves, so each ask cycles once more; the loop is bounded.
        let log = recorder.log.lock().unwrap();
        assert!(log.iter().filter(|line| *line == "cycleRepeat").count() >= 1);
    }
}
