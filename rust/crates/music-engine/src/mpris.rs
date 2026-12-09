//! The desktop's lock screen, Control Centre and media keys: MPRIS over D-Bus.
//! (Swift: `Linux/Sources/MusicLogic/Platform/NowPlayingCenter.swift`.)
//!
//! Plasma's media controls, GNOME's, the keyboard's media keys, `playerctl` and a paired
//! phone's KDE Connect all drive whatever player publishes `org.mpris.MediaPlayer2`, so
//! this one object is every remote control the desktop has. Same surface as the phone's
//! version, so the controller publishes to it unchanged.
//!
//! The phone's rule about elapsed time holds here too: it is published on state
//! transitions only, with the rate, and clients extrapolate. `Position` is computed from
//! those when asked, and `Seeked` is sent when an update lands somewhere extrapolation
//! would not have -- a seek -- which is what MPRIS asks for instead of a timer.
//!
//! The engine's snapshots feed it (one subscription; the runtime dedups unchanged ones)
//! and every method call is a job on the engine thread, so a media key does exactly what
//! the app's own button does -- Sweet Fades, Autoplay and the recently played shelf
//! included.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use music_core::models::Song;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::OwnedVariant;

use crate::context::NowPlaying;
use crate::models::RepeatMode;
use crate::runtime::{EngineHandle, PlaybackSnapshot};

pub const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
/// The bus name, as Swift's `NowPlayingCenter` owns it.
pub const BUS_NAME: &str = "org.mpris.MediaPlayer2.Music";
/// The `.desktop` file's id, published as `DesktopEntry`.
pub const DESKTOP_ENTRY: &str = "com.milescoviello.Music";
pub const IDENTITY: &str = "Music";
/// Swift's `PlaybackController.speedRange`.
pub const SPEED_MIN: f64 = 0.5;
pub const SPEED_MAX: f64 = 2.0;

fn now_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn loop_status(mode: RepeatMode) -> String {
    match mode {
        RepeatMode::Off => "None".into(),
        RepeatMode::All => "Playlist".into(),
        RepeatMode::One => "Track".into(),
    }
}

/// The `a{sv}` the `Metadata` property carries: MPRIS's own keys and the Xesam ones,
/// each a variant. (Swift builds the same dictionary by hand.)
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Metadata(HashMap<String, OwnedVariant>);

impl Metadata {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<HashMap<String, OwnedVariant>> for Metadata {
    fn from(value: HashMap<String, OwnedVariant>) -> Self {
        Self(value)
    }
}

impl std::ops::Deref for Metadata {
    type Target = HashMap<String, OwnedVariant>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl zbus::Type for Metadata {
    const SIGNATURE: &'static zbus::Signature = &zbus::signature!("a{sv}");
}

/// The published state, and the arithmetic over it. (Swift: `NowPlayingCenter.State`.)
pub struct Center {
    song: Option<Song>,
    elapsed: f64,
    stamp: f64,
    duration: f64,
    is_playing: bool,
    speed: f64,
    queue_index: usize,
    queue_count: usize,
    can_go_next: bool,
    art_url: Option<String>,
    art_song_id: Option<String>,
    /// Whether anything was ever published: a clear before the first update says nothing.
    started: bool,
    /// The desktop controls' own three, watched so a change made in the app shows on the
    /// desktop's controls. (Swift: `watchDesktopControls`.)
    volume: f64,
    shuffle: bool,
    loop_mode: String,
    published: Option<(f64, bool, String)>,
}

impl Default for Center {
    fn default() -> Self {
        Self {
            song: None,
            elapsed: 0.0,
            stamp: now_seconds(),
            duration: 0.0,
            is_playing: false,
            speed: 1.0,
            queue_index: 0,
            queue_count: 0,
            can_go_next: false,
            art_url: None,
            art_song_id: None,
            started: false,
            // The app's stream starts at full; the desktop's controls mirror it.
            volume: 1.0,
            shuffle: false,
            loop_mode: "None".into(),
            published: None,
        }
    }
}

/// What one update decided to tell the bus.
#[derive(Debug, PartialEq)]
pub enum Change {
    /// The whole `Metadata` dictionary.
    Metadata,
    /// `PlaybackStatus` (Stopped / Paused / Playing).
    PlaybackStatus,
    /// `Rate`.
    Rate,
    /// `CanGoNext` and, with it, `CanGoPrevious` -- Swift sends both together.
    CanGoNext,
    /// A position no extrapolation would have reached.
    Seeked(f64),
    /// One of the desktop controls' three changed.
    Volume(f64),
    Shuffle(bool),
    Loop(String),
}

impl Center {
    /// Swift's `update`: set the new state, then report exactly what changed.
    pub fn update(&mut self, info: &NowPlaying) -> Vec<Change> {
        let had_song = self.song.is_some();
        let same_song = self.song.as_ref().map(|s| &s.id) == Some(&info.song.id);
        let prev = Prev {
            elapsed: self.elapsed,
            stamp: self.stamp,
            duration: self.duration,
            speed: self.speed,
            is_playing: self.is_playing,
            can_go_next: self.can_go_next,
        };

        self.song = Some(info.song.clone());
        self.elapsed = info.elapsed;
        self.stamp = now_seconds();
        self.duration = info.duration;
        self.is_playing = info.is_playing;
        self.speed = info.speed as f64;
        self.queue_index = info.queue_index;
        self.queue_count = info.queue_count;
        self.can_go_next = info.can_go_next;
        self.started = true;
        // Artwork belongs to the previous track until the new one arrives.
        if self.art_song_id.as_deref() != Some(info.song.id.as_str()) {
            self.art_url = None;
            self.art_song_id = None;
        }

        let mut changes = Vec::new();
        if !same_song || prev.duration != info.duration {
            changes.push(Change::Metadata);
        }
        if prev.is_playing != info.is_playing || !had_song {
            changes.push(Change::PlaybackStatus);
        }
        if prev.speed != self.speed {
            changes.push(Change::Rate);
        }
        if prev.can_go_next != info.can_go_next || !had_song {
            changes.push(Change::CanGoNext);
        }
        // A position no extrapolation would have reached: a seek, or a resume elsewhere.
        if same_song {
            let expected = prev.position_at(self.stamp);
            if (expected - info.elapsed).abs() > 1.0 {
                changes.push(Change::Seeked(info.elapsed));
            }
        }
        changes
    }

    /// Swift's `clear`: nothing published, and both said so -- once something had been.
    pub fn clear(&mut self) -> Vec<Change> {
        let changes = if self.started {
            vec![Change::Metadata, Change::PlaybackStatus]
        } else {
            Vec::new()
        };
        *self = Center::default();
        changes
    }

    /// Swift's `position(_:at:)`: where the track is now, extrapolated from the last
    /// transition.
    pub fn position(&self, at: f64) -> f64 {
        if !self.is_playing {
            return self.elapsed;
        }
        let moved = self.elapsed + (at - self.stamp) * self.speed;
        if self.duration > 0.0 {
            moved.min(self.duration)
        } else {
            moved
        }
    }

    pub fn playback_status(&self) -> String {
        if self.song.is_none() {
            "Stopped".into()
        } else if self.is_playing {
            "Playing".into()
        } else {
            "Paused".into()
        }
    }

    /// The track's object path: the id's characters that are not ASCII alphanumerics
    /// become `_` (Swift: `trackPath`).
    pub fn track_path(song_id: Option<&str>) -> String {
        match song_id {
            None => "/org/mpris/MediaPlayer2/TrackList/NoTrack".into(),
            Some(id) => {
                let safe: String = id
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect();
                format!("/com/milescoviello/Music/track/t{safe}")
            }
        }
    }

    /// The metadata dictionary MPRIS clients read. (Swift: `metadata()`.)
    pub fn metadata(&self) -> Metadata {
        let mut entries: HashMap<String, OwnedVariant> = HashMap::new();
        let path = Center::track_path(self.song.as_ref().map(|s| s.id.as_str()));
        if let Ok(path) = zbus::OwnedObjectPath::try_from(path.as_str())
            && let Ok(value) = zbus::as_variant::to_owned_variant(&path)
        {
            entries.insert("mpris:trackid".into(), value);
        }
        if let Some(song) = &self.song {
            entries.insert(
                "xesam:title".into(),
                zbus::as_variant::to_owned_variant(&song.title).expect("a string"),
            );
            if let Some(artist) = &song.artist {
                let artists = vec![artist.clone()];
                entries.insert(
                    "xesam:artist".into(),
                    zbus::as_variant::to_owned_variant(&artists).expect("strings"),
                );
            }
            if let Some(album) = &song.album {
                entries.insert(
                    "xesam:album".into(),
                    zbus::as_variant::to_owned_variant(album).expect("a string"),
                );
            }
            if let Some(track) = song.track {
                entries.insert(
                    "xesam:trackNumber".into(),
                    zbus::as_variant::to_owned_variant(&(track as i32)).expect("a number"),
                );
            }
            let length = if self.duration > 0.0 {
                self.duration
            } else {
                song.duration.unwrap_or(0) as f64
            };
            entries.insert(
                "mpris:length".into(),
                zbus::as_variant::to_owned_variant(&((length * 1_000_000.0) as i64)).expect("a number"),
            );
            if let Some(art) = &self.art_url {
                entries.insert(
                    "mpris:artUrl".into(),
                    zbus::as_variant::to_owned_variant(art).expect("a string"),
                );
            }
        }
        Metadata::from(entries)
    }

    /// Swift's `setArtwork`: the cover goes to a file (an MPRIS client is handed a URL
    /// rather than pixels, and the server's URL would hand every client on the desktop
    /// the account's token), and the metadata says so -- but only while that song is the
    /// one playing, so a late fetch cannot land on the next track.
    pub fn set_artwork(&mut self, song_id: Option<&str>, url: String) -> bool {
        let fits = match song_id {
            None => true,
            Some(id) => self.song.as_ref().map(|s| s.id.as_str()) == Some(id),
        };
        if fits {
            self.art_url = Some(url);
            self.art_song_id = song_id.map(|s| s.to_string());
            true
        } else {
            false
        }
    }

    /// The desktop controls' watch: compare now with what was last published, and report
    /// the differences. The first observation only records. (Swift: the `Observer`.)
    pub fn watch(&mut self) -> Vec<Change> {
        let now = (self.volume, self.shuffle, self.loop_mode.clone());
        let mut changes = Vec::new();
        if let Some(before) = &self.published {
            if (before.0 - now.0).abs() > 0.001 {
                changes.push(Change::Volume(now.0));
            }
            if before.1 != now.1 {
                changes.push(Change::Shuffle(now.1));
            }
            if before.2 != now.2 {
                changes.push(Change::Loop(now.2.clone()));
            }
        }
        self.published = Some(now);
        changes
    }

    pub fn set_volume(&mut self, level: f64) {
        self.volume = level.clamp(0.0, 1.0);
    }

    pub fn set_queue_state(&mut self, shuffle: bool, repeat: RepeatMode) {
        self.shuffle = shuffle;
        self.loop_mode = loop_status(repeat);
    }

    pub fn has_song(&self) -> bool {
        self.song.is_some()
    }
    pub fn can_go_next(&self) -> bool {
        self.can_go_next
    }
    pub fn speed(&self) -> f64 {
        self.speed
    }
    pub fn volume(&self) -> f64 {
        self.volume
    }
    pub fn shuffle(&self) -> bool {
        self.shuffle
    }
    pub fn loop_status(&self) -> String {
        self.loop_mode.clone()
    }
    pub fn song_id(&self) -> Option<&str> {
        self.song.as_ref().map(|s| s.id.as_str())
    }
}

/// The state an update reads its differences from, taken before the new one lands.
struct Prev {
    elapsed: f64,
    stamp: f64,
    duration: f64,
    speed: f64,
    is_playing: bool,
    can_go_next: bool,
}

impl Prev {
    fn position_at(&self, at: f64) -> f64 {
        if !self.is_playing {
            return self.elapsed;
        }
        let moved = self.elapsed + (at - self.stamp) * self.speed;
        if self.duration > 0.0 {
            moved.min(self.duration)
        } else {
            moved
        }
    }
}

/// What the app and the engine tell the publisher. A few a second: boxing the snapshot buys nothing.
#[allow(clippy::large_enum_variant)]
enum Update {
    /// A playback snapshot changed (the runtime dedups unchanged ones).
    Snapshot(PlaybackSnapshot),
    /// The stream's volume changed in the app (Swift: `OutputVolume.shared.level`).
    Volume(f64),
    /// A cover's bytes for `mpris:artUrl` (`None` for the "current" file).
    Artwork { song_id: Option<String>, bytes: Vec<u8> },
}

/// The publisher the app holds: feeds and the two things only the app can say.
#[derive(Clone)]
pub struct Mpris {
    tx: UnboundedSender<Update>,
}

impl Mpris {
    /// Subscribes to the engine and puts the object on the session bus.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        engine: EngineHandle,
        paths: &music_core::paths::Paths,
        set_volume: Arc<dyn Fn(f64) + Send + Sync>,
        raise: Arc<dyn Fn() + Send + Sync>,
        quit: Arc<dyn Fn() + Send + Sync>,
    ) -> Mpris {
        Self::start_on(runtime, engine, paths, set_volume, raise, quit, None)
    }

    /// The same, on a bus of its own (the tests' private one).
    pub fn start_on(
        runtime: &tokio::runtime::Handle,
        engine: EngineHandle,
        paths: &music_core::paths::Paths,
        set_volume: Arc<dyn Fn(f64) + Send + Sync>,
        raise: Arc<dyn Fn() + Send + Sync>,
        quit: Arc<dyn Fn() + Send + Sync>,
        bus: Option<String>,
    ) -> Mpris {
        let (tx, rx) = unbounded_channel();
        let feed = tx.clone();
        engine.subscribe(move |snapshot: &PlaybackSnapshot| {
            let _ = feed.send(Update::Snapshot(snapshot.clone()));
        });
        let center = Arc::new(Mutex::new(Center::default()));
        let root = Root { raise, quit };
        let player = Player {
            center: center.clone(),
            engine,
            set_volume,
            feed: tx.clone(),
        };
        let artwork_dir = paths.caches.join("NowPlaying");
        let mut publisher = Publisher {
            center: center.clone(),
            rx,
            artwork_dir,
        };
        runtime.spawn(async move {
            let builder = match &bus {
                Some(address) => zbus::connection::Builder::address(address.as_str()),
                None => zbus::connection::Builder::session(),
            };
            let built = builder
                .name(BUS_NAME)
                .serve_at(OBJECT_PATH, root)
                .serve_at(OBJECT_PATH, player)
                .build()
                .await;
            match built {
                Ok(connection) => publisher.run(&connection).await,
                Err(error) => {
                    // Another copy owns the name (a second test instance, most likely):
                    // the app plays on, the bus simply has no Music player until it does.
                    music_player::log::record("controls", &format!("MPRIS did not take {BUS_NAME}: {error}"));
                }
            }
        });
        Mpris { tx }
    }

    /// The stream's volume changed in the app: the desktop's slider follows.
    pub fn note_volume(&self, level: f64) {
        let _ = self.tx.send(Update::Volume(level));
    }

    /// A cover's bytes for `mpris:artUrl`.
    pub fn set_artwork(&self, song_id: Option<String>, bytes: Vec<u8>) {
        let _ = self.tx.send(Update::Artwork { song_id, bytes });
    }
}

/// One end of the feed: the snapshots and the app's own notes in, D-Bus out.
struct Publisher {
    center: Arc<Mutex<Center>>,
    rx: UnboundedReceiver<Update>,
    /// Where covers are written, so a client gets a file URL and not the server's.
    artwork_dir: std::path::PathBuf,
}

impl Publisher {
    async fn run(&mut self, connection: &zbus::Connection) {
        while let Some(update) = self.rx.recv().await {
            match update {
                Update::Snapshot(snapshot) => {
                    let changes = {
                        let mut center = self.center.lock().unwrap();
                        let mut changes = match snapshot.current.clone() {
                            Some(song) => {
                                let info = NowPlaying {
                                    song,
                                    elapsed: snapshot.elapsed,
                                    duration: snapshot.duration,
                                    is_playing: snapshot.is_playing,
                                    speed: snapshot.speed,
                                    queue_index: snapshot.position,
                                    queue_count: snapshot.count,
                                    can_go_next: snapshot.can_go_next,
                                };
                                center.update(&info)
                            }
                            None => center.clear(),
                        };
                        center.set_queue_state(snapshot.is_shuffled, snapshot.repeat);
                        changes.extend(center.watch());
                        changes
                    };
                    emit(connection, &self.center, &changes).await;
                }
                Update::Volume(level) => {
                    let changes = {
                        let mut center = self.center.lock().unwrap();
                        center.set_volume(level);
                        center.watch()
                    };
                    emit(connection, &self.center, &changes).await;
                }
                Update::Artwork { song_id, bytes } => {
                    if self.write_artwork(song_id, &bytes) {
                        let metadata = self.center.lock().unwrap().metadata();
                        emit_one(connection, "Metadata", &metadata).await;
                    }
                }
            }
        }
    }

    /// Writes the cover as Swift writes it: the directory is cleared first, so exactly
    /// one file exists, named after the song. Returns whether the metadata must change.
    fn write_artwork(&mut self, song_id: Option<String>, bytes: &[u8]) -> bool {
        let name = song_id.as_deref().unwrap_or("current").replace('/', "_");
        let ext = if bytes.starts_with(b"\x89PNG") {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            "jpg"
        } else {
            "img"
        };
        let directory = &self.artwork_dir;
        let _ = std::fs::remove_dir_all(directory);
        if std::fs::create_dir_all(directory).is_err() {
            return false;
        }
        let file = directory.join(format!("{name}.{ext}"));
        if std::fs::write(&file, bytes).is_err() {
            return false;
        }
        let Ok(url) = url::Url::from_file_path(&file) else {
            return false;
        };
        let mut center = self.center.lock().unwrap();
        center.set_artwork(song_id.as_deref(), url.to_string())
    }
}

/// Every change on its own `PropertiesChanged`, each reading the state as it is now.
async fn emit(connection: &zbus::Connection, center: &Mutex<Center>, changes: &[Change]) {
    for change in changes {
        match change {
            Change::Metadata => {
                let metadata = center.lock().unwrap().metadata();
                emit_one(connection, "Metadata", &metadata).await;
            }
            Change::PlaybackStatus => {
                let status = center.lock().unwrap().playback_status();
                emit_one(connection, "PlaybackStatus", &status).await;
            }
            Change::Rate => {
                let rate = center.lock().unwrap().speed();
                emit_one(connection, "Rate", &rate).await;
            }
            Change::CanGoNext => {
                let (next, previous) = {
                    let center = center.lock().unwrap();
                    (center.can_go_next(), center.has_song())
                };
                emit_one(connection, "CanGoNext", &next).await;
                emit_one(connection, "CanGoPrevious", &previous).await;
            }
            Change::Seeked(seconds) => {
                let Ok(emitter) = zbus::object_server::SignalEmitter::new(connection, OBJECT_PATH) else {
                    continue;
                };
                let microseconds = (*seconds * 1_000_000.0) as i64;
                let _ = emitter
                    .emit("org.mpris.MediaPlayer2.Player", "Seeked", &microseconds)
                    .await;
            }
            Change::Volume(level) => emit_one(connection, "Volume", level).await,
            Change::Shuffle(value) => emit_one(connection, "Shuffle", value).await,
            Change::Loop(value) => emit_one(connection, "LoopStatus", value).await,
        }
    }
}

/// One property, as one `PropertiesChanged` carrying its new value.
async fn emit_one<T: zbus::Type + serde::Serialize>(connection: &zbus::Connection, name: &'static str, value: &T) {
    let Ok(emitter) = zbus::object_server::SignalEmitter::new(connection, OBJECT_PATH) else {
        return;
    };
    let mut changed = HashMap::new();
    changed.insert(name, zbus::as_variant::Serialize(value));
    let _ = emitter
        .emit(
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                zbus::names::InterfaceName::from_static_str_unchecked("org.mpris.MediaPlayer2.Player"),
                changed,
                std::borrow::Cow::<[&str]>::Borrowed(&[]),
            ),
        )
        .await;
}

/// The `org.mpris.MediaPlayer2` half: what the desktop itself may do with the player.
pub struct Root {
    raise: Arc<dyn Fn() + Send + Sync>,
    quit: Arc<dyn Fn() + Send + Sync>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property(emits_changed_signal = "const"))]
    async fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn identity(&self) -> &'static str {
        IDENTITY
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn desktop_entry(&self) -> &'static str {
        DESKTOP_ENTRY
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }

    async fn raise(&self) {
        // Swift leaves Raise out of the log: it is the window coming forward, not a
        // control that could do nothing unnoticed.
        (self.raise)();
    }
    async fn quit(&self) {
        music_player::log::record("controls", "Quit from the desktop's media controls");
        (self.quit)();
    }
}

/// The `org.mpris.MediaPlayer2.Player` half: every remote control the desktop has.
pub struct Player {
    center: Arc<Mutex<Center>>,
    engine: EngineHandle,
    set_volume: Arc<dyn Fn(f64) + Send + Sync>,
    /// The publisher's feed: a volume the desktop sets is published like any other.
    feed: UnboundedSender<Update>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    #[zbus(property(emits_changed_signal = "false"))]
    async fn playback_status(&self) -> String {
        self.center.lock().unwrap().playback_status()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn rate(&self) -> f64 {
        self.center.lock().unwrap().speed()
    }
    /// Rate stays the player's menu's: a client that writes one must not get an error,
    /// and must not change it either. (Swift: `set`'s default case.)
    #[zbus(property)]
    async fn set_rate(&mut self, value: f64) {
        music_player::log::record(
            "controls",
            &format!("Rate set from the desktop's media controls: {value}"),
        );
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn metadata(&self) -> Metadata {
        self.center.lock().unwrap().metadata()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn volume(&self) -> f64 {
        self.center.lock().unwrap().volume()
    }
    #[zbus(property)]
    async fn set_volume(&mut self, value: f64) {
        music_player::log::record("controls", "Volume set from the desktop's media controls");
        let level = value.clamp(0.0, 1.0);
        (self.set_volume)(level);
        let _ = self.feed.send(Update::Volume(level));
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn shuffle(&self) -> bool {
        self.center.lock().unwrap().shuffle()
    }
    #[zbus(property)]
    async fn set_shuffle(&mut self, value: bool) {
        music_player::log::record("controls", "Shuffle set from the desktop's media controls");
        let engine = self.engine.clone();
        engine.send(move |e| {
            let playback = &mut e.playback;
            if playback.queue().is_shuffled != value {
                playback.toggle_shuffle();
            }
        });
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn loop_status(&self) -> String {
        self.center.lock().unwrap().loop_status()
    }
    #[zbus(property)]
    async fn set_loop_status(&mut self, value: String) {
        music_player::log::record("controls", "LoopStatus set from the desktop's media controls");
        let engine = self.engine.clone();
        engine.send(move |e| {
            let playback = &mut e.playback;
            // Cycle until it matches, as Swift does -- and stop, whatever it takes.
            for _ in 0..3 {
                if loop_status(playback.queue().repeat_mode) == value {
                    break;
                }
                playback.cycle_repeat();
            }
        });
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn position(&self) -> i64 {
        (self.center.lock().unwrap().position(now_seconds()) * 1_000_000.0) as i64
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn minimum_rate(&self) -> f64 {
        SPEED_MIN
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn maximum_rate(&self) -> f64 {
        SPEED_MAX
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn can_go_next(&self) -> bool {
        self.center.lock().unwrap().can_go_next()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn can_go_previous(&self) -> bool {
        self.center.lock().unwrap().has_song()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn can_play(&self) -> bool {
        self.center.lock().unwrap().has_song()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn can_pause(&self) -> bool {
        self.center.lock().unwrap().has_song()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    async fn can_seek(&self) -> bool {
        self.center.lock().unwrap().has_song()
    }
    #[zbus(property(emits_changed_signal = "const"))]
    async fn can_control(&self) -> bool {
        true
    }

    /// A signal MPRIS clients watch instead of polling `Position`.
    #[zbus(signal)]
    async fn seeked(emitter: &zbus::object_server::SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    async fn play(&self) {
        log_method("Play");
        self.engine.send(|e| e.playback.play(false));
    }
    async fn pause(&self) {
        log_method("Pause");
        self.engine.send(|e| e.playback.pause());
    }
    /// Swift maps Stop to pause, as the phone's does.
    async fn stop(&self) {
        log_method("Stop");
        self.engine.send(|e| e.playback.pause());
    }
    async fn play_pause(&self) {
        log_method("PlayPause");
        self.engine.send(|e| e.playback.toggle_play_pause());
    }
    async fn next(&self) {
        log_method("Next");
        self.engine.send(|e| e.playback.next());
    }
    async fn previous(&self) {
        log_method("Previous");
        self.engine.send(|e| e.playback.previous());
    }
    /// An offset from where extrapolation says the track is.
    async fn seek(&self, offset: i64) {
        log_method("Seek");
        let at = self.center.lock().unwrap().position(now_seconds());
        let target = (at + offset as f64 / 1_000_000.0).max(0.0);
        self.engine.send(move |e| e.playback.seek(target));
    }
    /// Straight to a place, for the track the client is holding.
    async fn set_position(&self, track_id: zbus::ObjectPath<'_>, position: i64) {
        log_method("SetPosition");
        let current = Center::track_path(self.center.lock().unwrap().song_id());
        if track_id.as_str() != current || position < 0 {
            return;
        }
        let seconds = position as f64 / 1_000_000.0;
        self.engine.send(move |e| e.playback.seek(seconds));
    }
    /// Accepted and ignored, as Swift's: nothing here opens a URI.
    async fn open_uri(&self, _uri: String) {}
}

fn log_method(method: &str) {
    // Media keys, the desktop's player widget, KDE Connect: each in the log, so a control
    // that does nothing can be told from one that never arrived.
    music_player::log::record("controls", &format!("{method} from the desktop's media controls"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Song {
        serde_json::from_value(serde_json::json!({ "id": id, "title": format!("Track {id}") })).unwrap()
    }

    fn now_playing(id: &str, elapsed: f64, is_playing: bool) -> NowPlaying {
        NowPlaying {
            song: song(id),
            elapsed,
            duration: 200.0,
            is_playing,
            speed: 1.0,
            queue_index: 0,
            queue_count: 3,
            can_go_next: true,
        }
    }

    #[test]
    fn the_first_update_says_everything() {
        let mut center = Center::default();
        let changes = center.update(&now_playing("s1", 0.0, true));
        assert!(changes.contains(&Change::Metadata));
        assert!(changes.contains(&Change::PlaybackStatus));
        assert!(changes.contains(&Change::CanGoNext));
        assert!(!changes.contains(&Change::Rate));
        assert!(!changes.iter().any(|c| matches!(c, Change::Seeked(_))));
    }

    #[test]
    fn a_pause_only_says_the_status() {
        let mut center = Center::default();
        center.update(&now_playing("s1", 10.0, true));
        let changes = center.update(&now_playing("s1", 10.0, false));
        assert_eq!(changes, vec![Change::PlaybackStatus]);
    }

    #[test]
    fn a_new_song_says_its_metadata() {
        let mut center = Center::default();
        center.update(&now_playing("s1", 0.0, true));
        let changes = center.update(&now_playing("s2", 0.0, true));
        assert!(changes.contains(&Change::Metadata));
        // The id changed but the status and the capabilities did not: Swift says only
        // the metadata -- a client that just heard the change re-reads it.
        assert!(!changes.contains(&Change::PlaybackStatus));
        assert!(!changes.contains(&Change::CanGoNext));
    }

    #[test]
    fn a_speed_change_says_only_the_rate() {
        let mut center = Center::default();
        center.update(&now_playing("s1", 0.0, true));
        let mut faster = now_playing("s1", 0.0, true);
        faster.speed = 1.5;
        let changes = center.update(&faster);
        assert_eq!(changes, vec![Change::Rate]);
        assert_eq!(center.speed(), 1.5);
    }

    #[test]
    fn a_jump_is_a_seek_and_a_smaller_one_is_not() {
        let mut center = Center::default();
        center.update(&now_playing("s1", 10.0, true));
        // Extrapolation would have it near 10; 30 is a seek.
        let changes = center.update(&now_playing("s1", 30.0, true));
        assert!(changes.contains(&Change::Seeked(30.0)));
        // Half a second further along the same path: no signal.
        let changes = center.update(&now_playing("s1", 30.5, true));
        assert!(!changes.iter().any(|c| matches!(c, Change::Seeked(_))));
    }

    #[test]
    fn position_extrapolates_and_clamps() {
        let mut center = Center::default();
        center.update(&now_playing("s1", 10.0, true));
        let at = now_seconds();
        assert!((center.position(at) - 10.0).abs() < 0.5);
        // Paused: where it was.
        let mut paused = now_playing("s1", 42.0, false);
        paused.duration = 200.0;
        center.update(&paused);
        assert_eq!(center.position(now_seconds() + 100.0), 42.0);
        // Playing past the end: clamped to the duration.
        let mut long = now_playing("s1", 199.0, true);
        long.duration = 200.0;
        center.update(&long);
        assert!(center.position(now_seconds() + 1000.0) <= 200.0);
    }

    #[test]
    fn the_track_path_is_the_id_with_the_strangers_replaced() {
        assert_eq!(
            Center::track_path(Some("abc-123_XY")),
            "/com/milescoviello/Music/track/tabc_123_XY"
        );
        assert_eq!(
            Center::track_path(Some("a/b c")),
            "/com/milescoviello/Music/track/ta_b_c"
        );
        assert_eq!(Center::track_path(None), "/org/mpris/MediaPlayer2/TrackList/NoTrack");
    }

    #[test]
    fn the_metadata_carries_what_mpris_asks_for() {
        let mut center = Center::default();
        let mut info = now_playing("s1", 0.0, true);
        info.song.artist = Some("Test Artist".into());
        info.song.album = Some("Test Album".into());
        info.song.track = Some(7);
        info.song.duration = Some(180);
        info.duration = 0.0;
        center.update(&info);
        let metadata = center.metadata();
        let entries: &HashMap<String, OwnedVariant> = &metadata;
        assert!(entries.contains_key("mpris:trackid"));
        assert!(!entries.contains_key("mpris:artUrl"));
        let title: String = entries["xesam:title"].clone().try_into().unwrap();
        assert_eq!(title, "Track s1");
        let artists: Vec<String> = entries["xesam:artist"].clone().try_into().unwrap();
        assert_eq!(artists, vec!["Test Artist".to_string()]);
        let track: i32 = entries["xesam:trackNumber"].clone().try_into().unwrap();
        assert_eq!(track, 7);
        // The song's own duration, in microseconds, when the player has none.
        let length: i64 = entries["mpris:length"].clone().try_into().unwrap();
        assert_eq!(length, 180_000_000);
    }

    #[test]
    fn artwork_lands_on_the_playing_track_only() {
        let mut center = Center::default();
        center.update(&now_playing("s1", 0.0, true));
        assert!(center.set_artwork(Some("s1"), "file:///x/s1.png".into()));
        let entries: &HashMap<String, OwnedVariant> = &center.metadata();
        assert!(entries.contains_key("mpris:artUrl"));
        // A late fetch for the previous track is refused.
        assert!(!center.set_artwork(Some("s0"), "file:///x/s0.png".into()));
        center.update(&now_playing("s2", 0.0, true));
        let entries: &HashMap<String, OwnedVariant> = &center.metadata();
        assert!(!entries.contains_key("mpris:artUrl"));
    }

    #[test]
    fn the_desktop_controls_watch_reports_each_difference() {
        let mut center = Center::default();
        assert!(center.watch().is_empty()); // the first look only records
        center.set_volume(0.5);
        center.set_queue_state(true, RepeatMode::All);
        let changes = center.watch();
        assert!(changes.contains(&Change::Volume(0.5)));
        assert!(changes.contains(&Change::Shuffle(true)));
        assert!(changes.contains(&Change::Loop("Playlist".into())));
        // Nothing changed: nothing said.
        assert!(center.watch().is_empty());
    }

    #[test]
    fn loop_status_is_the_mpris_word() {
        assert_eq!(loop_status(RepeatMode::Off), "None");
        assert_eq!(loop_status(RepeatMode::All), "Playlist");
        assert_eq!(loop_status(RepeatMode::One), "Track");
    }
}
