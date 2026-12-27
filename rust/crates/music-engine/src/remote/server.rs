//! Every command is a call the desktop's own screens make, on the same `Player`, so a phone playing an album
//! does exactly what a click on it would -- Sweet Fades, Autoplay, the recently played shelf and all.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use music_player::sample_buffer::SampleBuffer;
use rand::Rng;
use serde::{Deserialize, Serialize};

use super::{Action, RemoteCommand, RemoteState};
use crate::dates::{Date, SwiftUuid};
use crate::models::{RepeatMode, Song};
use crate::queue::PlaybackQueue;
use crate::stations::Station;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: SwiftUuid,
    pub name: String,
    pub token: String,
    pub paired_at: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "peerID")]
    pub peer_id: Option<String>,
}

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
pub const LOCAL_DEVICE_ID: &str = "00000000-0000-4000-8000-0000000cafe0";
pub const ACCOUNT_DEVICE_ID: &str = "00000000-0000-4000-8000-0000000acc07";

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

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill(&mut bytes[..]);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Compared in full whatever the first difference, so the time taken says nothing.
fn tokens_equal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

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
    fn volume(&self) -> f64;
    fn set_volume(&self, value: f64);
    fn remote_state(&self) -> RemoteState;
    fn last_saved_at(&self) -> Option<Date>;
    /// Where a handoff is going: pause without telling the server, since the new device now owns the queue.
    fn release(&self, to: Option<&str>);

    fn sound(&self) -> Option<Arc<Mutex<SampleBuffer>>> {
        None
    }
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

    fn window(&self) -> super::RemoteQueue {
        super::RemoteQueue::from_queue(&self.queue())
    }

    /// The list's change key as other devices compare it (`PlaybackQueue.list_id`): a pass over the whole queue,
    /// so asked only when `live().list` moves.
    fn list_id(&self) -> String {
        let queue = self.queue();
        if queue.order.is_empty() {
            String::new()
        } else {
            queue.list_id()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    /// Changes with the list (or its version), never with the time.
    pub list: String,
    pub position: usize,
    pub count: usize,
    pub elapsed_now: f64,
    /// Playing to another device, so the shared queue is that one's to say.
    pub playing_elsewhere: bool,
    pub is_time_moving: bool,
}

/// False for a command that cannot apply: a place no longer in the queue.
pub fn perform(player: &dyn Player, command: &RemoteCommand) -> bool {
    let count = player.queue().order.len();
    let valid = |index: Option<usize>| index.filter(|index| *index < count);

    match command.action {
        // Another device's own commands: played here as they are, never taken for a press of play here, which
        // would look for a device to take the music from.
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
        Action::Quit => return false,
    }
    true
}

pub struct ServerState {
    pub devices: Vec<Device>,
    pub players: super::players::Players,
    pub pairing: Option<Pairing>,
    pub link_key: Option<(String, Date)>,
    /// The paired device a token is; or, for the account's own token, one of its owner's devices, which needs no
    /// pairing.
    pub account_token: Option<String>,
}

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

    /// Writes `last_seen_at` on the paired device (kept for the settings page; saved with the next change rather
    /// than on every request).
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

    /// Pairing again replaces the old token rather than leaving it to pile up.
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

    pub fn meet(&mut self, peer: &super::RemotePeer, device_id: SwiftUuid, address: Option<&str>, path: &Path) {
        if let Some(index) = self.devices.iter().position(|device| device.id == device_id)
            && self.devices[index].peer_id != Some(peer.id.clone())
        {
            self.devices[index].peer_id = Some(peer.id.clone());
            self.save(path);
        }
        self.players.met(peer, address);
    }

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
    Confirmed(String),
    Wrong(u32),
    Expired,
    Gone,
}

#[cfg(test)]
pub(crate) mod tests;
