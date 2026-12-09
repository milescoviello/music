//! The player's Song | Video switch, Change Video, and watching a YouTube result from
//! search -- YouTube Music's video side, with no ads. (Swift: `VideoService`.)
//!
//! A song's video is found by the sonic service and played through it as plain HLS (see
//! `music_core::video`). While a video stands in for the track, the player drives it and
//! shows its time; the switch is remembered and stays on from song to song: each song
//! plays its video when it has one and its own track when it has not. The service here
//! keeps what is known of each song's video, the hand pick and the automatic one, and
//! YouTube's results -- the player's stand-in side comes with the engine.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use music_core::models::Song;
use music_core::settings::Settings;
use music_core::video::{Match, Video, VideoClient, VideoQuality};

use crate::app::{App, Event};

/// Video chosen on the switch. Remembered between launches.
const WANTS_VIDEO_KEY: &str = "video.wantsVideo";
/// How tall videos play, from the Streaming settings.
const QUALITY_KEY: &str = "video.quality";

/// A test copy: every write is refused (PORT.md rule 5), read as it is asked -- as
/// GrabService's gate does, not the launch-time flag.
fn test_copy() -> bool {
    std::env::var_os("MUSIC_TEST_COPY").is_some()
}

/// What is known of a song's video.
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    Looking,
    Found(Match),
    Unavailable,
    Failed,
}

impl Lookup {
    pub fn video(&self) -> Option<&Video> {
        match self {
            Self::Found(matched) => matched.video.as_ref(),
            _ => None,
        }
    }
}

/// What the player shows for the song playing.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Showing {
    #[default]
    Song,
    /// Video chosen, and its video being found or opened.
    Loading,
    Video,
    /// Video chosen, but this song has none: its track plays.
    NoVideo,
    /// The video would not play: its track plays instead.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Progress {
    pub elapsed: f64,
    pub duration: f64,
    pub is_playing: bool,
    pub is_waiting: bool,
}

#[derive(Default)]
struct Inner {
    wants_video: bool,
    quality: VideoQuality,
    /// Each song's video, by song id, as far as it is known.
    lookups: HashMap<String, Lookup>,
    /// Songs a lookup is running for, so the same one is not asked twice at once.
    running: HashMap<String, ()>,
    showing: Showing,
    /// The video open now, a song's or one being watched.
    current: Option<Video>,
    /// A search result being watched by itself.
    watching: Option<Video>,
    is_watching_minimized: bool,
    /// Surfaces showing the video: while none is, pictures are dropped unscaled.
    surfaces: u32,
    /// Why the video being watched stopped, for its screen.
    watch_error: Option<String>,
    progress: Progress,
    /// The song whose video stands in for its track, while one does.
    song_id: Option<String>,
    /// Bumped by every show, hand-back and watch, so a late answer for an older one is
    /// dropped.
    generation: u64,
    /// Where the song starts in its video: the video's time minus this is the track's.
    offset: f64,
    /// What to go back to when a watched video is closed: whether a song's video was
    /// standing in, whether it played, and where it was.
    after_watching: Option<(bool, bool, f64)>,
    /// The every-quarter-second reading of the open video is running.
    ticking: bool,
    /// The open video's end was passed on.
    ended_reported: bool,
}

/// The player's video hooks, when the video side is not this service's: the phone's, whose
/// videos play through AVPlayer in Swift. (See `AppContext::video_follow`.)
pub trait VideoHooks: Send + Sync {
    fn mode(&self) -> bool;
    fn follow(&self, song: Option<Song>, at: f64, playing: bool, changed: bool);
    fn went_remote(&self);
}

/// The open video answering for the track: the player's transport drives it.
#[cfg(target_os = "linux")]
struct PlayerStandIn(std::sync::Weak<App>);

#[cfg(target_os = "linux")]
impl crate::controller::VideoStandIn for PlayerStandIn {
    fn play(&mut self) {
        if let Some(app) = self.0.upgrade() {
            app.video.play();
        }
    }

    fn pause(&mut self) {
        if let Some(app) = self.0.upgrade() {
            app.video.pause();
        }
    }

    fn seek(&mut self, seconds: f64) {
        if let Some(app) = self.0.upgrade() {
            app.video.inner.lock().unwrap().progress.elapsed = seconds;
            let a = app.clone();
            app.runtime.spawn(async move { a.video.seek(&a, seconds).await });
        }
    }
}

#[derive(Default)]
pub struct VideoService {
    inner: Mutex<Inner>,
    /// The video open now -- the window's surface and transport read it. Only the desktop
    /// opens one; the phone's stand-in is AVPlayer on the Swift side.
    #[cfg(target_os = "linux")]
    player: Mutex<music_player::video_player::VideoPlayer>,
}

impl VideoService {
    pub fn new(settings: &Settings) -> Self {
        let wants_video = settings.bool_or(WANTS_VIDEO_KEY, false);
        let quality = settings
            .int(QUALITY_KEY)
            .and_then(VideoQuality::from_raw)
            .unwrap_or(VideoQuality::Auto);
        Self {
            inner: Mutex::new(Inner {
                wants_video,
                quality,
                ..Default::default()
            }),
            #[cfg(target_os = "linux")]
            player: Mutex::new(music_player::video_player::VideoPlayer::new()),
        }
    }

    pub fn wants_video(&self) -> bool {
        self.inner.lock().unwrap().wants_video
    }

    pub fn quality(&self) -> VideoQuality {
        self.inner.lock().unwrap().quality
    }

    /// The switch, remembered. On: the song playing shows its video, from where the track
    /// is. Off: back to the track, where the video had got to.
    pub fn set_wants_video(&self, app: &Arc<App>, on: bool) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.wants_video == on {
                return;
            }
            if on && !Self::is_available(app) {
                return;
            }
            inner.wants_video = on;
        }
        app.settings.set(WANTS_VIDEO_KEY, on);
        app.emit(Event::Video);
        if on {
            let Some(snapshot) = app.engine().map(|e| e.snapshot()) else {
                return;
            };
            if let Some(song) = snapshot.current.clone() {
                self.show(app, song, snapshot.elapsed, snapshot.is_playing);
            }
        } else {
            self.back_to_song(app, None);
        }
    }

    /// A change reopens the video playing, where it had got to -- with the engine.
    pub fn set_quality(&self, app: &App, quality: VideoQuality) {
        let mut inner = self.inner.lock().unwrap();
        if inner.quality == quality {
            return;
        }
        inner.quality = quality;
        app.settings.set(QUALITY_KEY, quality.as_raw());
    }

    pub fn lookup(&self, id: &str) -> Option<Lookup> {
        self.inner.lock().unwrap().lookups.get(id).cloned()
    }

    pub fn showing(&self) -> Showing {
        self.inner.lock().unwrap().showing.clone()
    }

    pub fn current(&self) -> Option<Video> {
        self.inner.lock().unwrap().current.clone()
    }

    pub fn watching(&self) -> Option<Video> {
        self.inner.lock().unwrap().watching.clone()
    }

    pub fn is_watching_minimized(&self) -> bool {
        self.inner.lock().unwrap().is_watching_minimized
    }

    /// Shrinks the video being watched into the player bar, playing on: the watch stays, so
    /// closing the window must not end it. (Swift: `minimizeWatching`.)
    pub fn minimize_watching(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.watching.is_some() {
            inner.is_watching_minimized = true;
        }
    }

    /// The minimized video full screen again. (Swift: `expandWatching`.)
    pub fn expand_watching(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.watching.is_some() {
            inner.is_watching_minimized = false;
        }
    }

    pub fn watch_error(&self) -> Option<String> {
        self.inner.lock().unwrap().watch_error.clone()
    }

    pub fn progress(&self) -> Progress {
        self.inner.lock().unwrap().progress
    }

    /// Whether a song's video is standing in for its track.
    pub fn is_standing_in(&self) -> bool {
        self.inner.lock().unwrap().song_id.is_some()
    }

    pub fn client(app: &App) -> VideoClient {
        VideoClient::with_route(app.sonic.configuration(), Some(app.route.clone()))
    }

    /// The service answers, and this device is playing for itself rather than to another.
    pub fn is_available(app: &App) -> bool {
        app.sonic.status().is_some()
    }

    /// The song's video, looked up once and remembered. `warm` asks the service to open
    /// its streams ahead, so switching to it is quick. A lookup already running for the
    /// song answers `Looking`; its answer arrives on the event.
    pub async fn find(&self, app: &App, song: &Song, warm: bool) -> Lookup {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(known) = inner.lookups.get(&song.id) {
                if !matches!(known, Lookup::Looking | Lookup::Failed) {
                    return known.clone();
                }
            }
            if inner.running.contains_key(&song.id) {
                return Lookup::Looking;
            }
            inner.running.insert(song.id.clone(), ());
        }
        let client = Self::client(app);
        let artist = song.artist.as_deref().unwrap_or("");
        let duration = song.duration.map(|duration| duration as f64);
        let answer = match client.find(artist, &song.title, duration, warm).await {
            Ok(matched) => {
                if matched.video.is_none() {
                    Lookup::Unavailable
                } else {
                    Lookup::Found(matched)
                }
            }
            Err(_) => {
                app.log("video", &format!("lookup failed: {}", song.id));
                Lookup::Failed
            }
        };
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.remove(&song.id);
            inner.lookups.insert(song.id.clone(), answer.clone());
        }
        app.emit(Event::Video);
        answer
    }

    /// What the Change Video list offers: YouTube's results for the song, or for what was
    /// typed. A pasted link is that one video.
    pub async fn candidates(&self, app: &App, song: &Song, query: Option<&str>) -> Vec<Video> {
        let typed = query.unwrap_or("").trim();
        if let Some(id) = VideoClient::video_id_from_link(typed) {
            let client = Self::client(app);
            if let Ok(streams) = client.streams(&id, VideoQuality::Auto).await {
                return vec![Video {
                    id,
                    title: streams.title,
                    channel: streams.channel,
                    duration: Some(streams.duration),
                    verified: None,
                    views: None,
                    artist: None,
                    song: None,
                }];
            }
            let title = format!("YouTube video {id}");
            return vec![Video {
                id,
                title,
                channel: String::new(),
                duration: None,
                verified: None,
                views: None,
                artist: None,
                song: None,
            }];
        }
        let mut words: Vec<&str> = Vec::new();
        if let Some(artist) = song.artist.as_deref().filter(|artist| !artist.is_empty()) {
            words.push(artist);
        }
        words.push(&song.title);
        let text = if typed.is_empty() {
            words.join(" ")
        } else {
            typed.to_string()
        };
        Self::client(app).search(&text, 15).await.unwrap_or_default()
    }

    /// From now on this song plays `video`, on every device.
    pub async fn choose(&self, app: &Arc<App>, song: &Song, video: &Video) -> bool {
        if test_copy() {
            app.log(
                "video",
                &format!("a test copy doesn't write the video choice for {}", song.id),
            );
            return false;
        }
        match Self::client(app)
            .choose(video, song.artist.as_deref().unwrap_or(""), &song.title)
            .await
        {
            Ok(matched) => {
                self.inner
                    .lock()
                    .unwrap()
                    .lookups
                    .insert(song.id.clone(), Lookup::Found(matched));
                app.emit(Event::Video);
                self.reload_if_showing(app, song);
                true
            }
            Err(_) => false,
        }
    }

    /// Back to the video the service picks itself.
    pub async fn use_automatic(&self, app: &Arc<App>, song: &Song) -> bool {
        if test_copy() {
            app.log(
                "video",
                &format!("a test copy doesn't reset the video pick for {}", song.id),
            );
            return false;
        }
        if Self::client(app)
            .use_automatic(song.artist.as_deref().unwrap_or(""), &song.title)
            .await
            .is_err()
        {
            return false;
        }
        self.inner.lock().unwrap().lookups.remove(&song.id);
        self.find(app, song, true).await;
        self.reload_if_showing(app, song);
        true
    }

    /// YouTube's results for a search; nil when the search did not go through.
    pub async fn search(&self, app: &App, query: &str) -> Option<Vec<Video>> {
        if !Self::is_available(app) {
            return None;
        }
        Self::client(app).search(query, 15).await.ok()
    }

    // MARK: - A song's video in its track's place

    /// Video chosen, and the service answering. (The player asks; on the phone its hooks
    /// answer instead.)
    pub fn mode(&self, app: &App) -> bool {
        cfg!(target_os = "linux") && self.wants_video() && Self::is_available(app)
    }

    /// Whether play pressed with nothing standing in plays `song`'s video: not for a song
    /// known to have none, nor while a result is being watched. (Swift: `takesOverPlay`.)
    pub fn takes_over(&self, app: &App, song: &Song) -> bool {
        if !self.mode(app) {
            return false;
        }
        let inner = self.inner.lock().unwrap();
        inner.song_id.is_none()
            && inner.watching.is_none()
            && !matches!(inner.lookups.get(&song.id), Some(Lookup::Unavailable | Lookup::Failed))
    }

    /// From the player, on its thread: the song changed (`changed`), or play was pressed
    /// with Video chosen. The player has already let go of what stood in before, and holds
    /// the new track silent while video mode is on. (Swift: `trackChanged`.)
    pub fn follow(&self, app: &Arc<App>, song: Option<Song>, at: f64, playing: bool, changed: bool) {
        if !changed {
            if let Some(song) = song {
                self.show(app, song, at, true);
            }
            return;
        }
        // A result being watched: what was put on wins.
        if self.inner.lock().unwrap().watching.is_some() {
            self.clear_watch();
        }
        match song {
            Some(song) if self.mode(app) => self.show(app, song, 0.0, playing),
            _ => self.let_go(app),
        }
    }

    /// The video playing in `song`'s place, from `seconds` into the track.
    fn show(&self, app: &Arc<App>, song: Song, seconds: f64, playing: bool) {
        #[cfg(target_os = "linux")]
        {
            let duration = song.duration.unwrap_or(0) as f64;
            let generation = {
                let mut inner = self.inner.lock().unwrap();
                inner.generation += 1;
                inner.current = None;
                inner.showing = Showing::Loading;
                inner.song_id = Some(song.id.clone());
                inner.progress = Progress {
                    elapsed: seconds,
                    duration,
                    is_playing: playing,
                    is_waiting: true,
                };
                inner.generation
            };
            self.player.lock().unwrap().stop();
            // Taken over before the lookup, so the track is not heard while it runs. Whether it
            // plays is the player's once this runs: a tap that started the song has said so.
            let weak = Arc::downgrade(app);
            app.engine_send(move |e| {
                e.playback.begin_video(Box::new(PlayerStandIn(weak)), None);
                let playing = e.playback.is_playing;
                e.playback.mirror_video(seconds, duration, playing, true);
            });
            app.log(
                "video",
                &format!(
                    "\u{201c}{}\u{201d} ({}): its video in the track's place, from {seconds:.0} s",
                    song.title, song.id
                ),
            );
            app.emit(Event::Video);
            let app = app.clone();
            let runtime = app.runtime.handle().clone();
            runtime.spawn(async move {
                let lookup = app.video.find_answered(&app, &song).await;
                if !app.video.is_generation(generation, &song.id) {
                    return;
                }
                // Read now, not when asked: a pause while the video was being found counts.
                let playing_now = app.engine().map(|e| e.snapshot().is_playing).unwrap_or(playing);
                let found = match &lookup {
                    Lookup::Found(matched) => matched.video.clone().map(|video| (video, matched.offset)),
                    _ => None,
                };
                let Some((video, offset)) = found else {
                    app.log(
                        "video",
                        &format!(
                            "{}: {}, so the track plays",
                            song.id,
                            if lookup == Lookup::Failed {
                                "the video service didn't answer"
                            } else {
                                "no video"
                            }
                        ),
                    );
                    {
                        let mut inner = app.video.inner.lock().unwrap();
                        inner.showing = if lookup == Lookup::Failed {
                            Showing::Failed("Couldn't reach the video service.".into())
                        } else {
                            Showing::NoVideo
                        };
                        inner.song_id = None;
                        inner.current = None;
                        inner.progress = Progress::default();
                    }
                    app.emit(Event::Video);
                    app.engine_send(move |e| e.playback.end_video(Some(seconds), playing_now));
                    return;
                };
                {
                    let mut inner = app.video.inner.lock().unwrap();
                    inner.offset = offset;
                    inner.current = Some(video.clone());
                    inner.showing = Showing::Video;
                }
                app.emit(Event::Video);
                if let Err(message) = app
                    .video
                    .open(&app, &video, (seconds + offset).max(0.0), playing_now)
                    .await
                {
                    if app.video.is_generation(generation, &song.id) {
                        app.video.failed(&app, &message);
                    }
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (app, song, seconds, playing);
    }

    /// The song's lookup once it has an answer: a lookup already running is waited for.
    async fn find_answered(&self, app: &App, song: &Song) -> Lookup {
        for _ in 0..150 {
            let lookup = self.find(app, song, true).await;
            if lookup != Lookup::Looking {
                return lookup;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        Lookup::Failed
    }

    fn is_generation(&self, generation: u64, song_id: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.generation == generation && inner.song_id.as_deref() == Some(song_id)
    }

    /// Where in the track the video standing in has got to.
    fn song_position(&self, app: &App) -> f64 {
        let inner = self.inner.lock().unwrap();
        if inner.showing == Showing::Video {
            (inner.progress.elapsed - inner.offset).max(0.0)
        } else {
            app.engine().map(|e| e.snapshot().elapsed).unwrap_or(0.0)
        }
    }

    /// Back to the track, where the video had got to. `play` nil keeps the state it had.
    fn back_to_song(&self, app: &Arc<App>, play: Option<bool>) {
        let standing_in = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            if inner.song_id.is_none() {
                inner.showing = Showing::Song;
                false
            } else {
                true
            }
        };
        if !standing_in {
            app.emit(Event::Video);
            return;
        }
        let was_playing = app.engine().map(|e| e.snapshot().is_playing).unwrap_or(false);
        let position = self.song_position(app);
        self.stop_player();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.song_id = None;
            inner.current = None;
            inner.progress = Progress::default();
            inner.showing = Showing::Song;
        }
        app.emit(Event::Video);
        let play = play.unwrap_or(was_playing);
        app.engine_send(move |e| e.playback.end_video(Some(position), play));
    }

    /// The player has already let go of the video (a new song with Video off, or none):
    /// only this side's state goes.
    fn let_go(&self, app: &App) {
        if self.inner.lock().unwrap().song_id.is_some() {
            app.log("video", "the track plays itself again");
        }
        let standing_in = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            let was = inner.song_id.take().is_some();
            inner.current = None;
            inner.progress = Progress::default();
            inner.showing = Showing::Song;
            was
        };
        if standing_in {
            self.stop_player();
        }
        app.emit(Event::Video);
    }

    /// Another device is being played to: the video stops. The switch is kept for later.
    pub fn player_went_remote(&self) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            inner.song_id = None;
            inner.watching = None;
            inner.is_watching_minimized = false;
            inner.after_watching = None;
            inner.current = None;
            inner.showing = Showing::Song;
            inner.progress = Progress::default();
        }
        self.stop_player();
    }

    /// A new pick for the song playing: shown at once, from where it was.
    pub fn reload_if_showing(&self, app: &Arc<App>, song: &Song) {
        let Some(snapshot) = app.engine().map(|e| e.snapshot()) else {
            return;
        };
        if snapshot.current.as_ref().map(|c| &c.id) != Some(&song.id)
            || !self.mode(app)
            || self.inner.lock().unwrap().watching.is_some()
        {
            return;
        }
        let standing = self.inner.lock().unwrap().song_id.as_deref() == Some(song.id.as_str());
        let seconds = if standing {
            self.song_position(app)
        } else {
            snapshot.elapsed
        };
        self.inner.lock().unwrap().song_id = None;
        self.show(app, song.clone(), seconds, snapshot.is_playing);
    }

    fn stop_player(&self) {
        #[cfg(target_os = "linux")]
        self.player.lock().unwrap().stop();
    }

    // MARK: - Watching a search result

    /// Plays a search result by itself, full screen. What was playing pauses, and picks up
    /// again where it was when the video is closed.
    #[cfg(target_os = "linux")]
    pub async fn watch(&self, app: &Arc<App>, video: &Video) {
        let snapshot = app.engine().map(|e| e.snapshot());
        if self.inner.lock().unwrap().watching.is_some() {
            self.finish_watching(app, false);
        }
        let song_video = self.inner.lock().unwrap().song_id.is_some();
        let playing = snapshot.as_ref().is_some_and(|s| s.is_playing);
        let position = if song_video {
            self.song_position(app)
        } else {
            snapshot.map(|s| s.elapsed).unwrap_or(0.0)
        };
        if song_video {
            // Its place kept: the switch stays on Video, and closing brings it back.
            {
                let mut inner = self.inner.lock().unwrap();
                inner.generation += 1;
                inner.song_id = None;
                inner.current = None;
                inner.showing = Showing::Song;
            }
            self.stop_player();
            app.engine_send(move |e| e.playback.end_video(Some(position), false));
        } else if playing {
            app.engine_send(|e| e.playback.pause());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.after_watching = Some((song_video, playing, position));
            inner.generation += 1;
            inner.watching = Some(video.clone());
            inner.is_watching_minimized = false;
            inner.current = Some(video.clone());
            inner.watch_error = None;
            inner.offset = 0.0;
            inner.progress = Progress {
                elapsed: 0.0,
                duration: video.duration.unwrap_or(0.0),
                is_playing: true,
                is_waiting: true,
            };
        }
        // A stand-in too, so the media keys and the desktop's controls drive the video, not
        // the paused music underneath -- shown there as the video, never counted as a play.
        let shown = Song {
            id: format!("youtube:{}", video.id),
            title: video.title.clone(),
            artist: Some(video.channel.clone()),
            duration: video.duration.map(|d| d.round() as i64),
            ..Default::default()
        };
        let weak = Arc::downgrade(app);
        app.engine_send(move |e| e.playback.begin_video(Box::new(PlayerStandIn(weak)), Some(shown)));
        app.emit(Event::Video);
        if let Err(message) = self.open(app, video, 0.0, true).await {
            let mut inner = self.inner.lock().unwrap();
            if inner.watching.as_ref().is_some_and(|watching| watching.id == video.id) {
                inner.watch_error = Some(message);
                inner.progress.is_playing = false;
                inner.progress.is_waiting = false;
            }
        }
    }

    /// Resolve the streams and open the session at the time asked for, and keep reading
    /// it. The failure, in words to show.
    #[cfg(target_os = "linux")]
    async fn open(&self, app: &Arc<App>, video: &Video, at: f64, playing: bool) -> Result<(), String> {
        let quality = self.player.lock().unwrap().quality();
        let client = Self::client(app);
        let resolved = music_player::video_player::VideoPlayer::resolve(&video.id, quality, &client).await?;
        let pictures = {
            let mut inner = self.inner.lock().unwrap();
            inner.ended_reported = false;
            inner.surfaces > 0
        };
        self.player
            .lock()
            .unwrap()
            .open(&video.id, resolved, at, playing, pictures);
        self.start_ticking(app);
        Ok(())
    }

    /// Closes the video being watched, and the music carries on where it was.
    #[cfg(target_os = "linux")]
    pub fn stop_watching(&self, app: &Arc<App>) {
        self.finish_watching(app, true);
    }

    #[cfg(target_os = "linux")]
    fn finish_watching(&self, app: &Arc<App>, resume: bool) {
        if self.inner.lock().unwrap().watching.is_none() {
            return;
        }
        let back = self.clear_watch();
        app.engine_send(move |e| e.playback.end_video(back.map(|b| b.2), false));
        let Some((song_video, playing, position)) = back else {
            return;
        };
        if !resume {
            return;
        }
        let current = app.engine().and_then(|e| e.snapshot().current);
        match current {
            Some(song) if song_video && self.mode(app) => self.show(app, song, position, playing),
            _ if playing => app.engine_send(|e| e.playback.play(false)),
            _ => {}
        }
    }

    /// The watch state gone, and what it was to go back to.
    fn clear_watch(&self) -> Option<(bool, bool, f64)> {
        let back = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            inner.watching = None;
            inner.is_watching_minimized = false;
            inner.current = None;
            inner.watch_error = None;
            inner.progress = Progress::default();
            inner.after_watching.take()
        };
        self.stop_player();
        back
    }

    // MARK: - The open video, read four times a second

    #[cfg(target_os = "linux")]
    fn start_ticking(&self, app: &Arc<App>) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.ticking {
                return;
            }
            inner.ticking = true;
        }
        let weak = Arc::downgrade(app);
        let _ = std::thread::Builder::new().name("Music video".into()).spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let Some(app) = weak.upgrade() else { return };
                if !app.video.tick_once(&app) {
                    app.video.inner.lock().unwrap().ticking = false;
                    return;
                }
            }
        });
    }

    /// One reading: the time to the player, the end, the failure. False once nothing is
    /// open to read.
    #[cfg(target_os = "linux")]
    fn tick_once(&self, app: &Arc<App>) -> bool {
        let (song_video, watching) = {
            let inner = self.inner.lock().unwrap();
            (inner.song_id.is_some(), inner.watching.is_some())
        };
        if !song_video && !watching {
            return false;
        }
        let Ok(mut player) = self.player.try_lock() else {
            return true;
        };
        if !player.is_open() {
            return true;
        }
        let tick = player.tick();
        let progress = player.progress();
        if self.inner.lock().unwrap().surfaces == 0 {
            player.drop_due();
        }
        drop(player);
        let ended = {
            let mut inner = self.inner.lock().unwrap();
            inner.progress = Progress {
                elapsed: progress.elapsed,
                duration: progress.duration,
                is_playing: progress.is_playing,
                is_waiting: progress.is_waiting,
            };
            let first = tick.ended && !inner.ended_reported;
            if tick.ended {
                inner.ended_reported = true;
            }
            first
        };
        if let Some(failure) = tick.failure {
            if watching {
                {
                    let mut inner = self.inner.lock().unwrap();
                    inner.watch_error = Some(failure);
                    inner.progress.is_playing = false;
                    inner.progress.is_waiting = false;
                }
                let p = self.progress();
                app.engine_send(move |e| e.playback.mirror_video(p.elapsed, p.duration, false, false));
            } else {
                self.failed(app, &failure);
            }
            return true;
        }
        if ended {
            if watching {
                self.inner.lock().unwrap().progress.is_playing = false;
                let p = self.progress();
                app.engine_send(move |e| e.playback.mirror_video(p.elapsed, p.duration, false, false));
            } else {
                self.ended(app);
            }
            return true;
        }
        // An ended video says nothing more: the player has moved on from it.
        if self.inner.lock().unwrap().ended_reported {
            return true;
        }
        let p = self.progress();
        app.engine_send(move |e| {
            e.playback
                .mirror_video(p.elapsed, p.duration, p.is_playing, p.is_waiting)
        });
        true
    }

    /// The song's video played to its end: on to the next song, as a track ending does. The
    /// same song again (repeat one) starts its video over.
    #[cfg(target_os = "linux")]
    fn ended(&self, app: &Arc<App>) {
        app.log("video", "the song's video played to its end");
        let a = app.clone();
        app.engine_send(move |e| {
            let before = e.playback.current_song.as_ref().map(|s| s.id.clone());
            e.playback.video_finished();
            let after = e.playback.current_song.as_ref().map(|s| s.id.clone());
            let standing = a.video.inner.lock().unwrap().song_id.clone();
            // Only repeat one: an ending that goes on to Autoplay keeps the same song a
            // moment while the next ones are chosen.
            if before == after && standing == before && e.playback.is_playing && e.playback.repeats_one() {
                let offset = a.video.inner.lock().unwrap().offset;
                a.video.inner.lock().unwrap().ended_reported = false;
                let b = a.clone();
                a.runtime.spawn(async move {
                    b.video.seek(&b, offset).await;
                });
            }
        });
    }

    /// The video would not play: its track plays instead, from where the video was.
    #[cfg(target_os = "linux")]
    fn failed(&self, app: &Arc<App>, message: &str) {
        app.log("video", &format!("playback failed: {message}"));
        let position = self.song_position(app);
        let playing = app.engine().map(|e| e.snapshot().is_playing).unwrap_or(false);
        {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            if let Some(id) = inner.song_id.take() {
                inner.lookups.insert(id, Lookup::Failed);
            }
            inner.current = None;
            inner.progress = Progress::default();
            inner.showing = Showing::Failed(message.to_string());
        }
        self.stop_player();
        app.emit(Event::Video);
        app.engine_send(move |e| e.playback.end_video(Some(position), playing));
    }

    /// The video's time as last read (the window and the player read it; the reading
    /// itself runs on its own).
    #[cfg(target_os = "linux")]
    pub fn tick(&self) -> Option<music_player::video_player::Progress> {
        None
    }

    /// The picture due now, for the surface's frame callback.
    #[cfg(target_os = "linux")]
    pub fn take_frame(&self) -> Option<music_player::video::Frame> {
        self.player.try_lock().ok()?.take_frame()
    }

    #[cfg(target_os = "linux")]
    pub fn play(&self) {
        self.player.lock().unwrap().play();
    }

    #[cfg(target_os = "linux")]
    pub fn pause(&self) {
        self.player.lock().unwrap().pause();
    }

    /// Reopens at the new time: the two streams come from the service on the same
    /// network, so this is quick, and it keeps the two decoders exactly together.
    #[cfg(target_os = "linux")]
    pub async fn seek(&self, app: &Arc<App>, seconds: f64) {
        let (video, at) = {
            let inner = self.inner.lock().unwrap();
            let Some(video) = inner.watching.clone().or_else(|| inner.current.clone()) else {
                return;
            };
            let progress = inner.progress;
            let cap = if progress.duration > 0.0 {
                progress.duration - 0.5
            } else {
                seconds
            };
            (video, seconds.max(0.0).min(cap.max(0.0)))
        };
        let playing = self.inner.lock().unwrap().progress.is_playing;
        if let Err(message) = self.open(app, &video, at, playing).await {
            if self.inner.lock().unwrap().song_id.is_some() {
                self.failed(app, &message);
            }
        }
    }

    /// A surface is showing the video. While none is, frames are decoded and dropped
    /// without being scaled, and only the sound plays.
    #[cfg(target_os = "linux")]
    pub fn attach_surface(&self) {
        self.inner.lock().unwrap().surfaces += 1;
        self.player.lock().unwrap().set_wants_pictures(true);
    }

    #[cfg(target_os = "linux")]
    pub fn detach_surface(&self) {
        let pictures = {
            let mut inner = self.inner.lock().unwrap();
            inner.surfaces = inner.surfaces.saturating_sub(1);
            inner.surfaces > 0
        };
        self.player.lock().unwrap().set_wants_pictures(pictures);
    }
}
