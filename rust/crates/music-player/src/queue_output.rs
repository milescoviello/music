use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use music_core::models::Song;

use crate::backend::Backend;
use crate::log;
use crate::mixer::{FadePlan, MixerState, Voice};
use crate::output::{AudioOutput, Fade, PlayerEvent, PlayingFormat, Policy};
use crate::sample_buffer::SampleBuffer;
use crate::source::TrackSource;

mod ahead;
use ahead::{START_AFTER, starts_now};
mod recovery;
mod upcoming;
use recovery::RenderWatch;

struct State {
    window: Vec<Song>,
    wants_to_play: bool,
    volume: f32,
    elapsed: f64,
    duration: f64,
    is_buffering: bool,
    is_beat_matching: bool,
    heard_serial: u64,
    window_serial: u64,
    reported_unreachable: u64,
    reused_waiting: bool,
    ticking: bool,
    stop_ticking_at: Option<Instant>,
    tail_changed_at: Option<Instant>,
    /// The next song when it plays at another rate: a card runs at one at a time, so it is put on
    /// afresh when this one ends.
    waiting_apart: Option<Arc<TrackSource>>,
    render_watch: RenderWatch,
}

struct Core {
    backend: Arc<dyn Backend>,
    mixer: Arc<Mutex<MixerState>>,
    policy: Arc<dyn Policy>,
    events: Sender<PlayerEvent>,
    state: Mutex<State>,
    restarting: Arc<AtomicBool>,
    alive: AtomicBool,
}

pub struct QueueOutput {
    core: Arc<Core>,
}

impl QueueOutput {
    pub fn new(backend: Arc<dyn Backend>, policy: Arc<dyn Policy>, events: Sender<PlayerEvent>) -> Self {
        let mut mixer = MixerState::new(backend.rate());
        mixer.sound_settings = policy.sound_settings();
        mixer.set_rate(backend.rate());
        let mixer = Arc::new(Mutex::new(mixer));
        let for_render = mixer.clone();
        backend.set_render(Box::new(move |buffer, frames| {
            if let Ok(mut mixer) = for_render.lock() {
                mixer.render(buffer, frames);
            }
        }));
        let for_can_make = mixer.clone();
        backend.set_can_make(Box::new(move |frames| {
            for_can_make.lock().is_ok_and(|mixer| mixer.can_make(frames))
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
                is_beat_matching: false,
                volume: 1.0,
                heard_serial: 0,
                window_serial: 0,
                reported_unreachable: 0,
                reused_waiting: false,
                ticking: false,
                stop_ticking_at: None,
                tail_changed_at: None,
                waiting_apart: None,
                render_watch: RenderWatch::new(Instant::now()),
            }),
            restarting: Arc::default(),
            alive: AtomicBool::new(true),
        });
        QueueOutput { core }
    }

    pub fn rate(&self) -> u32 {
        self.core.backend.rate()
    }

    pub fn tick(&self) {
        self.tick_at(Instant::now());
    }

    pub fn tick_at(&self, now: Instant) {
        self.core.tick(now);
    }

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

    fn make_source(&self, song: &Song, rate: u32) -> Option<Arc<TrackSource>> {
        let location = self.policy.locate(song)?;
        let chain = self.policy.make_chain(song);
        Some(TrackSource::new(song.clone(), location, rate, chain))
    }

    fn send(&self, event: PlayerEvent) {
        let _ = self.events.send(event);
    }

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
                core.tick(Instant::now());
                let mut state = core.state.lock().unwrap();
                if let Some(at) = state.stop_ticking_at
                    && at.elapsed() >= Duration::from_secs(2)
                    && !state.wants_to_play
                {
                    state.ticking = false;
                    state.stop_ticking_at = None;
                    return;
                }
            }
        });
    }

    fn stop_ticking(&self) {
        let mut state = self.state.lock().unwrap();
        if state.ticking {
            state.stop_ticking_at = Some(Instant::now());
        }
    }

    fn is_made_past_what_is_heard(&self) -> bool {
        let heard = self.state.lock().unwrap().heard_serial;
        let making = self.with_mixer(|mixer| Some(mixer.active.as_ref()?.sources.first()?.serial));
        self.backend.is_sending_ahead() && heard != 0 && making != Some(heard)
    }

    fn is_making_other_than(&self, next: Option<&Song>) -> bool {
        self.with_mixer(|mixer| {
            let making = mixer.active.as_ref().and_then(|voice| voice.sources.first());
            making.map(|source| &source.song.id) != next.map(|song| &song.id)
        })
    }

    fn set_volume(&self, volume: f32) {
        self.state.lock().unwrap().volume = volume;
        let is_on_output = self.backend.set_gain(volume);
        self.with_mixer(|mixer| {
            mixer.volume = if is_on_output { 1.0 } else { volume };
            mixer.shows_spectrum = !is_on_output;
        });
    }

    fn load(self: &Arc<Self>, songs: &[Song], start_at: f64) {
        let volume = self.state.lock().unwrap().volume;
        self.set_volume(volume);
        let waiting_apart = {
            let mut state = self.state.lock().unwrap();
            state.window = songs.to_vec();
            state.waiting_apart.take()
        };
        let rate = self.backend.open_for(songs.first().and_then(own_rate));
        let waiting = songs.first().and_then(|song| {
            self.with_mixer(|mixer| {
                let next_in_active = mixer.active.as_ref().and_then(|v| v.sources.get(1).cloned());
                let next_incoming = mixer.incoming.as_ref().and_then(|v| v.sources.first().cloned());
                [next_in_active, next_incoming, waiting_apart.clone()]
                    .into_iter()
                    .flatten()
                    .find(|s| s.song.id == song.id && s.rate == rate && !s.did_fail() && s.position() < 0.05)
            })
        });
        let reused = waiting.is_some();
        let first = match (songs.first(), waiting) {
            (_, Some(source)) => source,
            (Some(song), None) => match self.make_source(song, rate) {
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
                .chain(waiting_apart.clone())
                .filter(|s| !Arc::ptr_eq(s, &first_for_mixer))
                .collect();
            if mixer.rate != rate {
                mixer.set_rate(rate);
            }
            mixer.active = Some(Voice::new(vec![first_for_mixer.clone()]));
            mixer.incoming = None;
            mixer.fading.clear();
            mixer.settle_tempo();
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

    fn seek(self: &Arc<Self>, seconds: f64) {
        if self.is_made_past_what_is_heard() {
            let window = self.state.lock().unwrap().window.clone();
            self.load(&window, seconds);
            return;
        }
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
            mixer.settle_tempo();
            mixer.plan = None;
            mixer.released.clear();
            mixer.timeline.reset();
        });
        for s in released {
            s.cancel();
        }
        let mut state = self.state.lock().unwrap();
        if let Some(apart) = state.waiting_apart.take() {
            apart.cancel();
        }
        state.window.clear();
        state.heard_serial = 0;
        state.window_serial = 0;
        state.elapsed = 0.0;
        state.duration = 0.0;
        state.is_buffering = false;
    }

    fn restart_if_stopped(&self, now: Instant) {
        let (written, ready) = self.with_mixer(|mixer| {
            let current = mixer.active.as_ref().and_then(|v| v.sources.first());
            (mixer.written_frames, current.is_some_and(|s| s.is_ready()))
        });
        let stopped = {
            let mut state = self.state.lock().unwrap();
            let should_render = state.wants_to_play && ready;
            state.render_watch.stopped_for(now, written, should_render)
        };
        if let Some(stopped) = stopped {
            recovery::restart(&self.backend, &self.restarting, stopped);
        }
    }

    fn tick(self: &Arc<Self>, now: Instant) {
        self.restart_if_stopped(now);
        let latency = self.backend.latency();
        let (heard, notes, released, current, matching) = self.with_mixer(|mixer| {
            let frame = mixer.written_frames - (latency * mixer.rate as f64) as i64;
            let heard = mixer.heard(frame);
            let notes = std::mem::take(&mut mixer.notes);
            let released = std::mem::take(&mut mixer.released);
            let current = mixer.active.as_ref().and_then(|v| v.sources.first().cloned());
            (heard, notes, released, current, mixer.is_beat_matching(frame))
        });
        for source in &released {
            if source.could_not_open() {
                self.send(PlayerEvent::CouldNotOpen(source.song.id.clone(), true));
            }
            source.cancel();
        }
        for note in notes {
            log::record("fades", &note);
        }
        self.state.lock().unwrap().is_beat_matching = matching;
        self.start_ahead();
        let Some(heard) = heard else { return };
        let mut advanced: Option<Option<String>> = None;
        {
            let mut state = self.state.lock().unwrap();
            if heard.serial != state.heard_serial {
                state.heard_serial = heard.serial;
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
            self.rebuild_tail(false);
            return;
        }
        if heard.song_id.is_none() {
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

fn own_rate(song: &Song) -> Option<u32> {
    song.sampling_rate
        .and_then(|rate| u32::try_from(rate).ok())
        .filter(|rate| *rate > 0)
}

impl AudioOutput for QueueOutput {
    fn elapsed(&self) -> f64 {
        self.core.state.lock().unwrap().elapsed
    }

    fn duration(&self) -> f64 {
        self.core.state.lock().unwrap().duration
    }

    fn is_beat_matching(&self) -> bool {
        self.core.state.lock().unwrap().is_beat_matching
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
                fade_planned: m.plan.clone(),
                speed: m.speed,
                volume: m.volume,
            })
        })
    }

    fn set_volume(&mut self, volume: f32) {
        self.core.set_volume(volume);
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
        if self.core.is_made_past_what_is_heard() && self.core.is_making_other_than(songs.first()) {
            let (window, elapsed) = {
                let state = self.core.state.lock().unwrap();
                (state.window.clone(), state.elapsed)
            };
            self.core.load(&window, elapsed);
            return;
        }
        self.core.rebuild_tail(true);
    }

    fn refresh_transitions(&mut self) {
        self.core.rebuild_tail(false);
    }

    fn source_changed(&mut self, song_id: &str) {
        {
            let state = self.core.state.lock().unwrap();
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
        self.set_spectrum(sink);
    }
}

impl QueueOutput {
    pub fn set_spectrum(&self, buffer: Option<Arc<Mutex<SampleBuffer>>>) {
        self.core.backend.set_spectrum(buffer.clone());
        self.core.with_mixer(|m| m.spectrum = buffer);
    }
}
