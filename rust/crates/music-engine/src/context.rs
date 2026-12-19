//! What the playback controller asks of the rest of the app. (Swift: the controller's weak
//! `appState`, through which it reached the downloads, the stream cache, the network, the
//! mixes, Autoplay, the history, the sleep timer, the queue sync, the lock screen...)
//!
//! A trait, so the controller is the same code in both apps and in the tests; every method
//! has the answer the controller would get from an app with nothing set up, so a test fakes
//! only what it is about.

use std::sync::Arc;

use music_core::models::Song;
use music_player::beatmatch::Plan as BeatPlan;
use music_player::dsp::DspChain;

use crate::dates::Date;
use crate::queue::PlaybackQueue;
use crate::remote::RemoteCommand;
use crate::resume::BookmarkWrite;
use crate::stations::Station;

/// The network, as the streaming settings see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Network {
    #[default]
    Wifi,
    Cellular,
    Wired,
    Offline,
}

impl std::fmt::Display for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Network::Wifi => "wifi",
            Network::Cellular => "cellular",
            Network::Wired => "wired",
            Network::Offline => "offline",
        })
    }
}

/// Where a song's bytes were found when the player asked: its download, the stream cache, a
/// download on another device, a copy kept for offline, or a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Download,
    Cache,
    Peer,
    Offline,
    Stream(Variant, Network),
}

impl std::fmt::Display for Delivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Delivery::Download => f.write_str("the download"),
            Delivery::Cache => f.write_str("the cache"),
            Delivery::Peer => f.write_str("a download on another device"),
            Delivery::Offline => f.write_str("a copy kept for offline"),
            Delivery::Stream(variant, network) => write!(f, "a stream, {}, on {network}", variant.label()),
        }
    }
}

/// A copy of a song the stream cache keeps, or the stream asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    /// The stored file, as it is.
    #[default]
    Original,
    /// The server's MP3 conversion (cellular, or a format the phone cannot decode).
    Mp3,
}

impl Variant {
    pub fn label(self) -> &'static str {
        match self {
            Variant::Original => "original",
            Variant::Mp3 => "converted to MP3",
        }
    }
}

/// What the lock screen, Control Center and MPRIS show.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub song: Song,
    pub elapsed: f64,
    pub duration: f64,
    pub is_playing: bool,
    pub speed: f32,
    pub queue_index: usize,
    pub queue_count: usize,
    pub can_go_next: bool,
}

/// How a shuffle orders the indices it is given (Smart Shuffle), made fresh for each shuffle.
pub type ShuffleOrdering = Box<dyn Fn(&[usize], &[Song]) -> Vec<usize> + Send>;

pub trait AppContext: Send + Sync {
    // MARK: Where a song's bytes are

    fn network(&self) -> Network {
        Network::Wifi
    }
    /// A download of this song on this device.
    fn download_path(&self, _song: &Song) -> Option<String> {
        None
    }
    /// Whether a download is the original file (not a smaller copy).
    fn download_is_original(&self, _song_id: &str) -> bool {
        true
    }
    /// Whether the streaming settings play downloads on this network.
    fn uses_download(&self, _network: Network) -> bool {
        true
    }
    fn variant(&self, _song: &Song, _network: Network) -> Variant {
        Variant::Original
    }
    /// A cached copy at least as good as `variant`.
    fn cached_file(&self, _song_id: &str, _variant: Variant) -> Option<String> {
        None
    }
    /// Any cached copy, whatever its quality.
    fn any_cached_file(&self, _song_id: &str) -> Option<String> {
        None
    }
    /// The signed `stream.view` address for a variant.
    fn stream_url(&self, _song: &Song, _variant: Variant) -> Option<String> {
        None
    }
    /// The signed `stream.view` address of the server's MP3 conversion, at this network's
    /// ceiling: what plays when the song's own bytes will not decode.
    fn converted_url(&self, _song: &Song) -> Option<String> {
        None
    }
    /// A download of it on another of the account's devices (`PeerMedia`).
    fn peer_url(&self, _song: &Song) -> Option<String> {
        None
    }
    /// The server has stopped answering (known, not guessed).
    fn is_server_silent(&self) -> bool {
        false
    }
    fn is_server_unreachable(&self) -> bool {
        false
    }
    // MARK: A song's video in its track's place (the Song | Video switch)

    /// Video chosen on the switch, and the video service answering: a new song waits
    /// silent for its video, which the service shows or hands back to the track.
    fn video_mode(&self) -> bool {
        false
    }
    /// Whether play pressed with nothing standing in plays `song`'s video instead: video
    /// mode, and the song not known to have none.
    fn video_takes_over(&self, _song: &Song) -> bool {
        self.video_mode()
    }
    /// The song playing changed (`changed`, from 0), or play was pressed with Video chosen
    /// (from `at`): the video service follows. Called on the engine's thread; what it does
    /// to the player comes back as engine jobs. (Swift: `VideoService.trackChanged` and
    /// `takesOverPlay`.)
    fn video_follow(&self, _song: Option<Song>, _at: f64, _playing: bool, _changed: bool) {}
    /// Another device is being played to: the video stops.
    fn video_went_remote(&self) {}

    /// On this device whatever the server does: downloaded or cached.
    fn is_playable_here(&self, _song: &Song) -> bool {
        true
    }
    /// A quick question to the server. Blocking; asked from a worker thread.
    fn server_answers_quickly(&self) -> bool {
        true
    }

    // MARK: How it sounds

    /// Sweet Fades' overlap for one transition, or `None` for gapless.
    fn transition_overlap(&self, _from: &Song, _to: &Song) -> Option<f64> {
        None
    }
    fn beat_matched_fades(&self) -> bool {
        false
    }
    fn beat_match(&self, _from: &Song, _to: &Song, _overlap: f64) -> Result<BeatPlan, String> {
        Err("no beats from sonic for one of them yet".into())
    }
    /// A chain per track: its own ReplayGain, the shared EQ and limiter.
    fn make_chain(&self, _song: &Song) -> Option<DspChain> {
        None
    }

    // MARK: What the controller tells the rest of the app

    /// The cache's plan: what plays now and next, the queue's upcoming songs, and whether
    /// the song just put on still has the connection to itself.
    fn plan_cache(&self, _window: &[Song], _upcoming: &[Song], _hold: bool) {}
    fn source_changed_listener(&self) {}
    fn record_skip(&self, _song: &Song, _at: f64) {}
    /// A play counted: the local history and the server's count, from the same decision.
    fn record_play(&self, _song: &Song, _at: Date) {}
    /// "Now playing" (not a submission) or a counted play, to the server or the outbox.
    fn scrobble(&self, _song_id: &str, _submission: bool, _at: Date) {}
    fn bookmark(&self, _write: BookmarkWrite) {}
    /// Whether Autoplay is switched on; the controller adds its own rules (repeat off, a
    /// short queue, nothing that extends itself, no other device).
    fn autoplay_enabled(&self) -> bool {
        false
    }
    /// Asks Autoplay for more songs for the queue of `generation`. Blocking; asked from a
    /// worker thread. The controller appends what comes back.
    fn autoplay_extend(&self, _generation: u64) -> Vec<Song> {
        Vec::new()
    }
    /// The sleep timer hears a track end; true when it stops here.
    fn track_did_finish(&self, _next: Option<&Song>) -> bool {
        false
    }
    /// The queue changed: a station tops itself up from here.
    fn queue_changed(&self, _queue: &crate::queue::PlaybackQueue, _about: crate::autoplay::QueueAbout) {}
    fn queue_replaced(&self) {}
    fn record_start(&self, _songs: &[Song], _source: &str, _station: Option<&Station>) {}
    fn push_queue(&self, _queue: &PlaybackQueue, _elapsed: f64) {}
    fn push_queue_now(&self, _queue: &PlaybackQueue, _elapsed: f64) {}
    fn push_place(&self, _queue: &PlaybackQueue, _elapsed: f64) {}
    fn hold_uploads(&self, _seconds: f64) {}
    fn now_playing(&self, _info: Option<NowPlaying>) {}
    /// A command made here, forwarded to the device that follows this one (`Handoff`).
    fn handoff_forward(&self, _command: &RemoteCommand) {}
    /// A press of play: asks the paired devices whether the music plays on one of them.
    /// True when the handoff takes it from here.
    fn handoff_claim_play(&self) -> bool {
        false
    }
    fn shuffle_ordering(&self) -> Option<ShuffleOrdering> {
        None
    }
    /// Shuffle is set to Smooth: the sonic service orders what is to come.
    fn smooth_shuffle(&self) -> bool {
        false
    }
    /// The sonic service's smooth order of `ids`, starting at `start`. Blocking; asked from
    /// a worker thread. `None` when it did not answer.
    fn smooth_order(&self, _ids: &[String], _start: &str) -> Option<Vec<String>> {
        None
    }
    fn opens_player_on_play(&self) -> bool {
        false
    }
    fn show_player(&self) {}
    /// A mix playing whose shelf can extend it.
    fn mix_extends(&self, _source: &str) -> bool {
        false
    }
    fn extend_mix(&self, _source: &str) {}
    fn top_up_mixes_while_listening(&self) {}
    fn log(&self, area: &str, line: &str) {
        music_player::log::record(area, line);
    }
}

/// An app with nothing set up: the defaults above.
pub struct NoApp;
impl AppContext for NoApp {}

pub fn no_app() -> Arc<dyn AppContext> {
    Arc::new(NoApp)
}
