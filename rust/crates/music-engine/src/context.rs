//! Every method has the answer of an app with nothing set up, so a test fakes only what it is about.

use std::sync::Arc;

use music_core::models::Song;
use music_player::beatmatch::Plan as BeatPlan;
use music_player::dsp::DspChain;

use crate::dates::Date;
use crate::queue::PlaybackQueue;
use crate::remote::RemoteCommand;
use crate::resume::BookmarkWrite;
use crate::stations::Station;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    #[default]
    Original,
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

pub type ShuffleOrdering = Box<dyn Fn(&[usize], &[Song]) -> Vec<usize> + Send>;

pub trait AppContext: Send + Sync {
    fn network(&self) -> Network {
        Network::Wifi
    }
    fn download_path(&self, _song: &Song) -> Option<String> {
        None
    }
    fn download_is_original(&self, _song_id: &str) -> bool {
        true
    }
    fn uses_download(&self, _network: Network) -> bool {
        true
    }
    fn variant(&self, _song: &Song, _network: Network) -> Variant {
        Variant::Original
    }
    fn cached_file(&self, _song_id: &str, _variant: Variant) -> Option<String> {
        None
    }
    fn any_cached_file(&self, _song_id: &str) -> Option<String> {
        None
    }
    fn stream_url(&self, _song: &Song, _variant: Variant) -> Option<String> {
        None
    }
    fn converted_url(&self, _song: &Song) -> Option<String> {
        None
    }
    fn peer_url(&self, _song: &Song) -> Option<String> {
        None
    }
    fn is_server_silent(&self) -> bool {
        false
    }
    fn is_server_unreachable(&self) -> bool {
        false
    }

    fn video_mode(&self) -> bool {
        false
    }
    fn video_takes_over(&self, _song: &Song) -> bool {
        self.video_mode()
    }
    fn video_follow(&self, _song: Option<Song>, _at: f64, _playing: bool, _changed: bool) {}
    fn video_went_remote(&self) {}

    fn is_playable_here(&self, _song: &Song) -> bool {
        true
    }
    /// Blocking: asked from a worker thread.
    fn server_answers_quickly(&self) -> bool {
        true
    }

    fn transition_overlap(&self, _from: &Song, _to: &Song) -> Option<f64> {
        None
    }
    fn beat_matched_fades(&self) -> bool {
        false
    }
    fn beat_match(&self, _from: &Song, _to: &Song, _overlap: f64) -> Result<BeatPlan, String> {
        Err("no beats from sonic for one of them yet".into())
    }
    fn make_chain(&self, _song: &Song) -> Option<DspChain> {
        None
    }

    fn plan_cache(&self, _window: &[Song], _upcoming: &[Song], _hold: bool) {}
    fn source_changed_listener(&self) {}
    fn record_skip(&self, _song: &Song, _at: f64) {}
    fn record_play(&self, _song: &Song, _at: Date) {}
    fn scrobble(&self, _song_id: &str, _submission: bool, _at: Date) {}
    fn bookmark(&self, _write: BookmarkWrite) {}
    fn autoplay_enabled(&self) -> bool {
        false
    }
    /// Blocking: asked from a worker thread.
    fn autoplay_extend(&self, _generation: u64) -> Vec<Song> {
        Vec::new()
    }
    fn track_did_finish(&self, _next: Option<&Song>) -> bool {
        false
    }
    fn queue_changed(&self, _queue: &crate::queue::PlaybackQueue, _about: crate::autoplay::QueueAbout) {}
    fn queue_replaced(&self) {}
    fn record_start(&self, _songs: &[Song], _source: &str, _station: Option<&Station>) {}
    fn push_queue(&self, _queue: &PlaybackQueue, _elapsed: f64) {}
    fn push_queue_now(&self, _queue: &PlaybackQueue, _elapsed: f64) {}
    fn push_place(&self, _queue: &PlaybackQueue, _elapsed: f64) {}
    fn hold_uploads(&self, _seconds: f64) {}
    fn now_playing(&self, _info: Option<NowPlaying>) {}
    fn handoff_forward(&self, _command: &RemoteCommand) {}
    fn handoff_claim_play(&self) -> bool {
        false
    }
    fn shuffle_ordering(&self) -> Option<ShuffleOrdering> {
        None
    }
    fn sound_settings(&self) -> Option<Arc<music_player::dsp::DspStore>> {
        None
    }
    fn smooth_shuffle(&self) -> bool {
        false
    }
    fn flows(&self) -> bool {
        false
    }
    /// Blocking: asked from a worker thread.
    fn smooth_order(&self, _ids: &[String], _start: &str) -> Option<Vec<String>> {
        None
    }
    fn opens_player_on_play(&self) -> bool {
        false
    }
    fn show_player(&self) {}
    fn mix_extends(&self, _source: &str) -> bool {
        false
    }
    fn extend_mix(&self, _source: &str) {}
    fn top_up_mixes_while_listening(&self) {}
    fn log(&self, area: &str, line: &str) {
        music_player::log::record(area, line);
    }
}

pub struct NoApp;
impl AppContext for NoApp {}

pub fn no_app() -> Arc<dyn AppContext> {
    Arc::new(NoApp)
}
