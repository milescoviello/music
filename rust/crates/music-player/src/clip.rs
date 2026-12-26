//! The sound of one track going into the next, made by the same mixer that plays it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::mixer::{FadePlan, MixerState, Voice};
use crate::output::Fade;
use crate::source::TrackSource;

pub const LEVELS_PER_SECOND: u32 = 30;
const LEAD_SECONDS: f64 = 7.0;
const TAIL_SECONDS: f64 = 7.0;
const EDGE_SECONDS: f64 = 0.8;
const BLOCK: usize = 480;
const OPENING_PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub struct ClipSound {
    pub rate: u32,
    pub interleaved: Vec<f32>,
    pub outgoing_levels: Vec<f32>,
    pub incoming_levels: Vec<f32>,
    /// Seconds into the clip. The same twice for two tracks that join without a fade.
    pub overlap: (f64, f64),
}

impl ClipSound {
    pub fn seconds(&self) -> f64 {
        self.interleaved.len() as f64 / 2.0 / self.rate as f64
    }
}

pub fn record(outgoing: Arc<TrackSource>, incoming: Arc<TrackSource>, fade: Option<Fade>) -> Result<ClipSound, String> {
    let made = render(&outgoing, &incoming, fade);
    outgoing.cancel();
    incoming.cancel();
    made
}

fn render(outgoing: &Arc<TrackSource>, incoming: &Arc<TrackSource>, fade: Option<Fade>) -> Result<ClipSound, String> {
    let rate = outgoing.rate;
    outgoing.start();
    incoming.start();
    wait_until(outgoing, TrackSource::is_opened)?;
    wait_until(incoming, TrackSource::is_opened)?;
    let ends = outgoing.duration();
    let (starts, overlap) = match &fade {
        Some(Fade { beats: Some(beats), .. }) => (beats.start, beats.overlap()),
        Some(fade) => (ends - fade.overlap, fade.overlap),
        None => (ends, 0.0),
    };
    let begins = (starts - LEAD_SECONDS).max(0.0);
    outgoing.seek(begins);

    let mut mixer = MixerState::new(rate);
    let every = (rate / LEVELS_PER_SECOND) as usize;
    let metered = |sources: Vec<Arc<TrackSource>>| {
        let mut voice = Voice::new(sources);
        voice.meter = Some(Meter::new(every));
        voice
    };
    if let Some(fade) = fade {
        mixer.active = Some(metered(vec![outgoing.clone()]));
        mixer.incoming = Some(metered(vec![incoming.clone()]));
        mixer.plan = Some(FadePlan {
            outgoing_serial: outgoing.serial,
            incoming_id: incoming.song.id.clone(),
            overlap: fade.overlap,
            beats: fade.beats,
            plain_because: fade.plain_because,
        });
    } else {
        mixer.active = Some(metered(vec![outgoing.clone(), incoming.clone()]));
    }

    let seconds = starts - begins + overlap + TAIL_SECONDS;
    let frames = (seconds * rate as f64) as usize;
    let mut interleaved = Vec::with_capacity(frames * 2);
    let mut levels = (Vec::new(), Vec::new());
    let mut block = vec![0.0; BLOCK * 2];
    while interleaved.len() < frames * 2 {
        for source in [outgoing, incoming] {
            wait_until(source, TrackSource::is_ready)?;
        }
        mixer.render(&mut block, BLOCK);
        interleaved.extend_from_slice(&block);
        for (serial, meter) in mixer.meters() {
            let into = if serial == outgoing.serial {
                &mut levels.0
            } else {
                &mut levels.1
            };
            into.append(&mut meter.levels);
        }
    }
    interleaved.truncate(frames * 2);
    soften_edges(&mut interleaved, rate);
    let count = (seconds * LEVELS_PER_SECOND as f64) as usize;
    let (outgoing_levels, mut late) = levels;
    let before = count.saturating_sub(late.len());
    let mut incoming_levels = vec![0.0; before];
    incoming_levels.append(&mut late);
    Ok(ClipSound {
        rate,
        interleaved,
        outgoing_levels: resized(outgoing_levels, count),
        incoming_levels: resized(incoming_levels, count),
        overlap: (starts - begins, starts - begins + overlap),
    })
}

fn resized(mut levels: Vec<f32>, count: usize) -> Vec<f32> {
    levels.resize(count, 0.0);
    levels
}

fn wait_until(source: &TrackSource, ready: impl Fn(&TrackSource) -> bool) -> Result<(), String> {
    let began = Instant::now();
    while !ready(source) {
        if source.did_fail() || began.elapsed() > OPENING_PATIENCE {
            let why = source.failure().unwrap_or_else(|| "it did not open in time".into());
            return Err(format!("\u{201c}{}\u{201d}: {why}", source.song.title));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

fn soften_edges(interleaved: &mut [f32], rate: u32) {
    let frames = interleaved.len() / 2;
    let edge = ((EDGE_SECONDS * rate as f64) as usize).min(frames / 2);
    for frame in 0..edge {
        let gain = frame as f32 / edge as f32;
        for at in [frame, frames - 1 - frame] {
            interleaved[at * 2] *= gain;
            interleaved[at * 2 + 1] *= gain;
        }
    }
}

pub struct Meter {
    every: usize,
    frames: usize,
    power: f32,
    levels: Vec<f32>,
}

impl Meter {
    fn new(every: usize) -> Meter {
        Meter {
            every: every.max(1),
            frames: 0,
            power: 0.0,
            levels: Vec::new(),
        }
    }

    pub fn hear(&mut self, left: f32, right: f32) {
        self.power += (left * left + right * right) / 2.0;
        self.frames += 1;
        if self.frames == self.every {
            self.levels.push((self.power / self.every as f32).sqrt());
            (self.frames, self.power) = (0, 0.0);
        }
    }
}

#[cfg(test)]
mod tests;
