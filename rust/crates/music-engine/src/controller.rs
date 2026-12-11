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

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::models::Song;
use music_player::dsp::DspChain;
use music_player::output::{AudioOutput, Fade, PlayerEvent, Policy};
use music_player::track::MediaLocation;
use serde::Serialize;

use crate::context::{AppContext, Network, Variant};
use crate::dates::Date;
use crate::models::RepeatMode;
use crate::play_tracker::{PlayTracker, Report};
use crate::queue::{PlaybackQueue, QueueSnapshot};
use crate::queue_store::PlaybackQueueStore;
use crate::remote::{Action, RemoteCommand};
use crate::resume::ResumeStore;
use crate::skip;
use crate::stations::Station;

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

/// The answers the player asks for, from any thread: where a song's bytes are, its chain,
/// and how a transition should sound. Shared with the controller, which reads `sources` for
/// the log.
pub struct PlaybackPolicy {
    app: Arc<dyn AppContext>,
    /// Where each track was found when the output asked, for the log.
    sources: Mutex<HashMap<String, String>>,
    /// The last pair whose fade was logged: once a pair is enough unless the answer changes.
    last_fade_note: Mutex<String>,
}

impl PlaybackPolicy {
    pub fn new(app: Arc<dyn AppContext>) -> Arc<Self> {
        Arc::new(PlaybackPolicy {
            app,
            sources: Mutex::new(HashMap::new()),
            last_fade_note: Mutex::new(String::new()),
        })
    }

    pub fn source_of(&self, song_id: &str) -> Option<String> {
        self.sources.lock().unwrap().get(song_id).cloned()
    }

    fn located(&self, song: &Song, from: String, location: MediaLocation) -> MediaLocation {
        let mut sources = self.sources.lock().unwrap();
        if sources.len() > 100 {
            sources.clear();
        }
        sources.insert(song.id.clone(), from);
        location
    }

    fn note_fade(&self, from: &Song, to: &Song, what: &str) {
        let note = format!("{}>{}: {what}", from.id, to.id);
        let mut last = self.last_fade_note.lock().unwrap();
        if *last == note {
            return;
        }
        *last = note;
        self.app.log(
            "fades",
            &format!(
                "\u{201c}{}\u{201d} into \u{201c}{}\u{201d}: {what}",
                from.title, to.title
            ),
        );
    }

    /// Whether `locate` plays a song from its stored file rather than a server conversion.
    fn plays_stored_file(&self, song: &Song) -> bool {
        let app = &self.app;
        if needs_transcode(song.suffix.as_deref()) {
            return false;
        }
        let network = app.network();
        if app.download_path(song).is_some() && app.uses_download(network) {
            return app.download_is_original(&song.id);
        }
        let variant = app.variant(song, network);
        if network == Network::Offline || app.cached_file(&song.id, variant).is_some() {
            return app.cached_file(&song.id, Variant::Original).is_some();
        }
        variant == Variant::Original
    }
}

impl Policy for PlaybackPolicy {
    /// Where a song's bytes are, in Plexamp's order: a download (if the setting prefers it on
    /// this network), then a cached copy at least as good as this network asks for, then
    /// another device's download if the server is out of reach, then the stream.
    fn locate(&self, song: &Song) -> Option<MediaLocation> {
        let app = &self.app;
        let network = app.network();
        let download = app.download_path(song);
        if let Some(path) = &download
            && app.uses_download(network)
        {
            return Some(self.located(
                song,
                "the download".into(),
                MediaLocation {
                    url: path.clone(),
                    mime_type: None,
                    is_local: true,
                },
            ));
        }
        let variant = app.variant(song, network);
        if let Some(cached) = app.cached_file(&song.id, variant) {
            return Some(self.located(
                song,
                "the cache".into(),
                MediaLocation {
                    url: cached,
                    mime_type: None,
                    is_local: true,
                },
            ));
        }
        if network != Network::Offline
            && app.is_server_silent()
            && download.is_none()
            && let Some(peer) = app.peer_url(song)
        {
            let mime = song.content_type.clone().or_else(|| mime_type(song.suffix.as_deref()));
            return Some(self.located(
                song,
                "a download on another device".into(),
                MediaLocation {
                    url: peer,
                    mime_type: mime,
                    is_local: false,
                },
            ));
        }
        if network == Network::Offline
            && let Some(local) = download.or_else(|| app.any_cached_file(&song.id))
        {
            return Some(self.located(
                song,
                "a copy kept for offline".into(),
                MediaLocation {
                    url: local,
                    mime_type: None,
                    is_local: true,
                },
            ));
        }
        let url = app.stream_url(song, variant)?;
        let mime = if variant == Variant::Original {
            song.content_type.clone().or_else(|| mime_type(song.suffix.as_deref()))
        } else {
            Some("audio/mpeg".into())
        };
        Some(self.located(
            song,
            format!("a stream, {}, on {network}", variant.label()),
            MediaLocation {
                url,
                mime_type: mime,
                is_local: false,
            },
        ))
    }

    fn make_chain(&self, song: &Song) -> Option<DspChain> {
        self.app.make_chain(song)
    }

    /// Sweet Fades' rule, then a beat-matched start for the fade when the setting is on and
    /// both tracks play from their stored files (the beats were measured on those).
    fn transition(&self, from: &Song, to: &Song) -> Option<Fade> {
        let overlap = self.app.transition_overlap(from, to)?;
        let mut fade = Fade { overlap, beats: None };
        if !self.app.beat_matched_fades() {
            return Some(fade);
        }
        if !self.plays_stored_file(from) || !self.plays_stored_file(to) {
            self.note_fade(
                from,
                to,
                "plain fade: one of them plays from a converted copy, whose beats can be off",
            );
            return Some(fade);
        }
        match self.app.beat_match(from, to, overlap) {
            Ok(plan) => {
                let bpm = 60.0 * plan.beats as f64 / plan.overlap().max(0.001);
                self.note_fade(
                    from,
                    to,
                    &format!(
                        "beat-matched: {} beats ({:.1} s, about {:.0} BPM), the incoming one at {:.1}% speed",
                        plan.beats,
                        plan.overlap(),
                        bpm,
                        plan.rate * 100.0
                    ),
                );
                fade.beats = Some(plan);
            }
            Err(refusal) => self.note_fade(from, to, &format!("plain fade: {refusal}")),
        }
        Some(fade)
    }
}

pub fn needs_transcode(suffix: Option<&str>) -> bool {
    music_core::streaming::StreamingPolicy::needs_transcode(suffix)
}

fn mime_type(suffix: Option<&str>) -> Option<String> {
    Some(
        match suffix?.to_ascii_lowercase().as_str() {
            "flac" => "audio/flac",
            "mp3" => "audio/mpeg",
            "m4a" | "aac" | "mp4" => "audio/mp4",
            "wav" => "audio/wav",
            "aiff" | "aif" => "audio/aiff",
            _ => return None,
        }
        .to_string(),
    )
}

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
        self.is_playing
            && self
                .current_song
                .as_ref()
                .and_then(|s| self.policy.source_of(&s.id))
                .is_some_and(|source| source.starts_with("a stream"))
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

    // MARK: - Queue bookkeeping

    fn set_queue(&mut self, queue: PlaybackQueue) {
        self.queue = queue;
        self.queue_did_change();
    }

    fn queue_did_change(&mut self) {
        self.queue_version += 1;
        let current = self.queue.current().cloned();
        let song_changed = current.as_ref().map(|s| &s.id) != self.current_song.as_ref().map(|s| &s.id);
        if let Some(c) = &current
            && song_changed
            && !self.is_following_move
        {
            self.announce(c);
        }
        if current != self.current_song {
            self.current_song = current;
        }
        // Before the output is rebuilt for it, so the new track is never heard before its
        // own video takes over.
        if song_changed && self.remote.is_none() && !self.is_following_move {
            self.follow_video();
        }
        self.has_queue = !self.queue.is_empty();
        self.can_add_to_up_next = self.queue.can_add_to_up_next();
    }

    /// The song changed: with Video chosen it waits silent for its video; otherwise a video
    /// that stood in for the last song lets go, and this track plays itself. A video being
    /// watched by itself ends: what was put on wins. (Swift: `VideoService.trackChanged`.)
    fn follow_video(&mut self) {
        let current = self.queue.current().cloned();
        if self.video_song.is_some() {
            self.video = None;
            self.video_song = None;
            self.video_waiting = false;
        }
        if current.is_some() && self.app.video_mode() {
            self.hold_for_video();
        } else if self.video.is_some() {
            self.video = None;
            self.video_waiting = false;
            self.cancel_timer("video-wait");
        }
        // Told once this press or step is done, so whether it plays is its answer.
        let id = current.map(|s| s.id);
        let _ = self.jobs.send(Box::new(move |c: &mut PlaybackController| {
            let now = c.queue.current().cloned();
            if now.as_ref().map(|s| &s.id) != id.as_ref() {
                return;
            }
            c.app.video_follow(now, 0.0, c.is_playing, true);
        }));
    }

    /// Nothing heard until the video service says: its video, or the track after all.
    fn hold_for_video(&mut self) {
        if self.video.is_some() {
            return;
        }
        self.cancel_timer("retry");
        if self.is_playing {
            self.output.pause();
        }
        self.tracker.interrupted(self.elapsed);
        self.video = Some(Box::new(WaitingForVideo));
        self.video_waiting = true;
        self.schedule(
            VIDEO_PATIENCE,
            "video-wait",
            Box::new(|c: &mut PlaybackController| c.video_wait_over()),
        );
    }

    /// No answer from the video service in time: the track plays.
    fn video_wait_over(&mut self) {
        if !self.video_waiting {
            return;
        }
        self.log("video", "no video came in time: playing the track");
        self.video = None;
        self.video_waiting = false;
        if self.is_playing {
            self.start_output();
        } else {
            self.publish_now_playing();
        }
    }

    fn current_window(&self) -> Vec<Song> {
        let Some(current) = self.queue.current().cloned() else {
            return Vec::new();
        };
        if self.queue.repeat_mode == RepeatMode::One {
            return vec![current];
        }
        std::iter::once(current)
            .chain(self.queue.upcoming(WINDOW_SIZE - 1))
            .collect()
    }

    // MARK: - Cache ahead

    /// Tells the stream cache what will be needed: the next tracks, as far ahead as the
    /// network's setting allows. The song just put on has the connection to itself until it
    /// is heard.
    fn plan_cache(&self) {
        if self.remote.is_some() {
            return;
        }
        let window = self.current_window();
        let hold = window
            .first()
            .is_some_and(|c| self.opening_song_id.as_deref() == Some(c.id.as_str()) && self.video.is_none());
        let ahead_count = if self.left_wifi_list_id.as_deref() == Some(self.queue.list_id().as_str()) {
            LEAVING_WIFI_AHEAD
        } else {
            0
        };
        let upcoming = if self.queue.repeat_mode == RepeatMode::One {
            Vec::new()
        } else {
            self.queue.upcoming(ahead_count.max(15))
        };
        self.app.plan_cache(&window, &upcoming, hold);
    }

    /// The network changed, so does what to cache and at what quality.
    pub fn network_changed(&mut self) {
        let network = self.app.network();
        if self.last_network == Some(Network::Wifi) && network == Network::Cellular {
            self.left_wifi_list_id = Some(self.queue.list_id());
        }
        self.last_network = Some(network);
        self.plan_cache();
        if self.retrying && network != Network::Offline {
            self.play(false);
        }
    }

    pub fn streaming_settings_changed(&self) {
        self.plan_cache();
    }

    /// Sweet Fades or Beat-Matched Fades was switched: every planned transition re-asked.
    pub fn transition_settings_changed(&mut self) {
        if self.remote.is_none() {
            self.output.refresh_transitions();
        }
    }

    /// A cached file landed: it replaces the stream for any item that has not started.
    pub fn source_changed(&mut self, song_id: &str) {
        self.output.source_changed(song_id);
    }

    /// A track was measured (or its beats arrived): transitions near it re-asked.
    pub fn measured(&mut self, song_id: &str) {
        if self.current_window().iter().any(|s| s.id == song_id) {
            self.output.refresh_transitions();
        }
    }

    // MARK: - Starting playback

    /// Another device's queue, loaded here paused at `position_seconds` into the track at
    /// `index`. Not `uploading` when it came from that device or the server.
    pub fn adopt(
        &mut self,
        songs: Vec<Song>,
        index: usize,
        position_seconds: f64,
        source: &str,
        station: Option<Station>,
        uploading: bool,
    ) {
        if songs.is_empty() {
            return;
        }
        self.play_generation += 1;
        let index = if index < songs.len() { index } else { 0 };
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::PlaySongs);
            command.songs = Some(songs);
            command.index = Some(index);
            command.seconds = Some(position_seconds);
            command.source = Some(source.to_string());
            command.station = station;
            command.paused = Some(true);
            remote.send(command);
            return;
        }
        let repeat = self.queue.repeat_mode;
        self.set_queue(PlaybackQueue::make(songs, index, false, source, repeat, station, None));
        self.app.queue_replaced();
        self.rebuild_output(false, position_seconds);
        self.persist_now(uploading);
    }

    /// `start_at` is seconds into the first track: for "play from this lyric", and resuming.
    pub fn play_songs(
        &mut self,
        songs: Vec<Song>,
        index: usize,
        source: &str,
        shuffled: bool,
        start_at: f64,
        station: Option<Station>,
    ) {
        let mut line = format!("play {} songs from {source}, from number {}", songs.len(), index + 1);
        if shuffled {
            line.push_str(", shuffled");
        }
        if start_at > 0.0 {
            line.push_str(&format!(", at {}", clock(start_at)));
        }
        self.log_command(&line);
        if songs.is_empty() {
            return;
        }
        // One copy of each recording, whatever list this came from.
        let (songs, index) = PlaybackQueue::one_copy_each(&songs, index);
        self.play_generation += 1;
        self.last_move_by_hand = Some(Instant::now());
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::PlaySongs);
            command.songs = Some(songs.clone());
            command.index = Some(index);
            command.source = Some(source.to_string());
            command.shuffled = Some(shuffled);
            command.seconds = Some(start_at);
            remote.send(command);
            self.app.record_start(&songs, source, station.as_ref());
            self.show_player_if_asked();
            return;
        }
        self.pressed("tap");
        let repeat = self.queue.repeat_mode;
        let ordering = self.app.shuffle_ordering();
        let ordering_ref: Option<&Ordering> = ordering.as_ref().map(|f| f.as_ref() as &Ordering);
        let queue = PlaybackQueue::make(
            songs.clone(),
            index,
            shuffled,
            source,
            repeat,
            station.clone(),
            ordering_ref,
        );
        self.set_queue(queue);
        if shuffled {
            self.smoothen();
        }
        self.app.queue_replaced();
        self.app.record_start(&songs, source, station.as_ref());
        self.clear_trouble();
        // A saved position only applies when the caller did not ask for one.
        let mut start = start_at;
        let resume = if start_at == 0.0 {
            self.queue
                .current()
                .and_then(|c| self.resume.resume_point(c).map(|p| (c.id.clone(), p)))
        } else {
            None
        };
        if let Some((id, point)) = resume {
            start = point;
            self.resume_notice = Some(ResumeNotice {
                song_id: id,
                seconds: point,
            });
        } else {
            self.resume_notice = None;
        }
        self.rebuild_output(true, start);
        self.show_player_if_asked();
    }

    fn show_player_if_asked(&self) {
        if self.app.opens_player_on_play() {
            self.app.show_player();
        }
    }

    /// Discards the resume position and starts the current track again.
    pub fn start_over(&mut self) {
        self.log_command("start over");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::StartOver));
            return;
        }
        if let Some(song) = self.queue.current().cloned()
            && let Some(write) = self.resume.clear(&song.id)
        {
            self.app.bookmark(write);
        }
        self.resume_notice = None;
        self.seek(0.0);
    }

    fn songs_command(&self, action: Action, songs: &[Song]) -> RemoteCommand {
        let mut command = RemoteCommand::new(action);
        command.songs = Some(songs.to_vec());
        command
    }

    pub fn play_next(&mut self, songs: Vec<Song>) {
        self.log_command(&format!("play next: {} songs", songs.len()));
        if songs.is_empty() {
            return;
        }
        let command = self.songs_command(Action::PlayNext, &songs);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        if self.queue.is_empty() {
            self.play_songs(songs, 0, "Queue", false, 0.0, None);
            return;
        }
        self.queue.insert_next(songs);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Plexamp's Add to Queue: the very end.
    pub fn append(&mut self, songs: Vec<Song>) {
        self.log_command(&format!("add to the queue: {} songs", songs.len()));
        if songs.is_empty() {
            return;
        }
        let command = self.songs_command(Action::Append, &songs);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        if self.queue.is_empty() {
            self.play_songs(songs, 0, "Queue", false, 0.0, None);
            return;
        }
        self.queue.append(songs);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Plexamp's Add to Up Next: after whatever was added last.
    pub fn add_to_up_next(&mut self, songs: Vec<Song>) {
        self.log_command(&format!("add to up next: {} songs", songs.len()));
        if songs.is_empty() {
            return;
        }
        let command = self.songs_command(Action::AddToUpNext, &songs);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        if self.queue.is_empty() {
            self.play_songs(songs, 0, "Queue", false, 0.0, None);
            return;
        }
        self.queue.add_to_up_next(songs);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Plexamp's Clear Play Queue: everything but the track playing, which plays on.
    pub fn clear_queue(&mut self) {
        self.log_command("clear the queue");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::ClearQueue));
            return;
        }
        self.queue.clear_all_but_current();
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    // MARK: - Transport

    /// A press of play. `handing_off`, for one made here by a person, first asks the paired
    /// devices whether the music plays on one of them, to carry on from it.
    pub fn play(&mut self, handing_off: bool) {
        self.log_command(if handing_off {
            "play"
        } else {
            "play, without handing off"
        });
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Play));
            return;
        }
        if let Some(video) = self.video.as_mut() {
            video.play();
            return;
        }
        if handing_off && !self.is_playing {
            self.pressed("play");
            if self.app.handoff_claim_play() {
                return;
            }
        }
        if !self.has_queue {
            return;
        }
        // Video left on from last time, or from a song before this one that had none:
        // pressing play plays this song's video.
        if self.video_may_take_over
            && let Some(song) = self.queue.current().cloned()
            && self.app.video_takes_over(&song)
        {
            self.hold_for_video();
            self.is_playing = true;
            self.publish_now_playing();
            self.app.video_follow(Some(song), self.elapsed, true, false);
            return;
        }
        self.cancel_timer("retry");
        self.retrying = false;
        if self
            .play_trouble
            .as_ref()
            .is_some_and(|t| t.step == TroubleStep::Stopped)
        {
            self.clear_trouble();
        }
        // A track that failed to load leaves nothing to resume: pressing play loads it again.
        if !self.output.holds_current() {
            self.reload_current();
        } else if let Some(stuck) = self.output.unopened() {
            let waited = stuck.since.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0);
            if Some(&stuck.song_id) == self.queue.current().map(|s| &s.id) && waited > OPEN_PATIENCE.as_secs_f64() {
                self.note_reopen(waited);
                self.reload_current();
            }
        }
        self.start_output();
    }

    /// Plays whatever the output holds.
    fn start_output(&mut self) {
        if self.video.is_some() {
            self.is_playing = true;
            self.publish_now_playing();
            return;
        }
        self.output.play();
        if let Some(press) = self.press.as_mut()
            && press.told_to_play.is_none()
        {
            press.told_to_play = Some(press.at.elapsed().as_secs_f64());
        }
        self.is_playing = true;
        self.publish_now_playing();
        self.persist();
        self.watch_opening();
    }

    /// A track that has not opened a while after it was asked for is asked for again, twice
    /// at most: its request can die without the item ever failing.
    fn watch_opening(&mut self) {
        self.cancel_timer("open-watch");
        if self.output.unopened().is_none() {
            return;
        }
        self.schedule(
            OPEN_PATIENCE,
            "open-watch",
            Box::new(|c: &mut PlaybackController| {
                if !c.is_playing || c.remote.is_some() {
                    return;
                }
                let (Some(stuck), Some(current)) = (c.output.unopened(), c.queue.current().cloned()) else {
                    return;
                };
                if stuck.song_id != current.id {
                    return;
                }
                let tries = match &c.reopened {
                    Some((id, n)) if *id == current.id => *n,
                    _ => 0,
                };
                if tries >= 2 {
                    c.handle_could_not_open(&current.id, false, true);
                    return;
                }
                let waited = stuck.since.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0);
                c.note_reopen(waited);
                c.reload_current();
                c.start_output();
            }),
        );
    }

    fn note_reopen(&mut self, waited: f64) {
        let Some(song) = self.queue.current().cloned() else {
            return;
        };
        let tries = match &self.reopened {
            Some((id, n)) if *id == song.id => *n,
            _ => 0,
        };
        self.reopened = Some((song.id.clone(), tries + 1));
        self.log(
            "playback",
            &format!(
                "\u{201c}{}\u{201d} ({}) had not opened after {waited:.1} s: asking for it again",
                song.title, song.id
            ),
        );
    }

    pub fn pause(&mut self) {
        self.log_command("pause");
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Pause));
            return;
        }
        if let Some(video) = self.video.as_mut() {
            video.pause();
            return;
        }
        if let Some(press) = self.press.take() {
            self.log(
                "latency",
                &format!(
                    "{}: paused after {:.2}s, before it was heard",
                    press.what,
                    press.at.elapsed().as_secs_f64()
                ),
            );
        }
        self.cancel_timer("retry");
        self.retrying = false;
        self.output.pause();
        self.is_playing = false;
        if self.opening_song_id.take().is_some() {
            self.plan_cache();
        }
        self.tracker.interrupted(self.elapsed);
        // Pausing is when someone walks away: what a resume position is for.
        if let Some(write) = self.resume.note(self.queue.current(), self.elapsed) {
            self.app.bookmark(write);
        }
        self.publish_now_playing();
        self.persist();
        self.app.push_queue_now(&self.queue, self.elapsed);
    }

    /// The queue as it is now, which waited while the server said nothing (Swift's
    /// `catchUp`): it answers again, so the place goes up once.
    pub fn catch_up(&mut self) {
        self.app.push_queue_now(&self.queue, self.elapsed);
    }

    /// Another device has taken the music over: pause here, and leave the server's queue to it.
    pub fn release(&mut self, device: Option<&str>) {
        self.log_command(&format!("let go of the music, to {}", device.unwrap_or("nobody")));
        if self.remote.is_some() {
            return;
        }
        self.app.hold_uploads(30.0);
        if self.is_playing {
            self.pause();
        }
        self.log(
            "handoff",
            &format!(
                "handed over to {} at {}",
                device.unwrap_or("another device"),
                clock(self.elapsed)
            ),
        );
    }

    /// Following another device on to another place in the queue both hold: shown there,
    /// paused. The track is fetched only if play is pressed.
    pub fn follow(&mut self, index: usize, seconds: f64) {
        if self.remote.is_some() || self.video.is_some() || self.is_playing || index >= self.queue.order.len() {
            return;
        }
        self.output.stop();
        self.is_following_move = true;
        self.queue.position = index;
        self.queue_did_change();
        self.is_following_move = false;
        self.duration = self.queue.current().and_then(|s| s.duration).unwrap_or(0) as f64;
        self.set_elapsed(seconds.max(0.0));
        self.publish_now_playing();
    }

    pub fn show_followed(&mut self, seconds: f64, playing: bool) {
        if self.remote.is_some() || self.video.is_some() || self.is_playing {
            self.shows_followed_playing = false;
            return;
        }
        self.shows_followed_playing = playing;
        let place = if self.duration > 0.0 {
            seconds.clamp(0.0, self.duration)
        } else {
            seconds.max(0.0)
        };
        if (self.elapsed - place).abs() >= 0.05 {
            self.set_elapsed(place);
        }
    }

    pub fn end_following(&mut self) {
        self.shows_followed_playing = false;
    }

    /// Nothing playing here, and nothing played to another device or as a video: what the
    /// handoff's watching and asking wait for. (Swift: `Handoff.isIdle`.)
    pub fn is_idle_here(&self) -> bool {
        !self.is_playing && self.remote.is_none() && self.video.is_none()
    }

    pub fn toggle_play_pause(&mut self) {
        if self.is_playing {
            self.pause();
        } else {
            self.play(true);
        }
    }

    /// The sleep timer's fade, then a pause, the volume put back after so the next play is
    /// not silent.
    pub fn fade_out_and_pause(&mut self, over: f64) {
        self.log_command(&format!("fade out and pause over {} s", over as i64));
        if !self.is_playing {
            return;
        }
        if self.remote.is_some() {
            self.pause();
            return;
        }
        self.fade_step(1, 30, over);
    }

    fn fade_step(&mut self, step: u32, steps: u32, over: f64) {
        if !self.is_playing {
            // Paused by hand part way down: the volume goes back up.
            self.output.set_volume(1.0);
            return;
        }
        if step > steps {
            self.pause();
            self.output.set_volume(1.0);
            return;
        }
        self.output.set_volume(1.0 - step as f32 / steps as f32);
        self.schedule(
            Duration::from_secs_f64(over / steps as f64),
            "fade",
            Box::new(move |c: &mut PlaybackController| c.fade_step(step + 1, steps, over)),
        );
    }

    pub fn next(&mut self) {
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Next));
            return;
        }
        if self.is_playing {
            self.pressed("next");
        }
        self.log_skip("skipped", None);
        self.note_skip();
        self.last_move_by_hand = Some(Instant::now());
        if !self.queue.advance() {
            self.continue_into_autoplay();
            return;
        }
        self.queue_did_change();
        let playing = self.is_playing;
        self.rebuild_output(playing, 0.0);
    }

    /// Next on the last track goes on into what Autoplay has lined up, as the end of the
    /// track would. Without Autoplay it pauses, as it always did.
    fn continue_into_autoplay(&mut self) {
        if !self.autoplay_active() {
            self.pause();
            return;
        }
        let generation = self.play_generation;
        let from = self.queue.current().map(|s| s.id.clone());
        let was_playing = self.is_playing;
        let app = self.app.clone();
        self.ask(
            move || app.autoplay_extend(generation),
            move |c, songs| {
                if c.play_generation != generation
                    || c.remote.is_some()
                    || c.queue.current().map(|s| s.id.clone()) != from
                {
                    return;
                }
                if !songs.is_empty() && !c.queue.has_up_next() {
                    c.append(songs);
                }
                if c.queue.advance() {
                    c.queue_did_change();
                    c.rebuild_output(was_playing, 0.0);
                } else {
                    c.pause();
                }
            },
        );
    }

    /// Rewinds first, the way every native player does, and only then goes back.
    pub fn previous(&mut self) {
        if let Some(remote) = &self.remote {
            remote.send(RemoteCommand::new(Action::Previous));
            return;
        }
        if self.elapsed > 3.0 || !self.queue.rewind() {
            self.seek(0.0);
            return;
        }
        self.queue_did_change();
        if self.is_playing {
            self.pressed("previous");
        }
        self.log_skip("went back from", None);
        self.last_move_by_hand = Some(Instant::now());
        let playing = self.is_playing;
        self.rebuild_output(playing, 0.0);
    }

    /// A skip the mixes learn from: by hand, early, and of a track that was playing.
    fn note_skip(&mut self) {
        let Some(song) = self.current_song.clone() else {
            return;
        };
        if self.is_comparing || !self.is_playing || self.is_buffering || !self.output.holds_current() {
            return;
        }
        if !skip::is_early(self.elapsed, self.current_length()) {
            return;
        }
        let since_move = self.last_move_by_hand.map(|t| t.elapsed().as_secs_f64());
        if skip::is_passing_through(since_move, self.elapsed) {
            self.log(
                "skips",
                &format!(
                    "\u{201c}{}\u{201d} ({}) passed over at {}: not counted",
                    song.title,
                    song.id,
                    clock(self.elapsed)
                ),
            );
            return;
        }
        self.app.record_skip(&song, self.elapsed);
    }

    fn current_length(&self) -> f64 {
        if self.elapsed < 3.0
            && let Some(known) = self.current_song.as_ref().and_then(|s| s.duration).filter(|d| *d > 0)
        {
            return known as f64;
        }
        self.duration
    }

    fn log_skip(&self, what: &str, target: Option<&str>) {
        let Some(song) = &self.current_song else {
            return;
        };
        let mut line = format!(
            "{what} \u{201c}{}\u{201d} ({}) at {} of {}",
            song.title,
            song.id,
            clock(self.elapsed),
            clock(self.current_length())
        );
        if let Some(target) = target {
            line.push_str(&format!(", to {target}"));
        }
        self.log("playback", &line);
    }

    pub fn set_speed(&mut self, value: f32) {
        self.log_command(&format!("speed {value}x"));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Speed);
            command.value = Some(value as f64);
            remote.send(command);
            return;
        }
        let stepped = (value.clamp(SPEED_RANGE.0, SPEED_RANGE.1) * 10.0).round() / 10.0;
        self.speed = stepped;
        self.output.set_rate(stepped);
        self.publish_now_playing();
    }

    pub fn skip_by(&mut self, seconds: f64) {
        self.log_command(&format!("skip {} s", seconds as i64));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Skip);
            command.seconds = Some(seconds);
            remote.send(command);
            return;
        }
        let target = self.elapsed + seconds;
        if self.duration > 0.0 && target >= self.duration - 1.0 {
            self.next();
            return;
        }
        self.seek(target.max(0.0));
    }

    pub fn seek(&mut self, seconds: f64) {
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Seek);
            command.seconds = Some(seconds);
            remote.send(command);
            return;
        }
        if let Some(video) = self.video.as_mut() {
            video.seek(seconds);
            self.set_elapsed(seconds);
            self.tracker.interrupted(seconds);
            self.publish_now_playing();
            return;
        }
        if let Some(song) = self.queue.current() {
            self.log(
                "playback",
                &format!(
                    "\u{201c}{}\u{201d} ({}) moved from {} to {}",
                    song.title,
                    song.id,
                    clock(self.elapsed),
                    clock(seconds)
                ),
            );
        }
        if self.is_playing {
            self.pressed("seek");
        }
        self.output.seek(seconds);
        self.set_elapsed(seconds);
        self.tracker.interrupted(seconds);
        self.publish_now_playing();
    }

    pub fn jump(&mut self, index: usize) {
        self.log_command(&format!("jump to number {} in the queue", index + 1));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Jump);
            command.index = Some(index);
            remote.send(command);
            return;
        }
        self.pressed("jump");
        if index != self.queue.position {
            let target = format!("#{} of {}", index + 1, self.queue.order.len());
            self.log_skip("jumped from", Some(&target));
            self.note_skip();
        }
        self.last_move_by_hand = Some(Instant::now());
        self.queue.jump(index);
        self.queue_did_change();
        self.rebuild_output(true, 0.0);
    }

    pub fn remove_from_queue(&mut self, index: usize) {
        self.log_command(&format!("remove number {} from the queue", index + 1));
        let mut command = RemoteCommand::new(Action::Remove);
        command.index = Some(index);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        let was_current = index == self.queue.position;
        // The last entry, playing: nothing comes after it, so the queue is done. Its position
        // falls back to the entry before, which has already played and must not start again.
        let was_last = index + 1 == self.queue.order.len();
        self.queue.remove_at_order_index(index);
        self.queue_did_change();
        if was_current {
            let playing = self.is_playing && !was_last;
            if was_last {
                self.is_playing = false;
            }
            self.rebuild_output(playing, 0.0);
        } else {
            self.refill_window();
            self.persist();
        }
    }

    pub fn move_in_queue(&mut self, source: usize, destination: usize) {
        self.log_command(&format!(
            "move number {} to {} in the queue",
            source + 1,
            destination + 1
        ));
        let mut command = RemoteCommand::new(Action::Move);
        command.index = Some(source);
        command.to = Some(destination);
        if let Some(remote) = &self.remote {
            remote.send(command);
            return;
        }
        self.app.handoff_forward(&command);
        self.queue.move_in_queue(source, destination);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    pub fn move_to_end(&mut self, index: usize) {
        let end = self.queue.order.len();
        self.move_in_queue(index, end);
    }

    pub fn toggle_shuffle(&mut self) {
        self.log_command(if self.queue.is_shuffled {
            "shuffle off"
        } else {
            "shuffle on"
        });
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Shuffle);
            command.shuffled = Some(!self.queue.is_shuffled);
            remote.send(command);
            return;
        }
        if self.queue.is_shuffled {
            self.queue.unshuffle();
        } else {
            let ordering = self.app.shuffle_ordering();
            let ordering_ref: Option<&Ordering> = ordering.as_ref().map(|f| f.as_ref() as &Ordering);
            self.queue.shuffle(true, ordering_ref);
            self.smoothen();
        }
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Smooth Shuffle's order for what is still to come, from the sonic service, put in
    /// place of the order the shuffle began with once it arrives -- if the queue is still
    /// that shuffle. Offline, or from a service that does not know, the Smart order stays.
    /// (Swift: `PlaybackController.smoothen`.)
    fn smoothen(&mut self) {
        if self.remote.is_some() || !self.app.smooth_shuffle() {
            return;
        }
        let Some(current) = self.queue.current().map(|s| s.id.clone()) else {
            return;
        };
        let upcoming = self.queue.upcoming_shuffled_ids();
        if upcoming.len() < 2 {
            return;
        }
        let list = self.queue.list_id();
        let app = self.app.clone();
        let started = Instant::now();
        let mut ids = vec![current.clone()];
        ids.extend(upcoming.iter().cloned());
        let count = upcoming.len();
        let start = current.clone();
        self.ask(
            move || app.smooth_order(&ids, &start),
            move |c, answer| {
                let Some(answer) = answer.filter(|a| a.first() == Some(&current)) else {
                    c.log("shuffle", "smooth shuffle: no answer from sonic, the Smart order stays");
                    return;
                };
                if !c.reorder_upcoming(&list, &current, &answer[1..]) {
                    c.log("shuffle", "smooth shuffle: the queue changed before sonic answered");
                    return;
                }
                c.log(
                    "shuffle",
                    &format!(
                        "smooth shuffle: {count} songs put in order by sonic in {:.1} s",
                        started.elapsed().as_secs_f64()
                    ),
                );
            },
        );
    }

    pub fn cycle_repeat(&mut self) {
        self.log_command(&format!("repeat, was {:?}", self.queue.repeat_mode));
        if let Some(remote) = &self.remote {
            let mut command = RemoteCommand::new(Action::Repeat);
            command.repeat_mode = Some(self.queue.repeat_mode.next());
            remote.send(command);
            return;
        }
        self.queue.repeat_mode = self.queue.repeat_mode.next();
        self.refill_window();
        self.persist();
    }

    pub fn insert_picks(&mut self, songs: Vec<Song>, after: usize) {
        self.log_command(&format!("add {} picks after number {}", songs.len(), after + 1));
        if songs.is_empty() || self.remote.is_some() {
            return;
        }
        self.queue.insert_picks(songs, after);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    pub fn remove_upcoming(&mut self, ids: &HashSet<String>) {
        self.log_command(&format!("remove {} upcoming songs", ids.len()));
        if ids.is_empty() || self.remote.is_some() {
            return;
        }
        self.queue.remove_upcoming(ids);
        self.queue_did_change();
        self.refill_window();
        self.persist();
    }

    /// Smooth Shuffle's answer from sonic, for the queue as it was when asked.
    pub fn reorder_upcoming(&mut self, list_id: &str, current_id: &str, ids: &[String]) -> bool {
        if self.queue.list_id() != list_id || self.queue.current().map(|s| s.id.as_str()) != Some(current_id) {
            return false;
        }
        if !self.queue.reorder_upcoming(ids) {
            return false;
        }
        self.queue_did_change();
        self.refill_window();
        self.persist();
        true
    }

    /// A mix playing keeps growing, so the queue never runs out mid-listen.
    pub fn mix_extended(&mut self, mix_title: &str, added: Vec<Song>) {
        if self.remote.is_none() && self.queue.source_description == mix_title && !added.is_empty() {
            self.append(added);
        }
    }

    pub fn is_self_extending(&self) -> bool {
        self.queue.station.as_ref().is_some_and(|s| s.is_endless())
            || self.app.mix_extends(&self.queue.source_description)
    }

    // MARK: - Remote player

    /// Plays to another device from here on: this device's own queue waits on disk.
    pub fn control(&mut self, link: Box<dyn RemoteLink>) {
        self.log_command("control another device");
        if self.video.is_some() {
            self.video = None;
            self.video_song = None;
            self.video_waiting = false;
            self.cancel_timer("video-wait");
            self.app.video_went_remote();
        }
        if self.remote.is_none() {
            if self.is_playing {
                self.pause();
            }
            self.persist_now(true);
            self.output.stop();
            self.app.now_playing(None);
        }
        self.remote = Some(link);
        self.resume_notice = None;
        self.set_queue(PlaybackQueue::default());
        self.is_playing = false;
        self.is_buffering = false;
        self.set_elapsed(0.0);
        self.duration = 0.0;
    }

    /// Back to this device: its own queue from disk, paused.
    pub fn control_locally(&mut self) {
        self.log_command("control this device again");
        if self.remote.is_none() {
            return;
        }
        self.remote = None;
        self.set_queue(PlaybackQueue::default());
        self.is_playing = false;
        self.is_buffering = false;
        self.set_elapsed(0.0);
        self.duration = 0.0;
        self.restore();
    }

    /// What the device being controlled says it is doing.
    pub fn mirror(
        &mut self,
        queue: PlaybackQueue,
        is_playing: bool,
        is_buffering: bool,
        can_add_to_up_next: bool,
        duration: f64,
        speed: f32,
        elapsed: f64,
    ) {
        if self.remote.is_none() {
            return;
        }
        if self.queue.list_id() != queue.list_id()
            || self.queue.position != queue.position
            || self.queue.repeat_mode != queue.repeat_mode
        {
            self.set_queue(queue);
        }
        self.can_add_to_up_next = can_add_to_up_next;
        self.is_playing = is_playing;
        self.is_buffering = is_buffering;
        self.duration = duration;
        self.speed = speed;
        if self.elapsed != elapsed {
            self.set_elapsed(elapsed);
        }
    }

    // MARK: - A music video in the track's place

    pub fn begin_video(&mut self, stand_in: Box<dyn VideoStandIn>, showing: Option<Song>) {
        if self.remote.is_some() {
            return;
        }
        if self.video.is_none() {
            self.cancel_timer("retry");
            self.cancel_timer("open-watch");
            if self.is_playing {
                self.output.pause();
            }
            self.tracker.interrupted(self.elapsed);
        }
        self.video = Some(stand_in);
        self.video_waiting = false;
        self.cancel_timer("video-wait");
        let publish = showing.is_some();
        self.video_song = showing;
        if publish {
            self.publish_now_playing();
        }
    }

    pub fn mirror_video(&mut self, elapsed: f64, duration: f64, playing: bool, buffering: bool) {
        if self.video.is_none() {
            return;
        }
        let state_changed = playing != self.is_playing || (duration > 0.0 && (duration - self.duration).abs() > 0.5);
        self.is_playing = playing;
        self.is_buffering = buffering;
        if duration > 0.0 {
            self.duration = duration;
        }
        self.set_elapsed(elapsed);
        if self.video_song.is_some() {
            if state_changed {
                self.publish_now_playing();
            }
            return;
        }
        if playing && !buffering {
            let reports = self.tracker.advanced(elapsed);
            self.report(reports);
        } else {
            self.tracker.interrupted(elapsed);
        }
        if state_changed {
            self.publish_now_playing();
            self.persist();
        }
    }

    pub fn end_video(&mut self, resuming_at: Option<f64>, play: bool) {
        if self.video.is_none() {
            return;
        }
        self.video = None;
        self.video_song = None;
        self.video_waiting = false;
        self.cancel_timer("video-wait");
        self.is_playing = false;
        self.is_buffering = false;
        self.duration = if self.output.duration() > 0.0 {
            self.output.duration()
        } else {
            self.queue.current().and_then(|s| s.duration).unwrap_or(0) as f64
        };
        if let Some(seconds) = resuming_at {
            let target = if self.duration > 1.0 {
                seconds.clamp(0.0, self.duration - 1.0)
            } else {
                seconds.max(0.0)
            };
            self.output.seek(target);
            self.set_elapsed(target);
        }
        self.tracker.interrupted(self.elapsed);
        if play {
            // The track's own play: the service has just handed it back.
            self.video_may_take_over = false;
            self.play(false);
            self.video_may_take_over = true;
        } else {
            self.publish_now_playing();
            self.persist();
        }
    }

    /// The queue repeats the one song.
    pub fn repeats_one(&self) -> bool {
        self.queue.repeat_mode == RepeatMode::One
    }

    pub fn video_finished(&mut self) {
        if self.video.is_none() || self.video_song.is_some() {
            return;
        }
        if let Some(finished) = self.queue.current().cloned()
            && let Some(write) = self.resume.clear(&finished.id)
        {
            self.app.bookmark(write);
        }
        self.resume_notice = None;
        self.top_up_mix_queue();
        if self.queue.advance() {
            self.queue_did_change();
            let stops = self.app.track_did_finish(self.queue.current());
            self.rebuild_output(!stops, 0.0);
            if stops {
                self.pause();
            }
        } else {
            self.app.track_did_finish(None);
            self.continue_into_autoplay();
        }
    }

    // MARK: - Scrobbling

    fn report(&mut self, reports: Vec<Report>) {
        for report in reports {
            match report {
                Report::NowPlaying(event) => {
                    // Ephemeral on the server: lost rather than queued when it is away.
                    if !self.app.is_server_silent() {
                        self.app.scrobble(&event.song_id, false, event.listened_at);
                    }
                }
                Report::PlayCounted(event) => {
                    self.app.top_up_mixes_while_listening();
                    if let Some(song) = self.queue.current().filter(|s| s.id == event.song_id) {
                        // The local history and the server's count, from the same decision.
                        self.app.record_play(song, event.listened_at);
                    }
                    self.app.scrobble(&event.song_id, true, event.listened_at);
                }
            }
        }
    }

    // MARK: - Output

    fn rebuild_output(&mut self, start_playing: bool, seconds: f64) {
        let window = self.current_window();
        let Some(current) = window.first().cloned() else {
            self.output.stop();
            self.is_playing = false;
            self.app.plan_cache(&[], &[], false);
            return;
        };
        // With no server, a song that would have to be streamed cannot start: on to the next
        // one on this device rather than a stream that never comes.
        if start_playing
            && self.app.is_server_unreachable()
            && self.streams(&current)
            && !self.app.is_playable_here(&current)
        {
            self.unreachable_song_id = Some(current.id.clone());
            if self.move_to_playable_here(&current.id) {
                return;
            }
        }
        self.opening_song_id = (start_playing && self.streams(&current)).then(|| current.id.clone());
        self.output.load(&window, seconds);
        self.queue_changed();
        self.duration = current.duration.unwrap_or(0) as f64;
        self.set_elapsed(seconds);
        self.tracker.track_changed(Some(&current), self.duration, true);
        self.tracker.interrupted(seconds);
        // A new track or a new start: any try pending for the old one is moot.
        self.cancel_timer("retry");
        self.retrying = false;
        if start_playing {
            self.start_output();
        } else {
            self.publish_now_playing();
        }
    }

    /// Whether `locate` would stream this song: no download it may use, no good cached copy.
    fn streams(&self, song: &Song) -> bool {
        let network = self.app.network();
        if network == Network::Offline {
            return false;
        }
        if self.app.download_path(song).is_some() && self.app.uses_download(network) {
            return false;
        }
        self.app
            .cached_file(&song.id, self.app.variant(song, network))
            .is_none()
    }

    fn reload_current(&mut self) {
        let window = self.current_window();
        if window.is_empty() {
            return;
        }
        let start = if self.elapsed > 0.0 && (self.duration <= 0.0 || self.elapsed < self.duration - 1.0) {
            self.elapsed
        } else {
            0.0
        };
        self.output.replace_players();
        self.output.load(&window, start);
        self.set_elapsed(start);
    }

    fn top_up_mix_queue(&mut self) {
        let remaining = self.queue.order.len().saturating_sub(self.queue.position + 1);
        if remaining <= 5 && self.app.mix_extends(&self.queue.source_description) {
            self.app.extend_mix(&self.queue.source_description);
        }
    }

    fn refill_window(&mut self) {
        let window = self.current_window();
        self.output.update_upcoming(&window[window.len().min(1)..]);
        self.queue_changed();
    }

    fn queue_changed(&mut self) {
        self.queue_version += 1;
        self.plan_cache();
        self.autoplay_requested = false;
        let about = crate::autoplay::QueueAbout {
            remote: self.remote.is_some(),
            self_extending: self.is_self_extending(),
            generation: self.play_generation,
        };
        self.app.queue_changed(&self.queue, about);
    }

    // MARK: - Time and transitions

    fn set_elapsed(&mut self, seconds: f64) {
        self.elapsed = seconds;
        self.elapsed_changed_at = Instant::now();
    }

    fn tick(&mut self, new_elapsed: f64, is_moving: bool) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        self.set_elapsed(new_elapsed);
        if is_moving && self.is_playing && self.press.is_some() {
            self.press_heard();
        }
        // Heard: the cache can have the connection back.
        if is_moving
            && self.opening_song_id.is_some()
            && self.opening_song_id.as_deref() == self.queue.current().map(|s| s.id.as_str())
        {
            self.opening_song_id = None;
            self.plan_cache();
        }
        if is_moving
            && self
                .last_position_save
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.save_position();
        }
        if self.is_buffering != self.output.is_buffering() {
            self.is_buffering = self.output.is_buffering();
            self.buffering_changed();
        }
        // The server's duration can be absent or wrong; the output knows the real one.
        let output_duration = self.output.duration();
        if output_duration > 0.0 && (output_duration - self.duration).abs() > 0.5 {
            self.duration = output_duration;
            let current = self.queue.current().cloned();
            self.tracker.track_changed(current.as_ref(), self.duration, false);
        } else if self.elapsed > self.duration && self.elapsed > 0.0 {
            // The file is longer than anything claiming to know its length.
            self.duration = self.elapsed;
            let current = self.queue.current().cloned();
            self.tracker.track_changed(current.as_ref(), self.duration, false);
        } else if self.duration <= 0.0
            && let Some(known) = self.queue.current().and_then(|s| s.duration).filter(|d| *d > 0)
        {
            self.duration = known as f64;
            let current = self.queue.current().cloned();
            self.tracker.track_changed(current.as_ref(), self.duration, false);
        }
        // Autoplay goes on half a minute before the end, so its first track is there in time.
        if !self.autoplay_requested
            && self.is_playing
            && !self.queue.has_up_next()
            && self.duration > 0.0
            && self.duration - self.elapsed < 30.0
            && self.autoplay_active()
        {
            self.autoplay_requested = true;
            let app = self.app.clone();
            let generation = self.play_generation;
            self.ask(
                move || app.autoplay_extend(generation),
                move |c, songs| {
                    if !songs.is_empty()
                        && c.play_generation == generation
                        && c.remote.is_none()
                        && !c.queue.has_up_next()
                    {
                        c.append(songs);
                    }
                },
            );
        }
        if self.is_playing && is_moving && self.unreachable_song_id.is_some() {
            self.unreachable_song_id = None;
            self.retry_attempt = 0;
        }
        if self.is_playing && is_moving && (self.unplayable_in_a_row > 0 || self.retried_open.is_some()) {
            self.unplayable_in_a_row = 0;
            self.retried_open = None;
            if self
                .play_trouble
                .as_ref()
                .is_some_and(|t| t.step == TroubleStep::Retrying)
            {
                self.play_trouble = None;
            }
        }
        // A stalled stream still ticks: listening time only while the audio moves.
        if self.is_playing && is_moving {
            let reports = self.tracker.advanced(self.elapsed);
            self.report(reports);
        } else {
            self.tracker.interrupted(self.elapsed);
        }
    }

    fn handle_advanced(&mut self, song_id: Option<String>) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        let order_index = song_id.as_deref().and_then(|id| self.queue.order_index_following(id));
        let (Some(song_id), Some(order_index)) = (song_id, order_index) else {
            // Nothing playing and nothing loaded: a paused load (the queue restored at launch,
            // before the sign-in reached the engine) found nothing to play the track from. The
            // track stays where it is; a press of play loads it again. Without this the
            // restored queue was run through, and whatever came next started on its own.
            if !self.is_playing && !self.output.holds_current() {
                self.log(
                    "playback",
                    "nothing to play this track from yet: it stays, and play loads it again",
                );
                return;
            }
            // Ran off the end of the window: the queue decides, and the output is rebuilt
            // from it -- loaded but not played if the sleep timer was waiting for this end.
            if self.queue.advance() {
                self.queue_did_change();
                let stops = self.app.track_did_finish(self.queue.current());
                self.rebuild_output(!stops, 0.0);
            } else if self.autoplay_active() {
                // The end came before Autoplay's tracks did: wait for them rather than stop,
                // unless something else is put on meanwhile.
                let generation = self.play_generation;
                let app = self.app.clone();
                self.ask(
                    move || app.autoplay_extend(generation),
                    move |c, songs| {
                        if c.play_generation != generation || c.remote.is_some() {
                            return;
                        }
                        if !songs.is_empty() && !c.queue.has_up_next() {
                            c.append(songs);
                        }
                        if c.queue.advance() {
                            c.queue_did_change();
                            let stops = c.app.track_did_finish(c.queue.current());
                            c.rebuild_output(!stops, 0.0);
                        } else {
                            c.app.track_did_finish(None);
                            c.pause();
                        }
                    },
                );
            } else {
                self.app.track_did_finish(None);
                self.pause();
            }
            return;
        };
        let next = self.queue.tracks[self.queue.order[order_index]].clone();
        let stops = self.app.track_did_finish(Some(&next));
        self.top_up_mix_queue();
        // Played to the end: nothing to come back to.
        if let Some(finished) = self.queue.current().cloned()
            && let Some(write) = self.resume.clear(&finished.id)
        {
            self.app.bookmark(write);
        }
        self.resume_notice = None;
        self.queue.position = order_index;
        self.queue_did_change();
        self.duration = if self.output.duration() > 0.0 {
            self.output.duration()
        } else {
            next.duration.unwrap_or(0) as f64
        };
        self.set_elapsed(0.0);
        let current = self.queue.current().cloned();
        self.tracker.track_changed(current.as_ref(), self.duration, true);
        self.refill_window();
        self.publish_now_playing();
        self.persist();
        // It would not open while it waited, and is what plays now: seen to now.
        if self.failed_ahead.remove(&song_id) && !self.output.holds_current() {
            self.handle_could_not_open(&song_id, false, false);
        }
        // End of track or end of album: stop at the very start of the next.
        if stops {
            self.pause();
            self.seek(0.0);
        }
    }

    fn handle_unreachable(&mut self, song_id: &str) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if current.id != song_id {
            return;
        }
        if self.unreachable_song_id.as_deref() != Some(song_id) {
            self.retry_attempt = 0;
        }
        self.unreachable_song_id = Some(song_id.to_string());
        if !self.is_playing {
            self.log(
                "playback",
                &format!("{}: server unreachable, holding it", current.title),
            );
            return;
        }
        // With no server, a song on this device further down the queue plays where this
        // one can't. The music goes on.
        if self.app.is_server_unreachable() && self.move_to_playable_here(song_id) {
            return;
        }
        self.log(
            "playback",
            &format!("{}: server unreachable, holding it", current.title),
        );
        if !self.app.is_server_unreachable() {
            let generation = self.play_generation;
            let app = self.app.clone();
            let id = song_id.to_string();
            self.ask(
                move || app.server_answers_quickly(),
                move |c, answers| {
                    if !answers
                        && c.play_generation == generation
                        && c.unreachable_song_id.as_deref() == Some(id.as_str())
                        && c.queue.current().map(|s| s.id.as_str()) == Some(id.as_str())
                    {
                        c.move_to_playable_here(&id);
                    }
                },
            );
        }
        self.output.pause();
        self.is_playing = false;
        self.tracker.interrupted(self.elapsed);
        self.publish_now_playing();
        self.persist();
        if self.retry_attempt >= RETRY_DELAYS.len() {
            return;
        }
        let delay = RETRY_DELAYS[self.retry_attempt];
        self.retry_attempt += 1;
        self.retrying = true;
        let id = song_id.to_string();
        self.schedule(
            Duration::from_secs_f64(delay),
            "retry",
            Box::new(move |c: &mut PlaybackController| {
                c.retrying = false;
                if c.remote.is_none()
                    && c.unreachable_song_id.as_deref() == Some(id.as_str())
                    && c.queue.current().map(|s| s.id.as_str()) == Some(id.as_str())
                {
                    c.play(false);
                }
            }),
        );
    }

    /// The server stopped answering while a stream was opening: on to a song here.
    pub fn server_went_silent(&mut self) {
        if self.remote.is_some() || self.video.is_some() || !self.is_playing {
            return;
        }
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if self.opening_song_id.as_deref() != Some(current.id.as_str()) || self.app.is_playable_here(&current) {
            return;
        }
        self.unreachable_song_id = Some(current.id.clone());
        self.move_to_playable_here(&current.id);
    }

    fn next_playable_here(&self) -> Option<usize> {
        ((self.queue.position + 1)..self.queue.order.len())
            .find(|&i| self.app.is_playable_here(&self.queue.tracks[self.queue.order[i]]))
    }

    fn play_here_at(&mut self, index: usize, song_id: &str) {
        let from = self
            .queue
            .current()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| song_id.to_string());
        let next = self.queue.tracks[self.queue.order[index]].title.clone();
        let passed = index - self.queue.position - 1;
        let mut line =
            format!("\u{201c}{from}\u{201d} can't be reached: on to \u{201c}{next}\u{201d}, which is on this device");
        if passed > 0 {
            line.push_str(&format!(", past {passed} that aren't"));
        }
        self.log("playback", &line);
        self.unreachable_song_id = None;
        self.cancel_timer("retry");
        self.queue.jump(index);
        self.queue_did_change();
        self.rebuild_output(true, 0.0);
    }

    fn move_to_playable_here(&mut self, song_id: &str) -> bool {
        if let Some(index) = self.next_playable_here() {
            self.play_here_at(index, song_id);
            return true;
        }
        if !self.autoplay_active() {
            return false;
        }
        let generation = self.play_generation;
        let app = self.app.clone();
        let id = song_id.to_string();
        self.ask(
            move || app.autoplay_extend(generation),
            move |c, songs| {
                if songs.is_empty()
                    || c.play_generation != generation
                    || c.queue.current().map(|s| s.id.as_str()) != Some(id.as_str())
                    || c.unreachable_song_id.as_deref() != Some(id.as_str())
                {
                    return;
                }
                if !c.queue.has_up_next() {
                    c.append(songs);
                }
                if let Some(index) = c.next_playable_here() {
                    c.play_here_at(index, &id);
                }
            },
        );
        false
    }

    fn handle_failed_mid_track(&mut self, song_id: &str, position: f64) {
        if self.remote.is_some() || self.video.is_some() || !self.is_playing {
            return;
        }
        let Some(wanted) = self.queue.tracks.iter().find(|s| s.id == song_id).cloned() else {
            return;
        };
        let length = wanted.duration.unwrap_or(0) as f64;
        // At its very end there is nothing left to hear: moving on was right.
        if length > 0.0 && position >= length - 3.0 {
            return;
        }
        let index = if self.queue.current().map(|s| s.id.as_str()) == Some(song_id) {
            self.queue.position
        } else if self.queue.position > 0
            && self.queue.tracks[self.queue.order[self.queue.position - 1]].id == song_id
            && self.elapsed < 10.0
        {
            self.queue.position - 1
        } else {
            return;
        };
        self.mid_track_retries
            .retain(|t| t.elapsed() <= Duration::from_secs(120));
        if self.mid_track_retries.len() >= 2 {
            self.log(
                "playback",
                &format!("\u{201c}{}\u{201d} gave out again, letting it go", wanted.title),
            );
            return;
        }
        self.mid_track_retries.push(Instant::now());
        self.log(
            "playback",
            &format!(
                "\u{201c}{}\u{201d} gave out at {position:.1} s, playing it again from there",
                wanted.title
            ),
        );
        self.queue.position = index;
        self.queue_did_change();
        let window = self.current_window();
        self.output.load(&window, position);
        self.queue_changed();
        self.duration = length;
        self.set_elapsed(position);
        self.tracker.track_changed(Some(&wanted), self.duration, false);
        self.tracker.interrupted(position);
        self.start_output();
        self.persist();
    }

    fn handle_could_not_open(&mut self, song_id: &str, moved_on: bool, retried: bool) {
        if self.remote.is_some() || self.video.is_some() {
            return;
        }
        if moved_on {
            let title = self
                .queue
                .tracks
                .iter()
                .find(|s| s.id == song_id)
                .map(|s| s.title.clone())
                .unwrap_or_else(|| "A song".into());
            self.went_past(song_id, &title, true);
            return;
        }
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if current.id != song_id {
            self.failed_ahead.insert(song_id.to_string());
            return;
        }
        // Loaded paused, at launch: play loads it again.
        if !self.is_playing {
            return;
        }
        let generation = self.play_generation;
        let app = self.app.clone();
        let unreachable = app.is_server_unreachable();
        let id = song_id.to_string();
        self.ask(
            move || {
                if unreachable {
                    false
                } else {
                    app.server_answers_quickly()
                }
            },
            move |c, answers| {
                if c.remote.is_some()
                    || c.play_generation != generation
                    || !c.is_playing
                    || c.queue.current().map(|s| s.id.as_str()) != Some(id.as_str())
                {
                    return;
                }
                if answers {
                    c.could_not_play_current(retried);
                } else {
                    c.handle_unreachable(&id);
                }
            },
        );
    }

    fn could_not_play_current(&mut self, retried: bool) {
        let Some(current) = self.queue.current().cloned() else {
            return;
        };
        if !retried && self.retried_open.as_deref() != Some(current.id.as_str()) {
            self.retried_open = Some(current.id.clone());
            self.log(
                "playback",
                &format!(
                    "\u{201c}{}\u{201d} ({}) would not open: asking for it once more",
                    current.title, current.id
                ),
            );
            self.play_trouble = Some(PlayTrouble {
                song_id: current.id.clone(),
                title: current.title.clone(),
                step: TroubleStep::Retrying,
            });
            self.reload_current();
            self.start_output();
            return;
        }
        self.went_past(&current.id, &current.title, false);
    }

    fn went_past(&mut self, song_id: &str, title: &str, moved_on: bool) {
        self.unplayable_in_a_row += 1;
        self.retried_open = None;
        if self.unplayable_in_a_row >= UNPLAYABLE_LIMIT {
            let count = self.unplayable_in_a_row;
            self.log(
                "playback",
                &format!("\u{201c}{title}\u{201d} ({song_id}) would not play either: {count} in a row, stopping"),
            );
            let (id, name) = self
                .queue
                .current()
                .map(|s| (s.id.clone(), s.title.clone()))
                .unwrap_or_else(|| (song_id.to_string(), title.to_string()));
            self.play_trouble = Some(PlayTrouble {
                song_id: id,
                title: name,
                step: TroubleStep::Stopped,
            });
            self.unplayable_in_a_row = 0;
            self.output.pause();
            self.is_playing = false;
            self.tracker.interrupted(self.elapsed);
            self.publish_now_playing();
            self.persist();
            return;
        }
        self.log(
            "playback",
            &format!("\u{201c}{title}\u{201d} ({song_id}) would not play: on to the next"),
        );
        self.play_trouble = Some(PlayTrouble {
            song_id: song_id.to_string(),
            title: title.to_string(),
            step: TroubleStep::Skipped,
        });
        // The output has joined the next one on already.
        if moved_on {
            return;
        }
        if self.queue.advance() {
            self.queue_did_change();
            self.rebuild_output(true, 0.0);
        } else {
            self.continue_into_autoplay();
        }
    }

    fn clear_trouble(&mut self) {
        self.play_trouble = None;
        self.retried_open = None;
        self.unplayable_in_a_row = 0;
        self.failed_ahead.clear();
    }

    /// The system's notice that its media services restarted (the phone's audio session).
    pub fn system_media_reset(&mut self) {
        self.media_services_were_reset(true);
    }

    /// New players, the track loaded again. A failing track can report it once per item in
    /// the window: those within five seconds are one restart; the system's own notice always
    /// counts.
    fn media_services_were_reset(&mut self, by_system: bool) {
        if !by_system
            && self
                .last_media_reset
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.last_media_reset = Some(Instant::now());
        let playing = self.is_playing;
        let title = self
            .queue
            .current()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "nothing".into());
        self.log(
            "audio",
            &format!(
                "the system's media services restarted: \u{201c}{title}\u{201d} loaded again{}",
                if playing { ", playing" } else { "" }
            ),
        );
        if self.remote.is_some() {
            return;
        }
        self.reload_current();
        if playing {
            self.start_output();
        }
    }

    // MARK: - Now Playing

    fn publish_now_playing(&self) {
        let Some(song) = self.video_song.clone().or_else(|| self.queue.current().cloned()) else {
            self.app.now_playing(None);
            return;
        };
        let duration = if self.duration > 0.0 {
            self.duration
        } else {
            song.duration.unwrap_or(0) as f64
        };
        self.app.now_playing(Some(crate::context::NowPlaying {
            song,
            elapsed: self.elapsed,
            duration,
            is_playing: self.is_playing,
            speed: self.speed,
            queue_index: self.queue.position,
            queue_count: self.queue.order.len(),
            can_go_next: self.can_go_next(),
        }));
    }

    // MARK: - Persistence

    fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            queue: self.queue.clone(),
            position_seconds: self.elapsed,
            saved_at: Date::now(),
        }
    }

    /// Saved two seconds after the last change; the server's copy is debounced in QueueSync.
    fn persist(&mut self) {
        if self.remote.is_some() || self.video_song.is_some() {
            return;
        }
        self.last_saved_at = Some(Date::now());
        self.schedule(
            Duration::from_secs(2),
            "save",
            Box::new(|c: &mut PlaybackController| {
                let snapshot = c.snapshot();
                c.store.save(&snapshot);
            }),
        );
        self.app.push_queue(&self.queue, self.elapsed);
    }

    fn save_position(&mut self) {
        self.last_position_save = Some(Instant::now());
        self.cancel_timer("save");
        let snapshot = self.snapshot();
        self.last_saved_at = Some(snapshot.saved_at);
        self.store.save(&snapshot);
        if self.video_song.is_none() {
            self.app.push_place(&self.queue, self.elapsed);
        }
    }

    pub fn persist_now(&mut self, uploading: bool) {
        if self.remote.is_some() {
            return;
        }
        self.cancel_timer("save");
        let snapshot = self.snapshot();
        self.last_saved_at = Some(snapshot.saved_at);
        self.store.save(&snapshot);
        if uploading {
            self.app.push_queue_now(&self.queue, self.elapsed);
        }
    }

    /// Whether a save is waiting on its timer.
    pub fn has_pending_save(&self) -> bool {
        self.has_timer("save")
    }

    /// The queue from the last session, loaded paused.
    pub fn restore(&mut self) {
        let Some(snapshot) = self.store.load_or_legacy() else {
            return;
        };
        if snapshot.queue.is_empty() {
            return;
        }
        self.last_saved_at = Some(snapshot.saved_at);
        self.set_queue(snapshot.queue);
        let title = self
            .queue
            .current()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "?".into());
        self.log(
            "playback",
            &format!(
                "restored the queue: #{} of {}, \u{201c}{title}\u{201d} at {}",
                self.queue.position + 1,
                self.queue.order.len(),
                clock(snapshot.position_seconds)
            ),
        );
        self.rebuild_output(false, snapshot.position_seconds);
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
