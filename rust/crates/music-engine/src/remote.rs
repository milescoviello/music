//! The remote control protocol (App/Core/RemoteControl.swift): the wire between the
//! phone and the desktop. Both ends are this code, so what is here is what each end can
//! rely on of the other: the JSON a terminal can type, the window's arithmetic, and the
//! phone's translation of its places back into the desktop's.
//!
//! - Discovery: DNS-SD over mDNS, `_music-remote._tcp`, TXT `id=<uuid>` and `v=1`.
//! - Pairing: a six-digit code (two minutes, five tries) or a QR key; one token per
//!   device until forgotten on either side.
//! - Commands: `POST /v1/command`, one flat `RemoteCommand`, 204.
//! - State: `GET /v1/events`, server-sent events -- `hello`, `queue`, `state`, `now`.
//!
//! The HTTP server itself lives in `remote::server`.

use serde::{Deserialize, Serialize};

#[cfg(feature = "avahi")]
pub mod avahi;
pub mod bridge;
#[cfg(feature = "avahi")]
pub mod browse;
pub mod handoff;
pub mod http;
pub mod players;
pub mod publish;
pub mod server;

use crate::dates::Date;
use crate::models::{RepeatMode, Song};
use crate::queue::PlaybackQueue;
use crate::stations::Station;

pub const SERVICE_TYPE: &str = "_music-remote._tcp";
pub const DEFAULT_PORT: u16 = 47823;
pub const PROTOCOL_VERSION: i64 = 1;
/// How long the stream may stay silent before the phone gives up on it. The desktop
/// pings every 15 seconds.
pub const SILENCE_SECONDS: f64 = 40.0;
pub const PING_INTERVAL_SECONDS: f64 = 15.0;

/// What a desktop says about itself, before any pairing: `GET /v1/info`, and the TXT
/// record's `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteInfo {
    /// Stable for the installation.
    pub id: String,
    pub name: String,
    pub version: i64,
    /// Every address it can be reached at -- the LAN's and Tailscale's -- so a device
    /// that has seen it once can find it again on another network. Absent from older
    /// builds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addresses: Option<Vec<String>>,
}

impl RemoteInfo {
    pub fn new(id: &str, name: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: PROTOCOL_VERSION,
            addresses: None,
        }
    }
}

pub mod pairing {
    use serde::{Deserialize, Serialize};

    use super::RemotePeer;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Request {
        pub device: String,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Confirm {
        pub device: String,
        pub code: String,
        /// The pairing device as a player in its own right, with a token for the way
        /// back: one pairing lets either end hand playback to the other (`Handoff`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub peer: Option<RemotePeer>,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct Grant {
        pub token: String,
        pub id: String,
        pub name: String,
    }
}

/// A device introducing itself as one that can be played to and handed off from: who it
/// is, where it listens, and the token it will accept from the device it tells. Sent in
/// a pairing's `Confirm`, and as `POST /v1/peer` each time a paired device is reached, so
/// either end always knows the other's current addresses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePeer {
    pub id: String,
    pub name: String,
    pub port: u16,
    pub addresses: Vec<String>,
    pub token: String,
}

/// What a device is playing right now, for a handoff to decide on: `GET /v1/now`. Small,
/// so it can be asked of every paired device on each press of play.
///
/// `GET /v1/now/events` is the same as a server-sent event stream, for a device
/// following this one: a `now` event at once and then only with news -- another track or
/// list, a pause, a seek, a time a third of a second from where the last one puts it --
/// and a `: ping` every 15 seconds. An older build answers 404, and is asked instead.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteNow {
    pub id: String,
    pub name: String,
    /// Empty when nothing is queued here.
    #[serde(rename = "listID")]
    pub list_id: String,
    pub count: usize,
    pub state: RemoteState,
    /// When this device's queue last changed or moved: who listened last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<Date>,
}

/// The whole queue, for a device taking playback over: `GET /v1/queue`. Every track in
/// play order, not `RemoteQueue`'s window, because the one taking over keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHandoffQueue {
    #[serde(rename = "listID")]
    pub list_id: String,
    pub songs: Vec<Song>,
    /// Place in `songs` of the current track.
    pub position: usize,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<Station>,
    pub repeat_mode: RepeatMode,
}

/// Where a handoff is going, so the device let go can say so: `POST /v1/release`, which
/// pauses it without telling the server, since the new device now owns the queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteRelease {
    pub to: Option<String>,
}

/// The pairing code as a link, for the desktop to show as a QR code and the iPhone's
/// camera to open: `music-remote://pair?id=…&n=…&p=47823&a=192.168.0.20,100.64.0.7&k=…`.
/// The key is a pairing code too long to guess, good for ten minutes, so scanning it is
/// the whole pairing: nothing to type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingLink {
    pub id: String,
    pub name: String,
    pub port: u16,
    pub addresses: Vec<String>,
    pub key: String,
}

pub const PAIRING_SCHEME: &str = "music-remote";

impl PairingLink {
    pub fn url(&self) -> String {
        format!(
            "{}://pair?id={}&n={}&p={}&a={}&k={}",
            PAIRING_SCHEME,
            encode(&self.id),
            encode(&self.name),
            self.port,
            encode(&self.addresses.join(",")),
            encode(&self.key),
        )
    }

    pub fn parse(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        if !scheme.eq_ignore_ascii_case(PAIRING_SCHEME) {
            return None;
        }
        let (host, query) = rest.split_once('?')?;
        if !host.eq_ignore_ascii_case("pair") {
            return None;
        }
        let mut items: Vec<(String, String)> = Vec::new();
        for item in query.split('&') {
            if item.is_empty() {
                continue;
            }
            match item.split_once('=') {
                Some((name, value)) => items.push((decode(name), decode(value))),
                None => items.push((decode(item), String::new())),
            }
        }
        let value = |name: &str| {
            items
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v)
                .filter(|v| !v.is_empty())
        };
        let id = value("id")?;
        let key = value("k")?;
        let addresses: Vec<String> = value("a")?
            .split(',')
            .map(str::to_string)
            .filter(|a| !a.is_empty())
            .collect();
        if addresses.is_empty() {
            return None;
        }
        Some(Self {
            id: id.clone(),
            name: value("n").map(|v| v.clone()).unwrap_or_else(|| "Computer".to_string()),
            port: value("p").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT),
            addresses,
            key: key.clone(),
        })
    }
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            // What `URLComponents` leaves as it is in a query value (`urlQueryAllowed`, less
            // the separators): the addresses' commas stay commas, so the QR code is the size
            // Swift's is.
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b','
            | b':'
            | b'@'
            | b'/'
            | b'?'
            | b'!'
            | b'$'
            | b'\''
            | b'('
            | b')'
            | b'*'
            | b';' => out.push(byte as char),
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Which device a press of play should take the music from, if any: the decision at the
/// heart of `Handoff`, kept apart from the network so it can be tested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffChoice {
    /// Another device is playing: take it over at its exact place, and pause it.
    TakeOver { peer: String },
    /// Another paired device was listened to last, and is paused: carry on from it.
    ContinueFrom { peer: String },
    /// The queue on the server is the newest, saved by a device not reachable directly.
    Server,
    /// This device's own queue is the newest: just play.
    Here,
}

/// `peers` are the devices that answered; `serverSavedAt` is when the server's queue was
/// saved by some other device, if it was; `localSavedAt` is this device's own. A second's
/// leeway, because two devices' clocks are never quite the same.
pub fn choose(peers: &[RemoteNow], server_saved_at: Option<Date>, local_saved_at: Option<Date>) -> HandoffChoice {
    let candidates: Vec<&RemoteNow> = peers.iter().filter(|peer| peer.count > 0).collect();
    let saved = |peer: &RemoteNow| peer.saved_at.unwrap_or_else(Date::distant_past);
    if let Some(playing) =
        candidates
            .iter()
            .filter(|peer| peer.state.is_playing)
            .fold(None::<&&RemoteNow>, |best, peer| match best {
                Some(best) if saved(best) >= saved(peer) => Some(best),
                _ => Some(peer),
            })
    {
        return HandoffChoice::TakeOver {
            peer: playing.id.clone(),
        };
    }
    let local = local_saved_at.unwrap_or_else(Date::distant_past);
    // The newest peer's saved time, first among equals.
    let mut newest_peer: Option<(String, Date)> = None;
    for peer in candidates
        .iter()
        .filter_map(|peer| peer.saved_at.map(|at| (peer.id.clone(), at)))
    {
        let better = newest_peer.as_ref().map_or(true, |(_, kept)| peer.1 > *kept);
        if better {
            newest_peer = Some(peer);
        }
    }
    let peer_is_newer = newest_peer.as_ref().map_or(false, |(_, at)| *at > local.adding(1.0));
    let server_is_newer = server_saved_at.map_or(false, |at| at > local.adding(1.0));
    match (peer_is_newer, server_is_newer) {
        (true, true) => {
            // The same pause usually lands in both; the device itself has the exact one.
            let server = server_saved_at.unwrap();
            let (peer, at) = newest_peer.unwrap();
            if server > at.adding(5.0) {
                HandoffChoice::Server
            } else {
                HandoffChoice::ContinueFrom { peer }
            }
        }
        (true, false) => HandoffChoice::ContinueFrom {
            peer: newest_peer.unwrap().0,
        },
        (false, true) => HandoffChoice::Server,
        (false, false) => HandoffChoice::Here,
    }
}

/// Sent once at the start of the event stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHello {
    pub id: String,
    pub name: String,
    /// The Navidrome server the desktop plays from. The phone warns when it is not its
    /// own, since its songs' ids would mean nothing there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

/// One thing for the player to do. Which fields mean anything depends on `action`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCommand {
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub songs: Option<Vec<Song>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shuffled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_mode: Option<RepeatMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<Station>,
    /// `playItem`: what to play, as `RemoteCarBrowse.Item` names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    /// To `seconds`.
    Seek,
    /// By `seconds`, either way.
    Skip,
    /// To `value`, 0.5...2.
    Speed,
    /// To `value`, 0...1.
    Volume,
    StartOver,
    /// `songs`, from `index`, called `source`; `shuffled`, `seconds` into the first,
    /// `station`; `paused` to load without playing, as a queue picked up from another
    /// device is.
    PlaySongs,
    PlayNext,
    AddToUpNext,
    Append,
    /// To `index`.
    Jump,
    /// The track at `index`.
    Remove,
    /// From `index` to `to`.
    Move,
    ClearQueue,
    /// Until the queue is `shuffled`.
    Shuffle,
    /// Until the queue repeats `repeatMode`.
    Repeat,
    /// `kind` (album, artist, playlist) `id`, from `index`, `shuffled`: for a remote
    /// that browses with `GET /v1/browse` and has no songs of its own to send.
    PlayItem,
    /// Ends a headless engine with no window open. The local token only (`engine.json`):
    /// a paired phone cannot quit the computer's player.
    Quit,
}

impl RemoteCommand {
    pub fn new(action: Action) -> Self {
        Self {
            action,
            seconds: None,
            value: None,
            index: None,
            to: None,
            songs: None,
            source: None,
            shuffled: None,
            paused: None,
            repeat_mode: None,
            station: None,
            kind: None,
            id: None,
        }
    }

    pub fn seek(to: f64) -> Self {
        Self {
            action: Action::Seek,
            seconds: Some(to),
            ..Self::new(Action::Seek)
        }
    }

    pub fn skip(by: f64) -> Self {
        Self {
            action: Action::Skip,
            seconds: Some(by),
            ..Self::new(Action::Skip)
        }
    }

    pub fn speed(value: f32) -> Self {
        Self {
            action: Action::Speed,
            value: Some(value as f64),
            ..Self::new(Action::Speed)
        }
    }

    pub fn volume(value: f64) -> Self {
        Self {
            action: Action::Volume,
            value: Some(value),
            ..Self::new(Action::Volume)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn play_songs(
        songs: Vec<Song>,
        index: usize,
        source: &str,
        shuffled: bool,
        start_at: f64,
        station: Option<Station>,
        paused: bool,
    ) -> Self {
        Self {
            action: Action::PlaySongs,
            songs: Some(songs),
            index: Some(index),
            source: Some(source.into()),
            shuffled: if shuffled { Some(true) } else { None },
            seconds: if start_at > 0.0 { Some(start_at) } else { None },
            station,
            paused: if paused { Some(true) } else { None },
            ..Self::new(Action::PlaySongs)
        }
    }

    pub fn songs(action: Action, songs: Vec<Song>) -> Self {
        Self {
            action,
            songs: Some(songs),
            ..Self::new(action)
        }
    }

    pub fn at(action: Action, index: usize, to: Option<usize>) -> Self {
        Self {
            action,
            index: Some(index),
            to,
            ..Self::new(action)
        }
    }

    pub fn shuffle(on: bool) -> Self {
        Self {
            action: Action::Shuffle,
            shuffled: Some(on),
            ..Self::new(Action::Shuffle)
        }
    }

    pub fn repeat(mode: RepeatMode) -> Self {
        Self {
            action: Action::Repeat,
            repeat_mode: Some(mode),
            ..Self::new(Action::Repeat)
        }
    }
}

fn default_speed() -> f64 {
    1.0
}

fn default_volume() -> f64 {
    1.0
}

/// What a player screen shows, as of the moment it was read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song: Option<Song>,
    #[serde(default)]
    pub is_playing: bool,
    #[serde(default)]
    pub is_buffering: bool,
    /// Seconds into `song` when this was read.
    #[serde(default)]
    pub elapsed: f64,
    #[serde(default)]
    pub duration: f64,
    #[serde(default = "default_speed")]
    pub speed: f64,
    /// 0...1, the desktop's own volume for the app.
    #[serde(default = "default_volume")]
    pub volume: f64,
    /// Place of `song` in the play order.
    #[serde(default)]
    pub position: usize,
    #[serde(default)]
    pub repeat_mode: RepeatMode,
    #[serde(default)]
    pub can_add_to_up_next: bool,
    /// The car's timing (`RemoteCarProvider`): the song position leaving the speakers at
    /// `atUptime` on the phone's clock, moving at `rate` (0 while paused);
    /// `outputLatency` is the delay already taken off. Set only on the copy sent, never
    /// on the one compared: it changes every instant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_uptime: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_latency: Option<f64>,
}

impl Default for RemoteState {
    fn default() -> Self {
        Self {
            song: None,
            is_playing: false,
            is_buffering: false,
            elapsed: 0.0,
            duration: 0.0,
            speed: 1.0,
            volume: 1.0,
            position: 0,
            repeat_mode: RepeatMode::Off,
            can_add_to_up_next: false,
            media_time: None,
            at_uptime: None,
            rate: None,
            output_latency: None,
        }
    }
}

impl RemoteState {
    /// Where playback has got to, `interval` seconds after this was read.
    pub fn elapsed_after(&self, interval: f64) -> f64 {
        if !self.is_playing || self.is_buffering {
            return self.elapsed;
        }
        let moved = self.elapsed + interval.max(0.0) * self.speed;
        if self.duration > 0.0 {
            moved.min(self.duration)
        } else {
            moved
        }
    }

    /// Whether `self`, read `interval` seconds after `previous`, says anything a
    /// listener of `previous` could not have worked out: any change but the time, or a
    /// time more than `tolerance` seconds from where extrapolating `previous` puts it.
    pub fn differs_from(&self, previous: &RemoteState, interval: f64, tolerance: f64) -> bool {
        let mut timeless = self.clone();
        timeless.elapsed = previous.elapsed;
        if timeless != *previous {
            return true;
        }
        (previous.elapsed_after(interval) - self.elapsed).abs() > tolerance
    }
}

/// A stretch of the play order around the current track, with its songs.
///
/// A window rather than the queue, because the queue can be a smart playlist of the
/// whole library, 28,000 songs that would be megabytes on every change. The window moves
/// in steps, so a long queue is re-sent every fifty tracks rather than every track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteQueue {
    /// Place in the play order of `songs[0]`.
    pub offset: usize,
    /// The whole queue's length.
    pub count: usize,
    pub songs: Vec<Song>,
    pub source: String,
    pub is_shuffled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<Station>,
}

/// The range of the play order a window around `position` covers.
pub fn window_range(around: usize, count: usize) -> std::ops::Range<usize> {
    pub const BEHIND: usize = 25;
    pub const STEP: usize = 50;
    pub const SIZE: usize = 300;
    let start = ((around.saturating_sub(BEHIND)) / STEP * STEP).min(count.saturating_sub(SIZE));
    start..(start + SIZE).min(count)
}

impl RemoteQueue {
    pub fn from_queue(queue: &PlaybackQueue) -> Self {
        let range = window_range(queue.position, queue.order.len());
        Self {
            offset: range.start,
            count: queue.order.len(),
            songs: range
                .filter_map(|order_index| queue.order.get(order_index))
                .filter_map(|track_index| queue.tracks.get(*track_index).cloned())
                .collect(),
            source: queue.source_description.clone(),
            is_shuffled: queue.is_shuffled,
            station: queue.station.clone(),
        }
    }
}

/// The phone's picture of a remote player: the last window and state it sent, the queue
/// the phone's player screens show for it, and where its time has got to since.
///
/// The phone's queue is the window, numbered from zero; `translate` turns a command's
/// places in it back into places in the desktop's play order.
pub struct RemoteMirror {
    window: Option<RemoteQueue>,
    state: RemoteState,
    state_received_at: Date,
    queue: PlaybackQueue,
}

impl Default for RemoteMirror {
    fn default() -> Self {
        Self {
            window: None,
            state: RemoteState::default(),
            state_received_at: Date::distant_past(),
            queue: PlaybackQueue::default(),
        }
    }
}

impl RemoteMirror {
    pub fn window(&self) -> Option<&RemoteQueue> {
        self.window.as_ref()
    }

    pub fn state(&self) -> &RemoteState {
        &self.state
    }

    pub fn queue(&self) -> &PlaybackQueue {
        &self.queue
    }

    pub fn apply_window(&mut self, window: RemoteQueue) {
        let position = Self::local_position(self.state.position, &window);
        self.queue = PlaybackQueue {
            tracks: window.songs.clone(),
            order: (0..window.songs.len()).collect(),
            position,
            repeat_mode: self.state.repeat_mode,
            is_shuffled: window.is_shuffled,
            source_description: window.source.clone(),
            station: window.station.clone(),
            ..PlaybackQueue::default()
        };
        self.window = Some(window);
    }

    pub fn apply_state(&mut self, state: RemoteState, at: Date) {
        let position = state.position;
        let repeat_mode = state.repeat_mode;
        self.state = state;
        self.state_received_at = at;
        // Position and repeat leave the queue's list alone, so the queue view keeps
        // its rows.
        if let Some(window) = &self.window {
            let local = Self::local_position(position, window);
            if self.queue.position != local {
                self.queue.position = local;
            }
        }
        if self.queue.repeat_mode != repeat_mode {
            self.queue.repeat_mode = repeat_mode;
        }
    }

    pub fn elapsed(&self, at: Date) -> f64 {
        self.state.elapsed_after(at.time_interval_since(self.state_received_at))
    }

    /// Shows a command's effect before the desktop confirms it, where waiting would show
    /// the old value for a moment: a seek would snap the slider back, a volume slider
    /// would fight the finger.
    pub fn anticipate(&mut self, command: &RemoteCommand, at: Date) {
        match command.action {
            Action::Seek => {
                if let Some(seconds) = command.seconds {
                    self.state.elapsed = seconds;
                    self.state_received_at = at;
                }
            }
            Action::Volume => {
                if let Some(value) = command.value {
                    self.state.volume = value;
                }
            }
            _ => {}
        }
    }

    /// `command` with its places in the phone's window turned into places in the
    /// desktop's play order.
    pub fn translate(&self, command: RemoteCommand) -> RemoteCommand {
        let offset = self.window.as_ref().map_or(0, |window| window.offset);
        let mut command = command;
        match command.action {
            Action::Jump | Action::Remove | Action::Move => {
                command.index = command.index.map(|index| index + offset);
                command.to = command.to.map(|to| to + offset);
            }
            _ => {}
        }
        command
    }

    fn local_position(position: usize, window: &RemoteQueue) -> usize {
        position
            .saturating_sub(window.offset)
            .min(window.songs.len().saturating_sub(1))
    }
}

/// Server-sent events, as this protocol uses them: one `event:` and one `data:` line
/// each.
pub mod events {
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Event {
        pub name: String,
        pub data: String,
    }

    /// One event, ready to write. `data` must be a single line, which JSON output is
    /// unless asked to pretty-print.
    pub fn frame(name: &str, data: &str) -> String {
        format!("event: {}\ndata: {}\n\n", name, data)
    }

    pub const PING: &str = ": ping\n\n";

    /// Reads a stream a line at a time.
    pub struct Parser {
        name: Option<String>,
    }

    impl Default for Parser {
        fn default() -> Self {
            Self { name: None }
        }
    }

    impl Parser {
        pub fn new() -> Self {
            Self::default()
        }

        /// The event this line completes, if it does. Blank lines, comments and fields
        /// this protocol does not use are skipped.
        pub fn feed(&mut self, line: &str) -> Option<Event> {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if let Some(value) = line.strip_prefix("event:") {
                self.name = Some(value.strip_prefix(' ').unwrap_or(value).to_string());
                return None;
            }
            if let Some(value) = line.strip_prefix("data:") {
                let value = value.strip_prefix(' ').unwrap_or(value);
                let name = self.name.take().unwrap_or_else(|| "message".into());
                return Some(Event {
                    name,
                    data: value.to_string(),
                });
            }
            None
        }
    }
}

/// The shared queue (docs/CONNECT.md, "One session"), as the device playing it tells the
/// home server: the whole queue with where it is, and a version, the newer winning.
/// `listID`, `count` and `source` are repeated at the top for the server, which reads
/// only those.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedSession {
    pub version: Version,
    pub device: String,
    pub device_name: String,
    #[serde(rename = "listID")]
    pub list_id: String,
    pub count: usize,
    pub source: String,
    pub queue: RemoteHandoffQueue,
    pub is_playing: bool,
    pub elapsed: f64,
    /// Into the song at `at` (seconds since 1970).
    pub at: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub counter: i64,
    pub device: String,
}

/// Where a session sent put the song, kept by the device that sent it: a song more than
/// five seconds from where that says it should be by now (a seek, a stall) is news,
/// since the server's copy is where the other devices pick the music up.
pub struct Place {
    pub elapsed: f64,
    pub at: Date,
}

pub const PLACE_SLACK: f64 = 5.0;

impl Place {
    pub fn is_off(&self, elapsed_now: f64, playing: bool, speed: f64, at: Date) -> bool {
        let expected = self.elapsed
            + if playing {
                at.time_interval_since(self.at) * speed
            } else {
                0.0
            };
        (elapsed_now - expected).abs() > PLACE_SLACK
    }
}

/// `GET /v1/media/index`: the songs downloaded on a device, which it serves to the
/// others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteMediaIndex {
    pub ids: Vec<String>,
}

pub mod media {
    /// `bytes=a-b` or `bytes=a-` (or `bytes=-n`, the last n), within a file of `total`
    /// bytes, at most `limit` at a time; nil for no range at all.
    pub fn range(header: Option<&str>, total: usize, limit: usize) -> Option<std::ops::Range<usize>> {
        const DEFAULT_LIMIT: usize = 16 << 20;
        let limit = if limit == 0 { DEFAULT_LIMIT } else { limit };
        let header = header?;
        let spec = header.strip_prefix("bytes=")?;
        let spec = spec.split(',').next().unwrap_or("");
        let mut ends = spec.splitn(2, '-');
        let first = ends.next().unwrap_or("");
        let second = ends.next().unwrap_or("");
        if first.is_empty() {
            if let Ok(tail) = second.parse::<usize>() {
                let start = total.saturating_sub(tail);
                return Some(start..total);
            }
            return None;
        }
        let start: usize = first.parse().ok()?;
        let wanted = second.parse::<usize>().ok().map(|end| end + 1).unwrap_or(total);
        let end = wanted.min(total).min(start + limit);
        Some(start..start.max(end))
    }

    pub fn content_type(suffix: &str) -> &'static str {
        match suffix.to_lowercase().as_str() {
            "flac" => "audio/flac",
            "mp3" => "audio/mpeg",
            "m4a" | "alac" | "aac" => "audio/mp4",
            "ogg" | "oga" => "audio/ogg",
            "opus" => "audio/ogg",
            "wav" => "audio/wav",
            _ => "application/octet-stream",
        }
    }
}

/// `GET /v1/clock`: the phone's monotonic clock, for the car to measure its own against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteClock {
    pub uptime: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::song;

    fn songs(count: usize) -> Vec<Song> {
        (0..count)
            .map(|index| song(&format!("s{}", index), &format!("Track {}", index)))
            .collect()
    }

    fn json(command: &RemoteCommand) -> serde_json::Value {
        serde_json::to_value(command).unwrap()
    }

    // MARK: - Commands

    #[test]
    fn a_command_is_flat_json_with_only_what_it_uses() {
        let object = json(&RemoteCommand::seek(42.0));
        assert_eq!(object.as_object().unwrap().len(), 2);
        assert_eq!(object["action"], "seek");
        assert_eq!(object["seconds"].as_f64(), Some(42.0));
    }

    #[test]
    fn a_typed_command_decodes() {
        let typed = r#"{"action": "move", "index": 3, "to": 7}"#;
        let command: RemoteCommand = serde_json::from_str(typed).unwrap();
        assert_eq!(command, RemoteCommand::at(Action::Move, 3, Some(7)));
    }

    #[test]
    fn playing_songs_carries_the_songs_and_leaves_defaults_out() {
        let command = RemoteCommand::play_songs(songs(3), 1, "Glass Harbor", false, 0.0, None, false);
        let object = json(&command);
        assert!(object.get("shuffled").is_none());
        assert!(object.get("paused").is_none());
        assert!(object.get("seconds").is_none());
        let text = serde_json::to_string(&command).unwrap();
        let decoded: RemoteCommand = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded, command);
        let decoded_songs = decoded.songs.clone().unwrap();
        let ids: Vec<&str> = decoded_songs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["s0", "s1", "s2"]);
    }

    // MARK: - Window

    #[test]
    fn a_short_queue_is_sent_whole() {
        assert_eq!(window_range(0, 12), 0..12);
        assert_eq!(window_range(11, 12), 0..12);
    }

    /// Moved in steps of fifty, so a long queue is re-sent every fifty tracks, and always
    /// with at least `behind` tracks of history and a couple of hundred to come.
    #[test]
    fn a_long_queues_window_moves_in_steps() {
        let count = 28_000;
        assert_eq!(window_range(0, count), 0..300);
        assert_eq!(window_range(74, count), 0..300);
        assert_eq!(window_range(75, count), 50..350);
        assert_eq!(window_range(124, count), 50..350);
        let mut position = 0;
        while position < 5_000 {
            let range = window_range(position, count);
            assert!(range.contains(&position));
            assert!(position.saturating_sub(range.start) >= position.min(25));
            assert!(range.end - position > 200);
            position += 7;
        }
    }

    #[test]
    fn the_end_of_a_long_queue_keeps_a_full_window() {
        assert_eq!(window_range(999, 1_000), 700..1_000);
    }

    #[test]
    fn the_window_is_in_play_order() {
        let mut queue = PlaybackQueue::make(songs(5), 0, false, "Mix", RepeatMode::Off, None, None);
        queue.order = vec![4, 2, 0, 1, 3];
        queue.position = 1;
        let window = RemoteQueue::from_queue(&queue);
        assert_eq!(window.offset, 0);
        assert_eq!(window.count, 5);
        let ids: Vec<&str> = window.songs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["s4", "s2", "s0", "s1", "s3"]);
        assert_eq!(window.source, "Mix");
    }

    // MARK: - Mirror

    fn mirror(count: usize, position: usize) -> RemoteMirror {
        let queue = PlaybackQueue::make(songs(count), position, false, "Library", RepeatMode::Off, None, None);
        let mut mirror = RemoteMirror::default();
        mirror.apply_window(RemoteQueue::from_queue(&queue));
        let mut state = RemoteState::default();
        state.song = queue.current().cloned();
        state.position = position;
        mirror.apply_state(state, Date::now());
        mirror
    }

    #[test]
    fn the_phones_queue_is_the_window_numbered_from_zero() {
        let mirror = mirror(1_000, 130);
        assert_eq!(mirror.window().unwrap().offset, 100);
        assert_eq!(mirror.queue().position, 30);
        assert_eq!(mirror.queue().current().unwrap().id, "s130");
        assert_eq!(mirror.queue().order, (0..300).collect::<Vec<_>>());
    }

    #[test]
    fn places_in_the_window_are_translated_back() {
        let mirror = mirror(1_000, 130);
        assert_eq!(
            mirror.translate(RemoteCommand::at(Action::Jump, 35, None)),
            RemoteCommand::at(Action::Jump, 135, None)
        );
        assert_eq!(
            mirror.translate(RemoteCommand::at(Action::Move, 31, Some(40))),
            RemoteCommand::at(Action::Move, 131, Some(140))
        );
        assert_eq!(mirror.translate(RemoteCommand::seek(10.0)), RemoteCommand::seek(10.0));
    }

    /// The queue view keys its rows by the queue's list; a track change must not rebuild
    /// them.
    #[test]
    fn a_new_position_keeps_the_list() {
        let mut mirror = mirror(20, 3);
        let list = mirror.queue().list_id();
        let mut state = mirror.state().clone();
        state.position = 4;
        state.song = Some(song("s4", "Track 4"));
        mirror.apply_state(state, Date::now());
        assert_eq!(mirror.queue().list_id(), list);
        assert_eq!(mirror.queue().current().unwrap().id, "s4");
    }

    #[test]
    fn a_seek_shows_at_once() {
        let mut mirror = mirror(5, 0);
        let now = Date::now();
        mirror.anticipate(&RemoteCommand::seek(90.0), now);
        assert_eq!(mirror.elapsed(now), 90.0);
    }

    // MARK: - Time

    #[test]
    fn time_moves_only_while_playing() {
        let mut state = RemoteState::default();
        state.elapsed = 10.0;
        state.duration = 100.0;
        assert_eq!(state.elapsed_after(5.0), 10.0);
        state.is_playing = true;
        assert_eq!(state.elapsed_after(5.0), 15.0);
        state.speed = 1.5;
        assert_eq!(state.elapsed_after(4.0), 16.0);
        assert_eq!(state.elapsed_after(500.0), 100.0);
        state.is_buffering = true;
        assert_eq!(state.elapsed_after(5.0), 10.0);
    }

    #[test]
    fn only_what_extrapolation_misses_is_news() {
        let mut previous = RemoteState::default();
        previous.is_playing = true;
        previous.elapsed = 10.0;
        previous.duration = 200.0;

        let mut later = previous.clone();
        later.elapsed = 13.2;
        assert!(!later.differs_from(&previous, 3.0, 1.0));

        let mut seeked = previous.clone();
        seeked.elapsed = 60.0;
        assert!(seeked.differs_from(&previous, 3.0, 1.0));

        let mut paused = later.clone();
        paused.is_playing = false;
        assert!(paused.differs_from(&previous, 3.0, 1.0));

        let mut louder = later.clone();
        louder.volume = 0.5;
        assert!(louder.differs_from(&previous, 3.0, 1.0));
    }

    /// A device following another for its lyrics is told of a smaller slip than a remote.
    #[test]
    fn a_tighter_tolerance_hears_a_smaller_slip() {
        let mut previous = RemoteState::default();
        previous.is_playing = true;
        previous.elapsed = 10.0;
        previous.duration = 200.0;

        let mut slipped = previous.clone();
        slipped.elapsed = 13.5;
        assert!(!slipped.differs_from(&previous, 3.0, 1.0));
        assert!(slipped.differs_from(&previous, 3.0, 0.3));

        let mut on_time = previous.clone();
        on_time.elapsed = 13.1;
        assert!(!on_time.differs_from(&previous, 3.0, 0.3));

        // Its time following yet another device: only what changes here is news.
        let mut paused = previous.clone();
        paused.is_playing = false;
        let mut moved = paused.clone();
        moved.elapsed = 40.0;
        assert!(!moved.differs_from(&paused, 3.0, f64::INFINITY));
        moved.position = 1;
        assert!(moved.differs_from(&paused, 3.0, f64::INFINITY));
    }

    // MARK: - Event stream

    #[test]
    fn events_are_read_at_their_data_line() {
        let mut parser = events::Parser::new();
        let lines = [
            ": ping",
            "event: state",
            r#"data: {"isPlaying":true}"#,
            // URLSession's line reader drops the blank line that ends an event.
            "event: queue\r",
            "data:{}",
            "",
            "data: bare",
        ];
        let collected: Vec<events::Event> = lines.iter().filter_map(|line| parser.feed(line)).collect();
        assert_eq!(
            collected,
            vec![
                events::Event {
                    name: "state".into(),
                    data: r#"{"isPlaying":true}"#.into()
                },
                events::Event {
                    name: "queue".into(),
                    data: "{}".into()
                },
                events::Event {
                    name: "message".into(),
                    data: "bare".into()
                },
            ]
        );
    }

    #[test]
    fn a_frame_parses_back() {
        let data = serde_json::to_string(&RemoteState::default()).unwrap();
        let mut parser = events::Parser::new();
        let collected: Vec<events::Event> = events::frame("state", &data)
            .split('\n')
            .filter_map(|line| parser.feed(line))
            .collect();
        assert_eq!(
            collected,
            vec![events::Event {
                name: "state".into(),
                data
            }]
        );
    }

    // MARK: - Handoff choice

    fn peer(id: &str, playing: bool, saved_at: Option<Date>, count: usize) -> RemoteNow {
        let mut state = RemoteState::default();
        state.is_playing = playing;
        RemoteNow {
            id: id.into(),
            name: id.into(),
            list_id: format!("L-{}", id),
            count,
            state,
            saved_at,
        }
    }

    #[test]
    fn a_device_playing_is_taken_over_whatever_the_times() {
        let t0 = Date::from_unix(1_800_000_000.0);
        let choice = choose(
            &[
                peer("phone", true, Some(t0), 10),
                peer("framework", false, Some(t0.adding(60.0)), 10),
            ],
            Some(t0.adding(120.0)),
            Some(t0.adding(300.0)),
        );
        assert_eq!(choice, HandoffChoice::TakeOver { peer: "phone".into() });
    }

    #[test]
    fn a_paused_device_listened_to_more_recently_is_carried_on_from() {
        let t0 = Date::from_unix(1_800_000_000.0);
        let choice = choose(&[peer("phone", false, Some(t0.adding(30.0)), 10)], None, Some(t0));
        assert_eq!(choice, HandoffChoice::ContinueFrom { peer: "phone".into() });
    }

    #[test]
    fn this_devices_own_newer_queue_stays() {
        let t0 = Date::from_unix(1_800_000_000.0);
        let choice = choose(&[peer("phone", false, Some(t0), 10)], Some(t0), Some(t0.adding(30.0)));
        assert_eq!(choice, HandoffChoice::Here);
    }

    /// Two clocks are never quite the same: half a second newer is not newer.
    #[test]
    fn a_seconds_difference_is_not_newer() {
        let t0 = Date::from_unix(1_800_000_000.0);
        let choice = choose(&[peer("phone", false, Some(t0.adding(0.5)), 10)], None, Some(t0));
        assert_eq!(choice, HandoffChoice::Here);
    }

    /// Nobody answered directly: the server's queue, saved by another device since.
    #[test]
    fn the_server_when_no_device_answers() {
        let t0 = Date::from_unix(1_800_000_000.0);
        assert_eq!(choose(&[], Some(t0.adding(20.0)), Some(t0)), HandoffChoice::Server);
        assert_eq!(choose(&[], Some(t0.adding(20.0)), None), HandoffChoice::Server);
    }

    /// A pause reaches the server a few seconds after it happens, from the same device:
    /// the device itself has the exact place.
    #[test]
    fn the_device_over_its_own_save_on_the_server() {
        let t0 = Date::from_unix(1_800_000_000.0);
        let choice = choose(
            &[peer("phone", false, Some(t0.adding(10.0)), 10)],
            Some(t0.adding(13.0)),
            Some(t0),
        );
        assert_eq!(choice, HandoffChoice::ContinueFrom { peer: "phone".into() });
    }

    #[test]
    fn a_device_with_nothing_queued_is_no_source() {
        let t0 = Date::from_unix(1_800_000_000.0);
        let choice = choose(&[peer("phone", true, Some(t0), 0)], None, None);
        assert_eq!(choice, HandoffChoice::Here);
    }

    // MARK: - The pairing link

    #[test]
    fn now_reads_as_the_swift_apps_write_it() {
        // Swift's `listID`, not `listId`: what every iPhone and Swift desktop sends.
        let text = r#"{"id":"dev-1","name":"Desk","listID":"L-1","count":3,"savedAt":12.5,
            "state":{"isPlaying":true,"isBuffering":false,"elapsed":4.5,"duration":200,"speed":1,"volume":1,
                     "position":1,"repeatMode":"off","canAddToUpNext":true}}"#;
        let now: RemoteNow = serde_json::from_str(text).expect("decodes");
        assert_eq!(now.list_id, "L-1");
        let back = serde_json::to_value(&now).unwrap();
        assert_eq!(back["listID"], "L-1");
        assert!(back.get("listId").is_none());
    }

    #[test]
    fn round_trips() {
        let link = PairingLink {
            id: "A1-B2".into(),
            name: "Studio Laptop & co".into(),
            port: 47823,
            addresses: vec!["192.168.0.20".into(), "100.64.0.7".into()],
            key: "00ff".into(),
        };
        let url = link.url();
        assert!(url.starts_with("music-remote://pair?"));
        let read = PairingLink::parse(&url).expect("parses back");
        assert_eq!(read, link);
        // As `URLComponents` writes it: commas and colons as they are, a space escaped.
        let spaced = PairingLink {
            name: "Desk A&B".into(),
            addresses: vec!["192.0.2.1".into(), "100.64.0.2".into()],
            ..link
        };
        let url = spaced.url();
        assert!(url.contains("&a=192.0.2.1,100.64.0.2&"), "{url}");
        assert!(url.contains("n=Desk%20A%26B"), "{url}");
        assert_eq!(PairingLink::parse(&url).unwrap(), spaced);
    }

    #[test]
    fn refuses_other_links() {
        assert!(PairingLink::parse("https://example.com/pair?id=a&k=b&a=1.2.3.4").is_none());
        assert!(
            PairingLink::parse("music-remote://pair?id=a&a=1.2.3.4").is_none(),
            "no key"
        );
        assert!(
            PairingLink::parse("music-remote://pair?id=a&k=b").is_none(),
            "nowhere to reach it"
        );
    }

    #[test]
    fn port_defaults() {
        let link = PairingLink::parse("music-remote://pair?id=a&k=b&a=10.0.0.2").expect("parses");
        assert_eq!(link.port, DEFAULT_PORT);
        assert_eq!(link.addresses, vec!["10.0.0.2"]);
    }

    // MARK: - Media ranges

    #[test]
    fn byte_ranges_come_back_as_asked() {
        assert_eq!(media::range(Some("bytes=0-99"), 1000, 0), Some(0..100));
        assert_eq!(media::range(Some("bytes=100-"), 1000, 0), Some(100..1000));
        assert_eq!(media::range(Some("bytes=-200"), 1000, 0), Some(800..1000));
        assert_eq!(media::range(Some("bytes=950-"), 1000, 50), Some(950..1000));
        assert_eq!(media::range(Some("bytes=0-"), 1000, 100), Some(0..100));
        assert_eq!(media::range(None, 1000, 0), None);
        assert_eq!(media::range(Some("bytes=abc"), 1000, 0), None);
    }

    #[test]
    fn content_types() {
        assert_eq!(media::content_type("flac"), "audio/flac");
        assert_eq!(media::content_type("M4A"), "audio/mp4");
        assert_eq!(media::content_type("opus"), "audio/ogg");
        assert_eq!(media::content_type("xyz"), "application/octet-stream");
    }
}
