use std::sync::Arc;

use super::chain::Limiter;
use super::params::DspStore;
use super::svf::{Curve, Section, Tuning};

mod room;

use room::Room;

const FRAMES_PER_STEP: usize = 64;
const SECONDS_TO_CHANGE: f32 = 0.05;

const SHIMMER_HERTZ: f32 = 8_500.0;
const SHIMMER_DECIBELS: f32 = 6.0;
const DEPTH_HERTZ: f32 = 58.0;
const DEPTH_DECIBELS: f32 = 6.0;
/// Taken out where a boosted kick drum turns boxy.
const BOX_HERTZ: f32 = 280.0;
const BOX_DECIBELS: f32 = -2.0;
const STAGE_HERTZ: f32 = 250.0;
const STAGE_WIDTH: f32 = 0.8;
const ROOM_LEVEL: f32 = 0.3;

const ENERGY_REACHES: f32 = -14.0;
const ENERGY_SHARE: f32 = 0.35;
const ENERGY_DECIBELS: f32 = 6.0;
const ENERGY_LEAVES: f32 = -55.0;
const ENERGY_RISES: f32 = 0.4;
const ENERGY_FALLS: f32 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnhancementPart {
    Shimmer,
    Room,
    Stage,
    Depth,
    Energy,
}

impl EnhancementPart {
    pub const ALL: [EnhancementPart; 5] = [
        EnhancementPart::Shimmer,
        EnhancementPart::Room,
        EnhancementPart::Stage,
        EnhancementPart::Depth,
        EnhancementPart::Energy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            EnhancementPart::Shimmer => "shimmer",
            EnhancementPart::Room => "room",
            EnhancementPart::Stage => "stage",
            EnhancementPart::Depth => "depth",
            EnhancementPart::Energy => "energy",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            EnhancementPart::Shimmer => "Shimmer",
            EnhancementPart::Room => "Room",
            EnhancementPart::Stage => "Stage",
            EnhancementPart::Depth => "Depth",
            EnhancementPart::Energy => "Energy",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            EnhancementPart::Shimmer => "Air at the top end",
            EnhancementPart::Room => "A sense of space around the music",
            EnhancementPart::Stage => "Width between the left and the right",
            EnhancementPart::Depth => "Weight under the kick drum",
            EnhancementPart::Energy => "Quiet passages brought forward",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Enhancement {
    pub on: bool,
    pub shimmer: f32,
    pub room: f32,
    pub stage: f32,
    pub depth: f32,
    pub energy: f32,
}

impl Default for Enhancement {
    fn default() -> Self {
        Enhancement {
            on: false,
            shimmer: 0.4,
            room: 0.25,
            stage: 0.4,
            depth: 0.4,
            energy: 0.4,
        }
    }
}

impl Enhancement {
    pub fn is_heard(&self) -> bool {
        self.on && self.levels().iter().any(|level| *level > 0.0)
    }

    pub fn level(&self, part: EnhancementPart) -> f32 {
        match part {
            EnhancementPart::Shimmer => self.shimmer,
            EnhancementPart::Room => self.room,
            EnhancementPart::Stage => self.stage,
            EnhancementPart::Depth => self.depth,
            EnhancementPart::Energy => self.energy,
        }
    }

    pub fn set_level(&mut self, part: EnhancementPart, level: f32) {
        let held = match part {
            EnhancementPart::Shimmer => &mut self.shimmer,
            EnhancementPart::Room => &mut self.room,
            EnhancementPart::Stage => &mut self.stage,
            EnhancementPart::Depth => &mut self.depth,
            EnhancementPart::Energy => &mut self.energy,
        };
        *held = level.clamp(0.0, 1.0);
    }

    fn levels(&self) -> [f32; 5] {
        EnhancementPart::ALL.map(|part| self.level(part))
    }

    fn asked(&self) -> [f32; 5] {
        if self.on { self.levels() } else { [0.0; 5] }
    }
}

/// On the whole mix rather than on each track: a room does not stop between two songs.
pub struct Enhancer {
    settings: Arc<DspStore>,
    asked: [f32; 5],
    now: [f32; 5],
    follows: f32,
    limits: bool,
    limiter: Limiter,
    shimmer: Tuning,
    depth: Tuning,
    boxy: Tuning,
    stage: Curve,
    sections: [[Section; 3]; 2],
    side: Section,
    level: f32,
    lift: f32,
    steps_per_second: f32,
    room: Room,
}

impl Enhancer {
    pub fn new(settings: Arc<DspStore>, rate: u32) -> Enhancer {
        let rate = rate as f32;
        let steps_per_second = rate / FRAMES_PER_STEP as f32;
        Enhancer {
            settings,
            asked: [0.0; 5],
            now: [0.0; 5],
            follows: 1.0 - (-1.0 / (SECONDS_TO_CHANGE * steps_per_second)).exp(),
            limits: true,
            limiter: Limiter::new(rate as f64),
            shimmer: Tuning::new(SHIMMER_HERTZ, rate),
            depth: Tuning::new(DEPTH_HERTZ, rate),
            boxy: Tuning::new(BOX_HERTZ, rate),
            stage: Curve::high_pass(Tuning::new(STAGE_HERTZ, rate), 0.7),
            sections: Default::default(),
            side: Section::default(),
            level: 0.0,
            lift: 0.0,
            steps_per_second,
            room: Room::new(rate),
        }
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if let Some(settings) = self.settings.read_if_available() {
            self.asked = settings.enhancement.asked();
            self.limits = settings.limiter;
        }
        let is_off = self.asked == [0.0; 5] && self.now == [0.0; 5] && self.lift == 0.0;
        if is_off && self.room.is_silent() {
            return;
        }
        for (left, right) in left.chunks_mut(FRAMES_PER_STEP).zip(right.chunks_mut(FRAMES_PER_STEP)) {
            self.step(left, right);
        }
    }

    fn step(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (now, asked) in self.now.iter_mut().zip(self.asked) {
            *now += (asked - *now) * self.follows;
            if (asked - *now).abs() < 1e-4 {
                *now = asked;
            }
        }
        let [shimmer, room, stage, depth, energy] = self.now;
        let curves = [
            Curve::bell(self.depth, 0.8, DEPTH_DECIBELS * depth),
            Curve::bell(self.boxy, 0.9, BOX_DECIBELS * depth),
            Curve::high_shelf(self.shimmer, 0.6, SHIMMER_DECIBELS * shimmer),
        ];
        for (samples, sections) in [&mut *left, &mut *right].into_iter().zip(&mut self.sections) {
            for (section, curve) in sections.iter_mut().zip(&curves) {
                section.run(samples, curve);
            }
        }
        self.lift(left, right, energy);
        if stage > 0.0 {
            self.widen(left, right, stage * STAGE_WIDTH);
        }
        if room > 0.0 || !self.room.is_silent() {
            self.room.process(left, right, room * ROOM_LEVEL);
        }
        if self.limits {
            self.limiter.process(left, right);
        }
    }

    /// Raises what is quiet towards what is loud, and leaves silence and peaks alone.
    fn lift(&mut self, left: &mut [f32], right: &mut [f32], energy: f32) {
        let power = left.iter().chain(right.iter()).map(|v| v * v).sum::<f32>() / (2 * left.len()) as f32;
        self.level += (power - self.level) * self.toward(0.05);
        let heard = 10.0 * (self.level + 1e-12).log10();
        let wanted = if energy > 0.0 {
            let short = ((ENERGY_REACHES - heard) * ENERGY_SHARE).clamp(0.0, ENERGY_DECIBELS);
            short * ((heard - ENERGY_LEAVES) / 10.0).clamp(0.0, 1.0) * energy
        } else {
            0.0
        };
        let before = self.lift;
        let seconds = if wanted > before { ENERGY_RISES } else { ENERGY_FALLS };
        self.lift += (wanted - before) * self.toward(seconds);
        if self.lift.abs() < 1e-3 && wanted == 0.0 {
            self.lift = 0.0;
        }
        if before == 0.0 && self.lift == 0.0 {
            return;
        }
        let (from, to) = (10f32.powf(before / 20.0), 10f32.powf(self.lift / 20.0));
        let step = (to - from) / left.len() as f32;
        for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            let gain = from + step * (i + 1) as f32;
            *l *= gain;
            *r *= gain;
        }
    }

    fn toward(&self, seconds: f32) -> f32 {
        1.0 - (-1.0 / (seconds * self.steps_per_second)).exp()
    }

    /// Only above the bass, which loses its weight when it is not the same in both ears.
    fn widen(&mut self, left: &mut [f32], right: &mut [f32], width: f32) {
        let mut side = [0.0; FRAMES_PER_STEP];
        let side = &mut side[..left.len()];
        for (s, (l, r)) in side.iter_mut().zip(left.iter().zip(right.iter())) {
            *s = (l - r) * 0.5 * width;
        }
        self.side.run(side, &self.stage);
        for (s, (l, r)) in side.iter().zip(left.iter_mut().zip(right.iter_mut())) {
            *l += s;
            *r -= s;
        }
    }
}

#[cfg(test)]
mod tests;
