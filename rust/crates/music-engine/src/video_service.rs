use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use music_core::models::Song;
use music_core::settings::Settings;
use music_core::video::{Match, Video, VideoClient, VideoQuality};

use crate::app::{App, Event};

mod open_video;
mod standing_in;
mod watching;

const WANTS_VIDEO_KEY: &str = "video.wantsVideo";
const QUALITY_KEY: &str = "video.quality";

fn test_copy() -> bool {
    std::env::var_os("MUSIC_TEST_COPY").is_some()
}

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

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Showing {
    #[default]
    Song,
    Loading,
    Video,
    NoVideo,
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
    lookups: HashMap<String, Lookup>,
    running: HashMap<String, ()>,
    showing: Showing,
    current: Option<Video>,
    watching: Option<Video>,
    is_watching_minimized: bool,
    surfaces: u32,
    watch_error: Option<String>,
    progress: Progress,
    song_id: Option<String>,
    generation: u64,
    offset: f64,
    after_watching: Option<(bool, bool, f64)>,
    ticking: bool,
    ended_reported: bool,
}

pub trait VideoHooks: Send + Sync {
    fn mode(&self) -> bool;
    fn follow(&self, song: Option<Song>, at: f64, playing: bool, changed: bool);
    fn went_remote(&self);
}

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

    pub fn minimize_watching(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.watching.is_some() {
            inner.is_watching_minimized = true;
        }
    }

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

    pub fn is_standing_in(&self) -> bool {
        self.inner.lock().unwrap().song_id.is_some()
    }

    pub fn client(app: &App) -> VideoClient {
        VideoClient::with_route(app.sonic.configuration(), Some(app.route.clone()))
    }

    pub fn is_available(app: &App) -> bool {
        app.sonic.status().is_some()
    }

    pub async fn find(&self, app: &App, song: &Song, warm: bool) -> Lookup {
        {
            let mut inner = self.inner.lock().unwrap();
            if let Some(known) = inner.lookups.get(&song.id)
                && !matches!(known, Lookup::Looking | Lookup::Failed)
            {
                return known.clone();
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

    pub async fn search(&self, app: &App, query: &str) -> Option<Vec<Video>> {
        if !Self::is_available(app) {
            return None;
        }
        Self::client(app).search(query, 15).await.ok()
    }
}
