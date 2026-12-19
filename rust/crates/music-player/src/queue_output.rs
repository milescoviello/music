//! The one output both apps play through: Sweet Fades, gapless runs and beat-matched
//! starts, executed by the mixer. (Swift: `QueuePlayerOutput`, the Linux one; the phone's
//! AVFoundation one is gone.)
//!
//! It keeps the window the controller described -- the current track and what follows --
//! and turns it into what the mixer should play: the current track with its gapless
//! continuation as the **active** voice, and, when the current track fades into the next,
//! an **incoming** voice ready with that next track and a plan saying where the fade starts.
//!
//! Time comes back the other way. Four times a second while playing, the mixer's timeline is
//! read at the frame being heard -- what was written, less the output's latency -- so
//! `elapsed`, the track changes reported as `Advanced`, and the lock screen follow the
//! speakers rather than the buffer.
//!
//! **Faster starts than the Swift apps.** The track after the current one is
//! decoded ahead -- a downloaded or cached one at once, a stream as soon as the current one
//! is safely buffered -- and a skip, a tap on the next song, or a "hear this one" plays the
//! source already waiting, its ring already full, instead of building a new one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use music_core::models::Song;

use crate::backend::Backend;
use crate::log;
use crate::mixer::{FadePlan, MixerState, Voice};
use crate::output::{AudioOutput, Fade, PlayerEvent, PlayingFormat, Policy};
use crate::sample_buffer::SampleBuffer;
use crate::source::TrackSource;

mod ahead;
use ahead::{START_AFTER, starts_now};

struct State {
    /// The current track and what follows, as the controller last described it.
    window: Vec<Song>,
    wants_to_play: bool,
    elapsed: f64,
    duration: f64,
    is_buffering: bool,
    /// The source last reported as heard, so a change is reported once.
    heard_serial: u64,
    /// The source the window's first song is playing from.
    window_serial: u64,
    /// The held source last reported unreachable, so it is reported once.
    reported_unreachable: u64,
    reused_waiting: bool,
    ticking: bool,
    /// Pause asked at: the ticker runs on for two seconds while a fade finishes.
    stop_ticking_at: Option<std::time::Instant>,
    /// When a song last became next, or the fade's incoming changed (`TAIL_SETTLE`).
    tail_changed_at: Option<std::time::Instant>,
}

struct Core {
    backend: Arc<dyn Backend>,
    mixer: Arc<Mutex<MixerState>>,
    policy: Arc<dyn Policy>,
    events: Sender<PlayerEvent>,
    state: Mutex<State>,
    alive: AtomicBool,
}

pub struct QueueOutput {
    core: Arc<Core>,
}

impl QueueOutput {
    pub fn new(backend: Arc<dyn Backend>, policy: Arc<dyn Policy>, events: Sender<PlayerEvent>) -> Self {
        let mixer = Arc::new(Mutex::new(MixerState::new(backend.rate())));
        let for_render = mixer.clone();
        backend.set_render(Box::new(move |buffer, frames| {
            if let Ok(mut mixer) = for_render.lock() {
                mixer.render(buffer, frames);
            }
        }));
        let core = Arc::new(Core {
            backend,
            mixer,
            policy,
            events,
            state: Mutex::new(State {
                window: Vec::new(),
                wants_to_play: false,
                elapsed: 0.0,
                duration: 0.0,
                is_buffering: false,
                heard_serial: 0,
                window_serial: 0,
                reported_unreachable: 0,
                reused_waiting: false,
                ticking: false,
                stop_ticking_at: None,
                tail_changed_at: None,
            }),
            alive: AtomicBool::new(true),
        });
        QueueOutput { core }
    }

    /// The output's sample rate.
    pub fn rate(&self) -> u32 {
        self.core.backend.rate()
    }

    /// One tick now, for tests and for the controller's own refresh.
    pub fn tick(&self) {
        self.core.tick();
    }

    /// The song playing now in the mixer (ahead of what is heard by the output's latency).
    pub fn mixing_song_id(&self) -> Option<String> {
        let mixer = self.core.mixer.lock().unwrap();
        mixer
            .active
            .as_ref()
            .and_then(|v| v.sources.first())
            .map(|s| s.song.id.clone())
    }
}

impl Drop for QueueOutput {
    fn drop(&mut self) {
        self.core.alive.store(false, Ordering::Relaxed);
        self.core.stop();
    }
}

impl Core {
    fn with_mixer<T>(&self, body: impl FnOnce(&mut MixerState) -> T) -> T {
        let mut mixer = self.mixer.lock().unwrap();
        body(&mut mixer)
    }

    fn make_source(&self, song: &Song) -> Option<Arc<TrackSource>> {
        let location = self.policy.locate(song)?;
        let chain = self.policy.make_chain(song);
        Some(TrackSource::new(song.clone(), location, self.backend.rate(), chain))
    }

    fn send(&self, event: PlayerEvent) {
        let _ = self.events.send(event);
    }

    // MARK: Ticking

    fn start_ticking(self: &Arc<Self>) {
        let mut state = self.state.lock().unwrap();
        state.stop_ticking_at = None;
        if state.ticking {
            return;
        }
        state.ticking = true;
        drop(state);
        let core = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("Music ticker".into()).spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let Some(core) = core.upgrade() else { return };
                if !core.alive.load(Ordering::Relaxed) {
                    return;
                }
                core.tick();
                let mut state = core.state.lock().unwrap();
                if let Some(at) = state.stop_ticking_at {
                    // Paused: a last tick once a running fade has finished, then sleep.
                    if at.elapsed() >= Duration::from_secs(2) && !state.wants_to_play {
                        state.ticking = false;
                        state.stop_ticking_at = None;
                        return;
                    }
                }
            }
        });
    }

    fn stop_ticking(&self) {
        let mut state = self.state.lock().unwrap();
        if state.ticking {
            state.stop_ticking_at = Some(std::time::Instant::now());
        }
    }

    // MARK: Loading

    fn load(self: &Arc<Self>, songs: &[Song], start_at: f64) {
        self.state.lock().unwrap().window = songs.to_vec();
        // The song asked for already waiting -- next to join, or to fade in -- is played as
        // it is: its stream open, its ring filled.
        let waiting = songs.first().and_then(|song| {
            self.with_mixer(|mixer| {
                let next_in_active = mixer.active.as_ref().and_then(|v| v.sources.get(1).cloned());
                let next_incoming = mixer.incoming.as_ref().and_then(|v| v.sources.first().cloned());
                [next_in_active, next_incoming]
                    .into_iter()
                    .flatten()
                    .find(|s| s.song.id == song.id && !s.did_fail() && s.position() < 0.05)
            })
        });
        let reused = waiting.is_some();
        let first = match (songs.first(), waiting) {
            (_, Some(source)) => source,
            (Some(song), None) => match self.make_source(song) {
                Some(source) => source,
                None => {
                    self.stop();
                    log::record(
                        "playback",
                        &format!(
                            "\u{201c}{}\u{201d} ({}): nowhere to play it from (no download, no cached copy, no stream address)",
                            song.title, song.id
                        ),
                    );
                    // Nothing to play it from: reported as run off the end, so the controller
                    // moves on rather than sitting on a silent track.
                    self.send(PlayerEvent::Advanced(None));
                    return;
                }
            },
            (None, None) => {
                self.stop();
                return;
            }
        };
        if start_at > 0.0 {
            first.seek(start_at);
        }
        first.start();
        let mut released: Vec<Arc<TrackSource>> = Vec::new();
        let first_for_mixer = first.clone();
        self.backend.with_rendering_held(true, &mut || {
            let mut mixer = self.mixer.lock().unwrap();
            released = mixer
                .all_sources()
                .into_iter()
                .filter(|s| !Arc::ptr_eq(s, &first_for_mixer))
                .collect();
            mixer.active = Some(Voice::new(vec![first_for_mixer.clone()]));
            mixer.incoming = None;
            mixer.fading.clear();
            mixer.plan = None;
            mixer.released.clear();
            mixer.timeline.reset();
            let at = mixer.written_frames;
            mixer.timeline.append(at, Some(&first_for_mixer), start_at, 0.0);
        });
        for source in released {
            source.cancel();
        }
        {
            let mut state = self.state.lock().unwrap();
            state.heard_serial = first.serial;
            state.window_serial = first.serial;
            state.duration = first.song.duration.unwrap_or(0) as f64;
            state.elapsed = start_at;
            state.reused_waiting = reused;
        }
        self.rebuild_tail(false);
    }

    /// Makes the mixer match the window: the active voice gets the current track's gapless
    /// continuation; if the current track fades into the next, the incoming voice is given
    /// that next track and its own continuation, and the fade is planned. Parts that already
    /// match are kept, so this is safe on every queue change.
    /// `upcoming_edited` when what follows the playing track was edited, the one change that
    /// waits for the queue to settle before a new next song is decoded (`TAIL_SETTLE`): a load,
    /// a skip or a step on is someone choosing, or the player moving on.
    fn rebuild_tail(self: &Arc<Self>, upcoming_edited: bool) {
        self.align_window();
        let window = self.state.lock().unwrap().window.clone();
        let Some(current) = window.first().cloned() else {
            return;
        };
        let fade: Option<(Song, Fade)> = window
            .get(1)
            .and_then(|next| self.policy.transition(&current, next).map(|f| (next.clone(), f)));
        let desired_tail: Vec<Song> = if fade.is_none() {
            self.gapless_run(&window).into_iter().skip(1).collect()
        } else {
            Vec::new()
        };
        let desired_incoming: Vec<Song> = if fade.is_some() {
            self.gapless_run(&window[1..])
        } else {
            Vec::new()
        };

        let (present_tail, present_incoming) = self.with_mixer(|mixer| {
            (
                mixer
                    .active
                    .as_ref()
                    .map(|v| v.sources.iter().skip(1).map(|s| s.song.id.clone()).collect::<Vec<_>>())
                    .unwrap_or_default(),
                mixer
                    .incoming
                    .as_ref()
                    .map(|v| v.sources.iter().map(|s| s.song.id.clone()).collect::<Vec<_>>())
                    .unwrap_or_default(),
            )
        });
        // Sources are made outside the lock: making one asks the controller where its bytes
        // are, and allocates its ring.
        let kept_tail = common_prefix(&present_tail, &desired_tail);
        let new_tail: Vec<Arc<TrackSource>> = desired_tail
            .iter()
            .skip(kept_tail)
            .filter_map(|s| self.make_source(s))
            .collect();
        let kept_incoming = common_prefix(&present_incoming, &desired_incoming);
        let new_incoming: Vec<Arc<TrackSource>> = desired_incoming
            .iter()
            .skip(kept_incoming)
            .filter_map(|s| self.make_source(s))
            .collect();

        let mut released: Vec<Arc<TrackSource>> = Vec::new();
        let applied = self.with_mixer(|mixer| {
            let Some(active) = mixer.active.as_mut() else {
                return false;
            };
            if active.sources.first().map(|s| s.song.id.as_str()) != Some(current.id.as_str()) {
                return false;
            }
            let outgoing_serial = active.sources[0].serial;
            let mut tail: Vec<Arc<TrackSource>> = active.sources.drain(1..).collect();
            released.extend(tail.drain(kept_tail.min(tail.len())..));
            active.sources.extend(tail);
            active.sources.extend(new_tail.iter().cloned());
            if desired_incoming.is_empty() {
                if let Some(incoming) = mixer.incoming.take() {
                    released.extend(incoming.sources);
                }
            } else if let (Some(incoming), true) = (mixer.incoming.as_mut(), kept_incoming > 0) {
                let dropped: Vec<_> = incoming
                    .sources
                    .drain(kept_incoming.min(incoming.sources.len())..)
                    .collect();
                released.extend(dropped);
                incoming.sources.extend(new_incoming.iter().cloned());
            } else {
                if let Some(incoming) = mixer.incoming.take() {
                    released.extend(incoming.sources);
                }
                mixer.incoming = (!new_incoming.is_empty()).then(|| Voice::new(new_incoming.clone()));
            }
            mixer.plan = match (&fade, mixer.incoming.as_ref()) {
                (Some((song, f)), Some(incoming))
                    if incoming.sources.first().map(|s| s.song.id.as_str()) == Some(song.id.as_str()) =>
                {
                    Some(FadePlan {
                        outgoing_serial,
                        incoming_id: song.id.clone(),
                        overlap: f.overlap,
                        beats: f.beats.clone(),
                    })
                }
                _ => None,
            };
            true
        });
        if !applied {
            released = new_tail.into_iter().chain(new_incoming).collect();
        } else if !new_tail.is_empty() || !new_incoming.is_empty() {
            self.state.lock().unwrap().tail_changed_at = upcoming_edited.then(std::time::Instant::now);
        }
        for source in released {
            source.cancel();
        }
        self.start_ahead();
    }

    /// The mixer may have moved on -- a gapless join, a fade -- before the timeline says it
    /// has been heard. Planning starts from the track it is actually on.
    fn align_window(&self) {
        let actual = self.with_mixer(|mixer| {
            mixer
                .active
                .as_ref()
                .and_then(|v| v.sources.first())
                .map(|s| (s.song.id.clone(), s.serial))
        });
        let Some((id, serial)) = actual else { return };
        let mut state = self.state.lock().unwrap();
        if serial == state.window_serial {
            return;
        }
        if let Some(index) = state.window.iter().skip(1).position(|s| s.id == id).map(|i| i + 1) {
            state.window.drain(..index);
            state.window_serial = serial;
        }
    }

    /// The first song plus every following song reached without a fade.
    fn gapless_run(&self, songs: &[Song]) -> Vec<Song> {
        let Some(first) = songs.first() else {
            return Vec::new();
        };
        let mut run = vec![first.clone()];
        let mut previous = first;
        for song in &songs[1..] {
            if self.policy.transition(previous, song).is_some() {
                break;
            }
            run.push(song.clone());
            previous = song;
        }
        run
    }

    /// Starts the decoders of whatever plays next once it is near: the gapless follower and
    /// the track a fade brings in. A local file at once (it costs a few milliseconds and no
    /// network); a stream once the current track is safely buffered, so the two do not
    /// compete while the current one opens.
    fn start_ahead(&self) {
        let (current, follower, incoming, trigger) = self.with_mixer(|mixer| {
            let active = mixer.active.as_ref();
            (
                active.and_then(|v| v.sources.first().cloned()),
                active.and_then(|v| v.sources.get(1).cloned()),
                mixer.incoming.as_ref().and_then(|v| v.sources.first().cloned()),
                mixer
                    .plan
                    .as_ref()
                    .map(|p| p.beats.as_ref().map(|b| b.start).unwrap_or(0.0)),
            )
        });
        let Some(current) = current else { return };
        current.start();
        let position = current.position();
        let remaining = if current.duration() > 0.0 {
            current.duration() - position
        } else {
            0.0
        };
        let settled = current.is_ready() || position > START_AFTER;
        let tail_age = self.state.lock().unwrap().tail_changed_at.map(|at| at.elapsed());
        if let Some(follower) = follower
            && starts_now(follower.location.is_local, remaining, settled, tail_age)
        {
            follower.start();
        }
        if let Some(incoming) = incoming {
            let due = trigger
                .map(|t| if t > 0.0 { t - position } else { remaining })
                .unwrap_or(remaining);
            if starts_now(incoming.location.is_local, due, settled, tail_age) {
                incoming.start();
            }
        }
    }

    // MARK: Transport

    fn play(self: &Arc<Self>) {
        self.state.lock().unwrap().wants_to_play = true;
        self.start_ahead();
        self.backend.set_playing(true);
        self.start_ticking();
    }

    fn pause(&self) {
        self.state.lock().unwrap().wants_to_play = false;
        self.backend.set_playing(false);
        self.stop_ticking();
        // Finishing the fade rather than freezing it: a resume should not bring back a track
        // that was on its way out.
        let mut released = Vec::new();
        self.backend.with_rendering_held(false, &mut || {
            let mut mixer = self.mixer.lock().unwrap();
            for voice in mixer.fading.drain(..) {
                released.extend(voice.sources);
            }
            mixer.settle_tempo();
        });
        for s in released {
            s.cancel();
        }
    }

    fn seek(&self, seconds: f64) {
        let mut released = Vec::new();
        self.backend.with_rendering_held(true, &mut || {
            let mut mixer = self.mixer.lock().unwrap();
            for voice in mixer.fading.drain(..) {
                released.extend(voice.sources);
            }
            mixer.settle_tempo();
            let Some(source) = mixer.active.as_ref().and_then(|v| v.sources.first().cloned()) else {
                return;
            };
            source.seek(seconds);
            mixer.timeline.reset();
            let at = mixer.written_frames;
            mixer.timeline.append(at, Some(&source), seconds, 0.0);
        });
        for s in released {
            s.cancel();
        }
        self.state.lock().unwrap().elapsed = seconds;
    }

    fn stop(&self) {
        {
            let mut state = self.state.lock().unwrap();
            state.wants_to_play = false;
        }
        self.backend.set_playing(false);
        self.stop_ticking();
        let mut released = Vec::new();
        self.backend.with_rendering_held(true, &mut || {
            let mut mixer = self.mixer.lock().unwrap();
            released = mixer.all_sources();
            mixer.active = None;
            mixer.incoming = None;
            mixer.fading.clear();
            mixer.plan = None;
            mixer.released.clear();
            mixer.timeline.reset();
        });
        for s in released {
            s.cancel();
        }
        let mut state = self.state.lock().unwrap();
        state.window.clear();
        state.heard_serial = 0;
        state.window_serial = 0;
        state.elapsed = 0.0;
        state.duration = 0.0;
        state.is_buffering = false;
    }

    // MARK: Time

    fn tick(self: &Arc<Self>) {
        let latency = self.backend.latency();
        let (heard, notes, released, current) = self.with_mixer(|mixer| {
            let frame = mixer.written_frames - (latency * mixer.rate as f64) as i64;
            let heard = mixer.heard(frame);
            let notes = std::mem::take(&mut mixer.notes);
            let released = std::mem::take(&mut mixer.released);
            let current = mixer.active.as_ref().and_then(|v| v.sources.first().cloned());
            (heard, notes, released, current)
        });
        // Before the move past it is reported, so the controller hears why first.
        for source in &released {
            if source.could_not_open() {
                self.send(PlayerEvent::CouldNotOpen(source.song.id.clone(), true));
            }
            source.cancel();
        }
        for note in notes {
            log::record("fades", &note);
        }
        self.start_ahead();
        let Some(heard) = heard else { return };
        let mut advanced: Option<Option<String>> = None;
        {
            let mut state = self.state.lock().unwrap();
            if heard.serial != state.heard_serial {
                state.heard_serial = heard.serial;
                // A source other than the window's first is a later song.
                if heard.serial != state.window_serial
                    && let Some(song_id) = &heard.song_id
                    && let Some(index) = state
                        .window
                        .iter()
                        .skip(1)
                        .position(|s| &s.id == song_id)
                        .map(|i| i + 1)
                {
                    state.window.drain(..index);
                    state.window_serial = heard.serial;
                }
                state.duration = match &current {
                    Some(c) if c.serial == heard.serial => c.duration(),
                    _ => state.window.first().and_then(|s| s.duration).unwrap_or(0) as f64,
                };
                state.elapsed = heard.position;
                advanced = Some(heard.song_id.clone());
            }
        }
        if let Some(song_id) = advanced {
            self.send(PlayerEvent::Advanced(song_id));
            // A step moves the window, so the next transition needs planning.
            self.rebuild_tail(false);
            return;
        }
        if heard.song_id.is_none() {
            // Nothing loaded is not buffering, whatever was asked for.
            self.state.lock().unwrap().is_buffering = false;
            return;
        }
        let (tick, unreachable) = {
            let mut state = self.state.lock().unwrap();
            let moved = (heard.position - state.elapsed).abs() > 0.0001;
            state.elapsed = heard.position;
            if let Some(c) = &current
                && c.serial == heard.serial
            {
                let known = c.duration();
                if known > 0.0 {
                    state.duration = known;
                }
            }
            state.is_buffering = state.wants_to_play && !heard.is_moving;
            let tick =
                (state.wants_to_play || moved).then_some((state.elapsed, state.wants_to_play && heard.is_moving));
            // Reported once what is heard has reached the held track.
            let unreachable = match &current {
                Some(c) if c.serial == heard.serial && c.is_unreachable() && state.reported_unreachable != c.serial => {
                    state.reported_unreachable = c.serial;
                    Some(c.song.id.clone())
                }
                _ => None,
            };
            (tick, unreachable)
        };
        if let Some((elapsed, moving)) = tick {
            self.send(PlayerEvent::Tick(elapsed, moving));
        }
        if let Some(id) = unreachable {
            self.send(PlayerEvent::Unreachable(id));
        }
    }
}

fn common_prefix(present: &[String], desired: &[Song]) -> usize {
    present.iter().zip(desired).take_while(|(p, d)| **p == d.id).count()
}

impl AudioOutput for QueueOutput {
    fn elapsed(&self) -> f64 {
        self.core.state.lock().unwrap().elapsed
    }

    fn duration(&self) -> f64 {
        self.core.state.lock().unwrap().duration
    }

    fn is_buffering(&self) -> bool {
        self.core.state.lock().unwrap().is_buffering
    }

    fn holds_current(&self) -> bool {
        self.core.with_mixer(|m| {
            m.active
                .as_ref()
                .and_then(|v| v.sources.first())
                .is_some_and(|s| !s.did_fail())
        })
    }

    fn reused_waiting(&self) -> bool {
        self.core.state.lock().unwrap().reused_waiting
    }

    fn start_report(&self) -> Option<String> {
        self.core.with_mixer(|m| {
            m.active
                .as_ref()
                .and_then(|v| v.sources.first())
                .map(|s| s.start_report())
        })
    }

    fn playing_format(&self) -> Option<PlayingFormat> {
        let latency = self.core.backend.latency();
        self.core.with_mixer(|m| {
            let (source, converted) = m.active.as_ref()?.sources.first()?.format()?;
            Some(PlayingFormat {
                source,
                converted,
                output_rate: m.rate,
                latency,
                crossfading: !m.fading.is_empty(),
                fade_planned: m.plan.as_ref().map(|plan| plan.overlap),
                speed: m.speed,
                volume: m.volume,
            })
        })
    }

    fn set_volume(&mut self, volume: f32) {
        self.core.with_mixer(|m| m.volume = volume);
    }

    fn set_rate(&mut self, rate: f32) {
        self.core.with_mixer(|m| m.speed = rate as f64);
    }

    fn load(&mut self, window: &[Song], start_at: f64) {
        self.core.load(window, start_at);
    }

    fn update_upcoming(&mut self, songs: &[Song]) {
        {
            let mut state = self.core.state.lock().unwrap();
            let Some(current) = state.window.first().cloned() else {
                return;
            };
            state.window = std::iter::once(current).chain(songs.iter().cloned()).collect();
        }
        self.core.rebuild_tail(true);
    }

    fn refresh_transitions(&mut self) {
        self.core.rebuild_tail(false);
    }

    fn source_changed(&mut self, song_id: &str) {
        {
            let state = self.core.state.lock().unwrap();
            // Too close to the end: the next track is already buffered for its join.
            if state.duration > 0.0 && state.duration - state.elapsed < 20.0 {
                return;
            }
        }
        let mut released = Vec::new();
        self.core.with_mixer(|mixer| {
            let Some(active) = mixer.active.as_mut() else {
                return;
            };
            let waiting = active
                .sources
                .iter()
                .skip(1)
                .chain(mixer.incoming.iter().flat_map(|v| v.sources.iter()));
            if !waiting.clone().any(|s| s.song.id == song_id) {
                return;
            }
            released.extend(active.sources.drain(1..));
            if let Some(incoming) = mixer.incoming.take() {
                released.extend(incoming.sources);
            }
            mixer.plan = None;
        });
        if released.is_empty() {
            return;
        }
        for s in released {
            s.cancel();
        }
        self.core.rebuild_tail(false);
    }

    fn play(&mut self) {
        self.core.play();
    }

    fn pause(&mut self) {
        self.core.pause();
    }

    fn seek(&mut self, seconds: f64) {
        self.core.seek(seconds);
    }

    fn stop(&mut self) {
        self.core.stop();
    }

    fn replace_players(&mut self) {}

    fn set_spectrum_sink(&mut self, sink: Option<Arc<Mutex<SampleBuffer>>>) {
        // The mixer writes through a lock it only ever tries, so the visualiser reading it
        // never makes the sound wait.
        self.set_spectrum(sink);
    }
}

impl QueueOutput {
    /// Where the mixer copies what plays, for the visualiser.
    pub fn set_spectrum(&self, buffer: Option<Arc<Mutex<SampleBuffer>>>) {
        self.core.with_mixer(|m| m.spectrum = buffer);
    }
}
