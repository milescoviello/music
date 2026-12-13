//! The phone's side of playback: playing to another device, a video in the track's place, the hooks the
//! phone gives the engine, and what it tells the engine changed.

use super::*;

// MARK: - Playing to another device

/// The phone's side of a device it plays to: each command as its wire JSON, the same
/// camelCase shape the desktop reads.
#[uniffi::export(with_foreign)]
pub trait RemoteLink: Send + Sync {
    fn send(&self, command_json: String);
}

pub(crate) struct RemoteBridge(pub(crate) std::sync::Arc<dyn RemoteLink>);

impl music_engine::controller::RemoteLink for RemoteBridge {
    fn send(&self, command: music_engine::remote::RemoteCommand) {
        if let Ok(json) = serde_json::to_string(&command) {
            self.0.send(json);
        }
    }
}

/// Plays to another device from now on (Swift: `RemotePlayers` handing the session over).
#[uniffi::export]
pub fn control(link: std::sync::Arc<dyn RemoteLink>) {
    with_engine(move |e| e.send(move |g| g.playback.control(Box::new(RemoteBridge(link)))));
}

/// Back to this device: its own queue from disk, paused (Swift: `controlLocally`).
#[uniffi::export]
pub fn control_locally() {
    with_engine(|e| e.send(|g| g.playback.control_locally()));
}

/// What the device being controlled says it is doing (Swift: `PlaybackController.mirror`).
#[uniffi::export]
pub fn mirror(
    queue_json: String,
    is_playing: bool,
    is_buffering: bool,
    can_add_to_up_next: bool,
    duration: f64,
    speed: f32,
    elapsed: f64,
) {
    let Ok(queue) = serde_json::from_str::<music_engine::queue::PlaybackQueue>(&queue_json) else {
        return;
    };
    with_engine(move |e| {
        e.send(move |g| {
            g.playback.mirror(
                queue,
                is_playing,
                is_buffering,
                can_add_to_up_next,
                duration,
                speed,
                elapsed,
            )
        })
    });
}

// MARK: - A video in the track's place

/// The phone's video stand-in: the transport goes to it while it stands in.
#[uniffi::export(with_foreign)]
pub trait VideoStandInLink: Send + Sync {
    fn play(&self);
    fn pause(&self);
    fn seek(&self, seconds: f64);
}

pub(crate) struct VideoBridge(pub(crate) std::sync::Mutex<std::sync::Arc<dyn VideoStandInLink>>);

impl music_engine::controller::VideoStandIn for VideoBridge {
    fn play(&mut self) {
        self.0.lock().unwrap().play();
    }
    fn pause(&mut self) {
        self.0.lock().unwrap().pause();
    }
    fn seek(&mut self, seconds: f64) {
        self.0.lock().unwrap().seek(seconds);
    }
}

/// The phone's Swift side, for what it keeps itself: the log (it shows and sends it), and the
/// plays and skips the player counts (its history and skip log, which its Stats, mixes and
/// Taste sync read). Register before `start_engine`, so the first lines go there too.
#[uniffi::export(with_foreign)]
pub trait PhoneHooks: Send + Sync {
    fn log(&self, area: String, message: String);
    /// `song_json` played, counted at `at_unix`.
    fn played(&self, song_json: String, at_unix: f64);
    /// `song_json` skipped by hand, `position` seconds in.
    fn skipped(&self, song_json: String, position: f64);
    /// The sleep timer's end of track (or album) came, and the player stopped.
    fn sleep_stopped(&self);
    /// Autoplay's songs for the end of the queue, as a JSON array: the ones the phone shows
    /// under the queue, for the engine to add. `[]` when Autoplay is off or found nothing.
    /// Asked from a worker thread, never the main one, and waited for.
    fn autoplay_songs(&self) -> String;
}

pub(crate) fn phone_hooks_slot() -> &'static Mutex<Option<std::sync::Arc<dyn PhoneHooks>>> {
    static SLOT: OnceLock<Mutex<Option<std::sync::Arc<dyn PhoneHooks>>>> = OnceLock::new();
    SLOT.get_or_init(Default::default)
}

pub(crate) struct PhonePlays(pub(crate) std::sync::Arc<dyn PhoneHooks>);

impl music_engine::app::PlayHooks for PhonePlays {
    fn played(&self, song: &music_core::models::Song, at_unix: f64) {
        if let Ok(json) = serde_json::to_string(song) {
            self.0.played(json, at_unix);
        }
    }

    fn skipped(&self, song: &music_core::models::Song, position: f64) {
        if let Ok(json) = serde_json::to_string(song) {
            self.0.skipped(json, position);
        }
    }

    fn sleep_stopped(&self) {
        self.0.sleep_stopped();
    }

    fn has_autoplay(&self) -> bool {
        true
    }

    fn has_guest_dj(&self) -> bool {
        true
    }

    fn autoplay_songs(&self) -> Vec<music_core::models::Song> {
        songs_of(&self.0.autoplay_songs())
    }
}

/// The phone's sleep timer, set to stop at a track's end: the player, which knows when a
/// track ends, stops there. `mode` is "track", "album" (with `album_id`) or "off". A timer
/// with a deadline stays the Swift side's, which fades the player out itself.
#[uniffi::export]
pub fn set_sleep_at_track_end(mode: String, album_id: Option<String>) {
    let Some(app) = app_slot().lock().unwrap().clone() else {
        return;
    };
    let mut timer = app.sleep_timer.lock().unwrap();
    match (mode.as_str(), album_id) {
        ("track", _) => timer.arm_end_of_track(),
        ("album", Some(id)) => timer.arm_end_of_album(&id),
        _ => timer.cancel(),
    }
}

#[uniffi::export]
pub fn register_phone_hooks(hooks: std::sync::Arc<dyn PhoneHooks>) {
    let for_log = hooks.clone();
    music_core::diagnostics::forward_to(move |area, message| for_log.log(area.to_string(), message.to_string()));
    *phone_hooks_slot().lock().unwrap() = Some(hooks.clone());
    if let Some(app) = app_slot().lock().unwrap().clone() {
        *app.play_hooks.write().unwrap() = Some(Box::new(PhonePlays(hooks)));
    }
}

/// The phone's video side, told when the song changes or play is pressed with Video
/// chosen: it shows the song's video (`begin_video`) or hands back the track (`end_video`).
/// While video mode is on, a new song waits silent for that answer.
#[uniffi::export(with_foreign)]
pub trait VideoFollower: Send + Sync {
    /// `song_json` is the song now playing, or nil; `changed` for a change of song (from
    /// 0), else play pressed at `at`.
    fn follow(&self, song_json: Option<String>, at: f64, playing: bool, changed: bool);
    /// Another device is being played to: the video stops.
    fn went_remote(&self);
}

pub(crate) struct FollowerHooks {
    follower: std::sync::Arc<dyn VideoFollower>,
}

impl music_engine::video_service::VideoHooks for FollowerHooks {
    fn mode(&self) -> bool {
        video_mode_slot().load(std::sync::atomic::Ordering::SeqCst)
    }

    fn follow(&self, song: Option<music_core::models::Song>, at: f64, playing: bool, changed: bool) {
        let json = song.and_then(|s| serde_json::to_string(&s).ok());
        self.follower.follow(json, at, playing, changed);
    }

    fn went_remote(&self) {
        self.follower.went_remote();
    }
}

pub(crate) fn video_mode_slot() -> &'static std::sync::atomic::AtomicBool {
    static MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &MODE
}

/// The phone's video side, for the player to tell. Registered once the engine has started.
#[uniffi::export]
pub fn register_video_follower(follower: std::sync::Arc<dyn VideoFollower>) {
    let Some(app) = app_slot().lock().unwrap().clone() else {
        return;
    };
    *app.video_hooks.write().unwrap() = Some(Box::new(FollowerHooks { follower }));
}

/// Video chosen on the switch and the video service answering (Swift: `wantsVideo &&
/// isAvailable`): while it is, a new song waits silent for its video.
#[uniffi::export]
pub fn set_video_mode(on: bool) {
    video_mode_slot().store(on, std::sync::atomic::Ordering::SeqCst);
}

/// The video takes over: the track pauses where it is (Swift: `VideoService` opening it).
#[uniffi::export]
pub fn begin_video(stand_in: std::sync::Arc<dyn VideoStandInLink>, showing_json: Option<String>) {
    let showing: Option<music_core::models::Song> = showing_json.as_deref().and_then(|s| serde_json::from_str(s).ok());
    with_engine(move |e| {
        e.send(move |g| {
            g.playback
                .begin_video(Box::new(VideoBridge(std::sync::Mutex::new(stand_in))), showing)
        })
    });
}

/// The video closed, and the track carries on (Swift: `VideoService`'s `endVideo`).
#[uniffi::export]
pub fn end_video(resuming_at: Option<f64>, play: bool) {
    with_engine(move |e| e.send(move |g| g.playback.end_video(resuming_at, play)));
}

/// The video played to its end: the track carries on (Swift: `VideoService`).
#[uniffi::export]
pub fn video_finished() {
    with_engine(|e| e.send(|g| g.playback.video_finished()));
}

/// The video's own time and state, shown as the player's (Swift: `mirrorVideo`).
#[uniffi::export]
pub fn mirror_video(elapsed: f64, duration: f64, playing: bool, buffering: bool) {
    with_engine(move |e| e.send(move |g| g.playback.mirror_video(elapsed, duration, playing, buffering)));
}

/// The network changed under the player (Swift: `networkChanged`).
#[uniffi::export]
pub fn network_changed() {
    with_engine(|e| e.send(|g| g.playback.network_changed()));
}

/// The network the phone is on now: "wifi", "cellular" (or Low Data Mode, a hotspot) or
/// "offline". The streaming settings follow it, the player plans again, and plays recorded
/// offline go up when it comes back. (Swift: `Reachability.network`.)
#[uniffi::export]
pub fn set_network(network: String) {
    let network = match network.as_str() {
        "cellular" => Network::Cellular,
        "offline" => Network::Offline,
        "wired" => Network::Wired,
        _ => Network::Wifi,
    };
    let app = app_slot().lock().unwrap().clone();
    if let Some(app) = app {
        app.network_changed(network);
    }
}

/// The streaming settings changed, so the next track's plan is made again (Swift:
/// `streamingSettingsChanged`).
#[uniffi::export]
pub fn streaming_settings_changed() {
    with_engine(|e| e.send(|g| g.playback.streaming_settings_changed()));
}

/// Sweet Fades or Beat-Matched Fades was switched (Swift: `transitionSettingsChanged`).
#[uniffi::export]
pub fn transition_settings_changed() {
    with_engine(|e| e.send(|g| g.playback.transition_settings_changed()));
}

/// The track's source changed -- a video was picked for it, say (Swift:
/// `sourceChanged`).
#[uniffi::export]
pub fn source_changed(song_id: String) {
    with_engine(move |e| e.send(move |g| g.playback.source_changed(&song_id)));
}

/// The server went silent: the player holds what it has (Swift: `serverWentSilent`).
#[uniffi::export]
pub fn server_went_silent() {
    with_engine(|e| e.send(|g| g.playback.server_went_silent()));
}

/// Fades out and pauses over `seconds` (Swift: `fadeOutAndPause`).
#[uniffi::export]
pub fn fade_out_and_pause(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.fade_out_and_pause(seconds)));
}

/// A music video as the service knows it (Swift: `VideoClient.Video`).
#[derive(uniffi::Record, Clone, Debug)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: Option<f64>,
    pub verified: Option<bool>,
    pub views: Option<i64>,
    /// The service's reading of what the video is of, for asking the library to get it.
    pub artist: Option<String>,
    pub song: Option<String>,
}

impl From<music_core::video::Video> for Video {
    fn from(video: music_core::video::Video) -> Self {
        Self {
            id: video.id,
            title: video.title,
            channel: video.channel,
            duration: video.duration,
            verified: video.verified,
            views: video.views,
            artist: video.artist,
            song: video.song,
        }
    }
}

/// A song's video: chosen by hand, found by the service, or none.
#[derive(uniffi::Record, Clone, Debug)]
pub struct Match {
    pub video: Option<Video>,
    pub manual: bool,
    pub offset: f64,
}

impl From<music_core::video::Match> for Match {
    fn from(matched: music_core::video::Match) -> Self {
        Self {
            video: matched.video.map(Video::from),
            manual: matched.manual,
            offset: matched.offset,
        }
    }
}

/// What the player opens: the tallest video stream and the best audio, as paths on the
/// service.
#[derive(uniffi::Record, Clone, Debug)]
pub struct Streams {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub video: String,
    pub audio: String,
    pub audio_codec: String,
}

impl From<music_core::video::Streams> for Streams {
    fn from(streams: music_core::video::Streams) -> Self {
        Self {
            id: streams.id,
            title: streams.title,
            channel: streams.channel,
            duration: streams.duration,
            width: streams.width,
            height: streams.height,
            video: streams.video,
            audio: streams.audio,
            audio_codec: streams.audio_codec,
        }
    }
}

/// A video's length as the screens say it: "3:41", or "1:02:05" past the hour.
#[uniffi::export]
pub fn video_duration_text(duration: Option<f64>) -> Option<String> {
    let duration = duration.filter(|duration| *duration > 0.0)?;
    let seconds = duration.round() as i64;
    Some(if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    })
}

/// "Channel · 3:41", for a row's second line.
#[uniffi::export]
pub fn video_subtitle(channel: String, duration: Option<f64>) -> String {
    let channel = if channel.is_empty() { None } else { Some(channel) };
    let parts: Vec<Option<String>> = vec![channel, video_duration_text(duration)];
    parts.iter().flatten().cloned().collect::<Vec<_>>().join(" · ")
}

/// The video id in a YouTube link someone pasted, or nil. Takes watch, share, Shorts,
/// embed and YouTube Music links, and a bare id.
#[uniffi::export]
pub fn video_id_from_link(text: String) -> Option<String> {
    music_core::video::VideoClient::video_id_from_link(&text)
}
