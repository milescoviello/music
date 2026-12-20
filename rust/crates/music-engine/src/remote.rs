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
pub mod heard;
pub mod http;
pub mod players;
pub mod publish;
pub mod server;

mod choice;
mod pairing_link;
pub use choice::{HandoffChoice, choose};
pub use pairing_link::{PAIRING_SCHEME, PairingLink};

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
    /// The signal path of what plays there, for a device controlling it to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal_path: Option<crate::signal_path::SignalPath>,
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
            signal_path: None,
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
    #[derive(Default)]
    pub struct Parser {
        name: Option<String>,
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
mod tests;
