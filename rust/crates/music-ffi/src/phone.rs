use super::*;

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

#[uniffi::export]
pub fn control(link: std::sync::Arc<dyn RemoteLink>) {
    with_engine(move |e| e.send(move |g| g.playback.control(Box::new(RemoteBridge(link)))));
}

#[uniffi::export]
pub fn control_locally() {
    with_engine(|e| e.send(|g| g.playback.control_locally()));
}

#[derive(uniffi::Record)]
pub struct MirroredState {
    pub position: i64,
    pub repeat_mode: String,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub can_add_to_up_next: bool,
    pub duration: f64,
    pub speed: f32,
    pub elapsed: f64,
}

/// The list only when it is another one: this is called four times a second, on the main thread.
#[uniffi::export]
pub fn mirror(new_list_json: Option<String>, state: MirroredState) {
    let state = music_engine::remote::Mirrored {
        position: usize::try_from(state.position).unwrap_or(0),
        repeat_mode: repeat_mode_of(&state.repeat_mode),
        is_playing: state.is_playing,
        is_buffering: state.is_buffering,
        can_add_to_up_next: state.can_add_to_up_next,
        duration: state.duration,
        speed: state.speed,
        elapsed: state.elapsed,
    };
    with_engine(move |e| {
        e.send(move |g| {
            let new_list = new_list_json.and_then(|json| serde_json::from_str(&json).ok());
            g.playback.mirror(new_list, state);
        })
    });
}

fn repeat_mode_of(name: &str) -> music_engine::models::RepeatMode {
    serde_json::from_value(name.into()).unwrap_or_default()
}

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

/// Register before `start_engine`, so the first lines go there too.
#[uniffi::export(with_foreign)]
pub trait PhoneHooks: Send + Sync {
    fn log(&self, area: String, message: String);
    fn played(&self, song_json: String, at_unix: f64);
    fn skipped(&self, song_json: String, position: f64);
    fn sleep_stopped(&self);
    /// Asked from a worker thread, never the main one, and waited for.
    fn autoplay_songs(&self) -> String;
}

pub(crate) fn phone_hooks_slot() -> &'static Slot<std::sync::Arc<dyn PhoneHooks>> {
    static SLOT: Slot<std::sync::Arc<dyn PhoneHooks>> = Slot::new();
    &SLOT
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

/// A timer with a deadline stays the Swift side's, which fades the player out itself.
#[uniffi::export]
pub fn set_sleep_at_track_end(mode: String, album_id: Option<String>) {
    let Some(app) = app_slot().get() else {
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
    phone_hooks_slot().set(Some(hooks.clone()));
    if let Some(app) = app_slot().get() {
        app.play_hooks.set(Some(std::sync::Arc::new(PhonePlays(hooks))));
    }
}

#[uniffi::export(with_foreign)]
pub trait VideoFollower: Send + Sync {
    fn follow(&self, song_json: Option<String>, at: f64, playing: bool, changed: bool);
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

#[uniffi::export]
pub fn register_video_follower(follower: std::sync::Arc<dyn VideoFollower>) {
    let Some(app) = app_slot().get() else {
        return;
    };
    app.video_hooks
        .set(Some(std::sync::Arc::new(FollowerHooks { follower })));
}

#[uniffi::export]
pub fn set_video_mode(on: bool) {
    video_mode_slot().store(on, std::sync::atomic::Ordering::SeqCst);
}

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

#[uniffi::export]
pub fn end_video(resuming_at: Option<f64>, play: bool) {
    with_engine(move |e| e.send(move |g| g.playback.end_video(resuming_at, play)));
}

#[uniffi::export]
pub fn video_finished() {
    with_engine(|e| e.send(|g| g.playback.video_finished()));
}

#[uniffi::export]
pub fn mirror_video(elapsed: f64, duration: f64, playing: bool, buffering: bool) {
    with_engine(move |e| e.send(move |g| g.playback.mirror_video(elapsed, duration, playing, buffering)));
}

#[uniffi::export]
pub fn network_changed() {
    with_engine(|e| e.send(|g| g.playback.network_changed()));
}

#[uniffi::export]
pub fn set_network(network: String) {
    let network = match network.as_str() {
        "cellular" => Network::Cellular,
        "offline" => Network::Offline,
        "wired" => Network::Wired,
        _ => Network::Wifi,
    };
    let app = app_slot().get();
    if let Some(app) = app {
        app.network_changed(network);
    }
}

#[uniffi::export]
pub fn streaming_settings_changed() {
    with_engine(|e| e.send(|g| g.playback.streaming_settings_changed()));
}

#[uniffi::export]
pub fn sound_settings_changed() {
    if let Some(app) = crate::app_slot().get() {
        music_engine::audio_settings::AudioSettings::reload(&app);
        crate::sound_ahead::settings_changed();
    }
}

#[uniffi::export]
pub fn source_changed(song_id: String) {
    with_engine(move |e| e.send(move |g| g.playback.source_changed(&song_id)));
}

#[uniffi::export]
pub fn server_went_silent() {
    with_engine(|e| e.send(|g| g.playback.server_went_silent()));
}

#[uniffi::export]
pub fn server_may_be_back() {
    let app = app_slot().get();
    if let Some(app) = app {
        app.server_may_be_back();
    }
}

#[uniffi::export]
pub fn server_address_changed() {
    let app = app_slot().get();
    if let Some(app) = app {
        app.server_address_changed();
    }
}

#[uniffi::export]
pub fn fade_out_and_pause(seconds: f64) {
    with_engine(move |e| e.send(move |g| g.playback.fade_out_and_pause(seconds)));
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: Option<f64>,
    pub verified: Option<bool>,
    pub views: Option<i64>,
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

#[uniffi::export]
pub fn video_subtitle(channel: String, duration: Option<f64>) -> String {
    let channel = if channel.is_empty() { None } else { Some(channel) };
    let parts: Vec<Option<String>> = vec![channel, video_duration_text(duration)];
    parts.iter().flatten().cloned().collect::<Vec<_>>().join(" · ")
}

#[uniffi::export]
pub fn video_id_from_link(text: String) -> Option<String> {
    music_core::video::VideoClient::video_id_from_link(&text)
}
