//! Everything the UI talks to for playback. (Swift: `PlaybackController`.)
//!
//! Owns the queue, the play tracker and persistence, and makes the decisions about sound --
//! which chain a track gets, whether a transition fades. It does **not** produce the sound:
//! that is the player's `QueueOutput`, which executes those decisions.
//!
//! Runs on the engine's one thread, as the Swift one ran on the main actor: every command,
//! player event, timer and finished background question is handled there in turn, so
//! nothing here needs a lock. Work that waits (Autoplay fetching songs, asking whether the
//! server answers) runs on a worker and comes back as a job.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_player::output::{AudioOutput, PlayerEvent};
use serde::Serialize;

use crate::context::{AppContext, Network};
use crate::dates::Date;
use crate::models::RepeatMode;
use crate::play_tracker::{PlayTracker, Report};
use crate::queue::{PlaybackQueue, QueueSnapshot};
use crate::queue_store::PlaybackQueueStore;
use crate::remote::{Action, RemoteCommand};
use crate::resume::ResumeStore;
use crate::skip;
use crate::stations::Station;

mod elsewhere;
mod policy;
mod queueing;
mod transitions;
mod transport;
pub use policy::{PlaybackPolicy, needs_transcode};

/// A shuffle's order for the tracks to come: positions in, positions out.
type Ordering = dyn Fn(&[usize], &[Song]) -> Vec<usize>;

/// Something to run on the engine thread with the controller in hand.
pub type Job = Box<dyn FnOnce(&mut PlaybackController) + Send>;

/// Set when playback started somewhere other than the beginning because a resume position
/// was known: the "Resumed from 42:10 - Start over" strip.
#[derive(Debug, Clone, PartialEq)]
pub struct ResumeNotice {
    pub song_id: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TroubleStep {
    /// Asked for once more.
    Retrying,
    /// Gone past, on to the next song.
    Skipped,
    /// Too many in a row: stopped, rather than working through the queue.
    Stopped,
}

/// A song that would not play though the server answered, and what was done about it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayTrouble {
    #[serde(rename = "songID")]
    pub song_id: String,
    pub title: String,
    pub step: TroubleStep,
}

impl PlayTrouble {
    /// What the player's strip says; `None` when it is not for the song playing now.
    pub fn line(&self, current: Option<&str>) -> Option<String> {
        match self.step {
            TroubleStep::Retrying => (Some(self.song_id.as_str()) == current)
                .then(|| "Couldn't play this song, trying again\u{2026}".to_string()),
            TroubleStep::Skipped => Some(format!("Skipped \u{201c}{}\u{201d}: it wouldn't play", self.title)),
            TroubleStep::Stopped => Some(format!("Couldn't play the last {UNPLAYABLE_LIMIT} songs")),
        }
    }
}

pub const UNPLAYABLE_LIMIT: usize = 3;
/// How long a track may take to open before it is asked for again.
const OPEN_PATIENCE: Duration = Duration::from_secs(12);
/// Seconds before each retry of a track the server did not answer for: a blip is ridden out
/// in a few minutes; an outage is left paused rather than resumed an hour later.
const RETRY_DELAYS: [f64; 5] = [5.0, 15.0, 30.0, 60.0, 120.0];
/// Current + 2 upcoming: preloading the next is what makes the boundary gapless; a
/// 292-track playlist inserted whole would be a connection stampede.
const WINDOW_SIZE: usize = 3;
pub const SPEED_RANGE: (f32, f32) = (0.5, 2.0);

/// A press of a playback control, until what it asked for is heard: logged for every one.
struct Press {
    what: String,
    at: Instant,
    steps: Vec<String>,
    told_to_play: Option<f64>,
}

/// Another device this one is playing to: commands go to it.
pub trait RemoteLink: Send {
    fn send(&self, command: RemoteCommand);
}

/// A music video playing in the track's place.
pub trait VideoStandIn: Send {
    fn play(&mut self);
    fn pause(&mut self);
    fn seek(&mut self, seconds: f64);
}

/// What stands in while a new song's video is being found: nothing plays, so the track is
/// never heard ahead of its video. The video service replaces it with the video, or ends it
/// and the track plays.
struct WaitingForVideo;

impl VideoStandIn for WaitingForVideo {
    fn play(&mut self) {}
    fn pause(&mut self) {}
    fn seek(&mut self, _seconds: f64) {}
}

/// How long a new song waits for its video before its track plays anyway.
const VIDEO_PATIENCE: Duration = Duration::from_secs(20);

struct Timer {
    at: Instant,
    key: &'static str,
    job: Job,
}

pub struct PlaybackController {
    // MARK: Observable state
    queue: PlaybackQueue,
    pub is_playing: bool,
    pub is_buffering: bool,
    elapsed: f64,
    elapsed_changed_at: Instant,
    pub resume_notice: Option<ResumeNotice>,
    pub unreachable_song_id: Option<String>,
    play_trouble: Option<PlayTrouble>,
    pub duration: f64,
    pub current_song: Option<Song>,
    pub has_queue: bool,
    pub can_add_to_up_next: bool,
    pub speed: f32,
    pub play_generation: u64,
    /// Bumped with every change of the queue, for what shows it.
    pub queue_version: u64,
    pub last_saved_at: Option<Date>,
    /// Set while two songs are being compared: moving between them is listening, not a
    /// verdict on either, so no skip counts.
    pub is_comparing: bool,
    /// The ring the mixer copies what it plays into, kept here too so the terminal's
    /// spectrum can read it while the window's visualiser does.
    spectrum_sink: Option<std::sync::Arc<std::sync::Mutex<music_player::sample_buffer::SampleBuffer>>>,
    shows_followed_playing: bool,
    is_following_move: bool,
    pub remote: Option<Box<dyn RemoteLink>>,
    pub video: Option<Box<dyn VideoStandIn>>,
    pub video_song: Option<Song>,
    /// `video` is the stand-in waiting for the song's video, not a video.
    video_waiting: bool,
    /// Cleared while the video service hands the track back, so that play is the track's.
    video_may_take_over: bool,

    // MARK: Dependencies
    output: Box<dyn AudioOutput>,
    app: Arc<dyn AppContext>,
    policy: Arc<PlaybackPolicy>,
    store: PlaybackQueueStore,
    tracker: PlayTracker,
    pub resume: ResumeStore,
    jobs: Sender<Job>,
    timers: Vec<Timer>,

    // MARK: Private state
    autoplay_requested: bool,
    /// The song just put on, while it is coming over the network and has yet to make a
    /// sound: until it does, the cache fetches nothing.
    opening_song_id: Option<String>,
    retry_attempt: usize,
    retrying: bool,
    last_move_by_hand: Option<Instant>,
    reopened: Option<(String, usize)>,
    retried_open: Option<String>,
    unplayable_in_a_row: usize,
    failed_ahead: HashSet<String>,
    unannounced_song_id: Option<String>,
    buffering_since: Option<Instant>,
    buffering_song: Option<(String, String, f64)>,
    press: Option<Press>,
    last_position_save: Option<Instant>,
    mid_track_retries: Vec<Instant>,
    last_network: Option<Network>,
    left_wifi_list_id: Option<String>,
    last_media_reset: Option<Instant>,
}

pub const LEAVING_WIFI_AHEAD: usize = 40;

impl PlaybackController {
    pub fn new(
        output: Box<dyn AudioOutput>,
        app: Arc<dyn AppContext>,
        policy: Arc<PlaybackPolicy>,
        store: PlaybackQueueStore,
        jobs: Sender<Job>,
    ) -> Self {
        PlaybackController {
            queue: PlaybackQueue::default(),
            is_playing: false,
            is_buffering: false,
            elapsed: 0.0,
            elapsed_changed_at: Instant::now(),
            resume_notice: None,
            unreachable_song_id: None,
            play_trouble: None,
            duration: 0.0,
            current_song: None,
            has_queue: false,
            can_add_to_up_next: false,
            speed: 1.0,
            play_generation: 0,
            queue_version: 0,
            last_saved_at: None,
            is_comparing: false,
            spectrum_sink: None,
            shows_followed_playing: false,
            is_following_move: false,
            remote: None,
            video: None,
            video_song: None,
            video_waiting: false,
            video_may_take_over: true,
            output,
            app,
            policy,
            store,
            tracker: PlayTracker::new(),
            resume: ResumeStore::new(),
            jobs,
            timers: Vec::new(),
            autoplay_requested: false,
            opening_song_id: None,
            retry_attempt: 0,
            retrying: false,
            last_move_by_hand: None,
            reopened: None,
            retried_open: None,
            unplayable_in_a_row: 0,
            failed_ahead: HashSet::new(),
            unannounced_song_id: None,
            buffering_since: None,
            buffering_song: None,
            press: None,
            last_position_save: None,
            mid_track_retries: Vec::new(),
            last_network: None,
            left_wifi_list_id: None,
            last_media_reset: None,
        }
    }

    // MARK: - Reading

    pub fn queue(&self) -> &PlaybackQueue {
        &self.queue
    }

    pub fn elapsed(&self) -> f64 {
        self.elapsed
    }

    /// Seconds into the track at this moment, not at the last tick: carried on from the last
    /// tick at the playing speed, never further than one tick could have been missed by.
    pub fn elapsed_now(&self) -> f64 {
        if !((self.is_playing && !self.is_buffering) || self.shows_followed_playing) {
            return self.elapsed;
        }
        let since = self.elapsed_changed_at.elapsed().as_secs_f64().clamp(0.0, 0.5);
        self.elapsed + since * self.speed as f64
    }

    pub fn play_trouble(&self) -> Option<&PlayTrouble> {
        self.play_trouble.as_ref()
    }

    pub fn dismiss_trouble(&mut self, trouble: &PlayTrouble) {
        if self.play_trouble.as_ref() == Some(trouble) {
            self.play_trouble = None;
        }
    }

    /// Whether what is playing comes over the network right now.
    pub fn is_streaming(&self) -> bool {
        self.is_playing && matches!(self.current_delivery(), Some(crate::context::Delivery::Stream(..)))
    }

    /// Where the current song's bytes were found when the player asked.
    pub fn current_delivery(&self) -> Option<crate::context::Delivery> {
        self.current_song.as_ref().and_then(|s| self.policy.delivery_of(&s.id))
    }

    pub fn is_time_moving(&self) -> bool {
        (self.is_playing && !self.is_buffering) || self.shows_followed_playing
    }

    pub fn can_go_next(&self) -> bool {
        self.queue.has_up_next() || self.remote.is_some() || self.autoplay_active()
    }

    /// Autoplay applies to the queue as it stands: switched on, repeat off, a short queue,
    /// nothing that extends itself, and not while another device is played to.
    pub fn autoplay_active(&self) -> bool {
        self.remote.is_none()
            && crate::autoplay::rules::is_active(
                self.queue.repeat_mode,
                self.queue.up_next_count(),
                self.is_self_extending(),
            )
            && self.app.autoplay_enabled()
    }

    pub fn output(&self) -> &dyn AudioOutput {
        self.output.as_ref()
    }

    /// The ring the mixer copies what it plays into, for the visualiser; `None` to stop.
    pub fn set_spectrum_sink(
        &mut self,
        sink: Option<std::sync::Arc<std::sync::Mutex<music_player::sample_buffer::SampleBuffer>>>,
    ) {
        self.spectrum_sink = sink.clone();
        self.output.set_spectrum_sink(sink);
    }

    /// The ring as it stands, for the terminal's spectrum; `None` when nothing plays.
    pub fn spectrum(&self) -> Option<std::sync::Arc<std::sync::Mutex<music_player::sample_buffer::SampleBuffer>>> {
        self.spectrum_sink.clone()
    }

    // MARK: - Engine loop

    /// The soonest timer, for the loop to sleep until.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.timers.iter().map(|t| t.at).min()
    }

    /// Runs every timer that is due.
    pub fn run_due_timers(&mut self) {
        let now = Instant::now();
        let mut due = Vec::new();
        let mut i = 0;
        while i < self.timers.len() {
            if self.timers[i].at <= now {
                due.push(self.timers.remove(i));
            } else {
                i += 1;
            }
        }
        due.sort_by_key(|t| t.at);
        for timer in due {
            (timer.job)(self);
        }
    }

    fn schedule(&mut self, after: Duration, key: &'static str, job: Job) {
        self.cancel_timer(key);
        self.timers.push(Timer {
            at: Instant::now() + after,
            key,
            job,
        });
    }

    fn cancel_timer(&mut self, key: &'static str) {
        self.timers.retain(|t| t.key != key);
    }

    fn has_timer(&self, key: &'static str) -> bool {
        self.timers.iter().any(|t| t.key == key)
    }

    /// Runs `work` on a worker thread and `then` back here with its answer.
    fn ask<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
        then: impl FnOnce(&mut PlaybackController, R) + Send + 'static,
    ) {
        let jobs = self.jobs.clone();
        let _ = std::thread::Builder::new()
            .name("engine question".into())
            .spawn(move || {
                let answer = work();
                let _ = jobs.send(Box::new(move |controller: &mut PlaybackController| {
                    then(controller, answer)
                }));
            });
    }

    /// What the player said: called by the loop for each event.
    pub fn handle(&mut self, event: PlayerEvent) {
        match event {
            PlayerEvent::Advanced(id) => self.handle_advanced(id),
            PlayerEvent::Unreachable(id) => self.handle_unreachable(&id),
            PlayerEvent::FailedMidTrack(id, at) => self.handle_failed_mid_track(&id, at),
            PlayerEvent::CouldNotOpen(id, moved_on) => self.handle_could_not_open(&id, moved_on, false),
            PlayerEvent::Tick(elapsed, moving) => self.tick(elapsed, moving),
            PlayerEvent::MediaServicesReset => self.media_services_were_reset(false),
        }
    }

    // MARK: - The log

    fn log(&self, area: &str, line: &str) {
        self.app.log(area, line);
    }

    /// Every command in the log, from the screen, the lock screen, a remote or a shortcut.
    fn log_command(&self, what: &str) {
        let remote = if self.remote.is_some() {
            " (to the device being controlled)"
        } else {
            ""
        };
        self.log("controls", &format!("{what}{remote}"));
    }

    fn pressed(&mut self, what: &str) {
        self.press = Some(Press {
            what: what.to_string(),
            at: Instant::now(),
            steps: Vec::new(),
            told_to_play: None,
        });
    }

    /// Something the press waited on, by whoever did the waiting: the handoff, say.
    pub fn note_press_step(&mut self, step: &str) {
        if let Some(press) = self.press.as_mut() {
            press.steps.push(step.to_string());
        }
    }

    fn press_heard(&mut self) {
        let Some(press) = self.press.take() else {
            return;
        };
        let took = press.at.elapsed().as_secs_f64();
        let mut parts = Vec::new();
        if let Some(song) = &self.current_song {
            parts.push(format!("\u{201c}{}\u{201d} ({})", song.title, song.id));
            if let Some(source) = self.policy.source_of(&song.id) {
                parts.push(source);
            }
        }
        parts.push(if self.output.reused_waiting() {
            "already loaded".into()
        } else {
            "loaded anew".into()
        });
        if let Some(told) = press.told_to_play {
            parts.push(format!("told to play at {told:.2}s"));
        }
        parts.extend(press.steps);
        if took >= 1.0
            && let Some(report) = self.output.start_report()
        {
            parts.push(report);
        }
        self.log(
            "latency",
            &format!("{} \u{2192} sound in {took:.2}s: {}", press.what, parts.join(", ")),
        );
    }

    fn announce(&mut self, song: &Song) {
        if self.remote.is_some() {
            return;
        }
        match self.policy.source_of(&song.id) {
            Some(source) => self.log_start(song, &source),
            None => self.unannounced_song_id = Some(song.id.clone()),
        }
    }

    fn log_start(&mut self, song: &Song, source: &str) {
        self.unannounced_song_id = None;
        self.log(
            "playback",
            &format!("\u{201c}{}\u{201d} ({}) from {source}", song.title, song.id),
        );
    }

    fn buffering_changed(&mut self) {
        if self.is_buffering {
            self.buffering_since = Some(Instant::now());
            self.buffering_song = self
                .current_song
                .as_ref()
                .map(|s| (s.id.clone(), s.title.clone(), self.elapsed));
            return;
        }
        let Some(since) = self.buffering_since.take() else {
            return;
        };
        let waited = since.elapsed().as_secs_f64();
        let Some((id, title, at)) = self.buffering_song.take() else {
            return;
        };
        if waited <= 2.0 {
            return;
        }
        let mut line = format!(
            "\u{201c}{title}\u{201d} ({id}) waited {waited:.1} s for data at {}",
            clock(at)
        );
        if self.current_song.as_ref().map(|s| &s.id) != Some(&id) {
            line.push_str(", until another track was picked");
        }
        self.log("playback", &line);
    }
}

/// m:ss, as the log writes times into a track.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
