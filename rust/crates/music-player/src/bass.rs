//! A beat-matched fade plays one bass line at a time: two at once turn to mud. The outgoing track
//! keeps the bass at full level, and it changes hands on a bar: the first from the middle of the fade
//! on at which the incoming one's is about as strong, or before that when the outgoing one's is gone.

use std::f32::consts::FRAC_PI_2;

use crate::beatmatch::{BEATS_PER_BAR, Plan};

const CROSSOVER: f32 = 180.0;
const SHELF_DAMPING: f32 = std::f32::consts::SQRT_2;
const SECTIONS: usize = 2;
const REMOVED: f32 = 0.016;
/// Undoes the fade's own curve for the bass, down to a third of the way in.
const MAXIMUM_LIFT: f32 = 3.0;
const ABOUT_AS_STRONG: f64 = 0.5;
const FAR_STRONGER: f64 = 4.0;
const FRAMES_PER_STEP: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side {
    Gives,
    Takes,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Timing {
    beat: f64,
    bar: i64,
    bars: i64,
}

impl Timing {
    pub fn new(plan: &Plan, fade_frames: usize) -> Timing {
        Timing {
            beat: fade_frames as f64 / plan.beats.max(1) as f64,
            bar: 1,
            bars: (plan.beats / BEATS_PER_BAR).max(1),
        }
    }

    fn length(&self) -> usize {
        (self.beat / 2.0).max(1.0) as usize
    }

    fn bar_frames(&self) -> f64 {
        self.beat * BEATS_PER_BAR as f64
    }

    pub fn frames_until_next(&self, gives: &Handover) -> Option<usize> {
        let next = (self.bar as f64 * self.bar_frames()) as usize;
        gives
            .changes_at
            .is_none()
            .then(|| next.saturating_sub(self.length()).saturating_sub(gives.done))
    }

    pub fn decide(&mut self, gives: &mut Handover, takes: &mut Handover) {
        let wanted = if self.bar * 2 < self.bars {
            FAR_STRONGER
        } else {
            ABOUT_AS_STRONG
        };
        if takes.heard >= gives.heard * wanted || self.bar >= self.bars {
            gives.changes_at = Some(gives.done);
            takes.take_now();
        } else {
            self.bar += 1;
        }
    }
}

pub struct Handover {
    side: Side,
    length: usize,
    changes_at: Option<usize>,
    done: usize,
    tuning: f32,
    forgets: f64,
    heard: f64,
    channels: [[Shelf; SECTIONS]; 2],
}

impl Handover {
    pub fn new(side: Side, timing: &Timing, rate: u32) -> Handover {
        Handover {
            side,
            length: timing.length(),
            changes_at: None,
            done: 0,
            tuning: (std::f32::consts::PI * CROSSOVER / rate as f32).tan(),
            forgets: 2.0 / timing.bar_frames().max(1.0),
            heard: 0.0,
            channels: Default::default(),
        }
    }

    pub fn take_now(&mut self) {
        self.changes_at.get_or_insert(self.done);
    }

    fn share(&self) -> f32 {
        let across = self.changes_at.map_or(0.0, |at| {
            (self.done.saturating_sub(at) as f32 / self.length as f32).min(1.0)
        });
        match self.side {
            Side::Gives => (across * FRAC_PI_2).cos(),
            Side::Takes => (across * FRAC_PI_2).sin(),
        }
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], fade_gain: impl Fn(usize) -> f32) {
        let mut at = 0;
        while at < left.len() {
            let end = (at + FRAMES_PER_STEP).min(left.len());
            let level = (self.share() / fade_gain(at).max(f32::EPSILON)).clamp(REMOVED, MAXIMUM_LIFT);
            let curve = Curve::new(level, self.tuning);
            let mut bass = 0.0;
            for (samples, sections) in [&mut left[at..end], &mut right[at..end]]
                .into_iter()
                .zip(&mut self.channels)
            {
                bass += sections[0].run(samples, &curve);
                for section in &mut sections[1..] {
                    section.run(samples, &curve);
                }
            }
            let share = ((end - at) as f64 * self.forgets).min(1.0);
            self.heard += (bass as f64 / (end - at) as f64 - self.heard) * share;
            self.done += end - at;
            at = end;
        }
    }

    pub fn skip(&mut self, frames: usize) {
        self.done += frames;
    }

    pub fn is_over(&self) -> bool {
        self.changes_at.is_some_and(|at| self.done > at + self.length)
    }
}

/// Andrew Simper's low shelf from a trapezoidal state variable filter: it stays quiet while its
/// level moves, and at a level of 1 passes its input through bit for bit.
struct Curve {
    a1: f32,
    a2: f32,
    a3: f32,
    m1: f32,
    m2: f32,
}

impl Curve {
    fn new(level: f32, tuning: f32) -> Curve {
        let a = level.powf(1.0 / (2.0 * SECTIONS as f32));
        let g = tuning / a.sqrt();
        let a1 = 1.0 / (1.0 + g * (g + SHELF_DAMPING));
        Curve {
            a1,
            a2: g * a1,
            a3: g * g * a1,
            m1: SHELF_DAMPING * (a - 1.0),
            m2: a * a - 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Shelf {
    first: f32,
    second: f32,
}

impl Shelf {
    fn run(&mut self, samples: &mut [f32], curve: &Curve) -> f32 {
        let mut bass = 0.0;
        for sample in samples {
            let v3 = *sample - self.second;
            let v1 = curve.a1 * self.first + curve.a2 * v3;
            let v2 = self.second + curve.a2 * self.first + curve.a3 * v3;
            self.first = 2.0 * v1 - self.first;
            self.second = 2.0 * v2 - self.second;
            bass += v2 * v2;
            *sample += curve.m1 * v1 + curve.m2 * v2;
        }
        bass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const BEAT: usize = RATE as usize / 2;

    fn plan(beats: i64) -> Plan {
        Plan {
            start: 0.0,
            outgoing_duration: beats as f64 * 0.5,
            rate: 1.0,
            ease_out: 4.0,
            beats,
            cut: 0.0,
            at_section_start: false,
            on_the_bar: true,
        }
    }

    struct Pair {
        timing: Timing,
        gives: Handover,
        takes: Handover,
        frame: usize,
    }

    impl Pair {
        fn new(beats: i64) -> Pair {
            let timing = Timing::new(&plan(beats), BEAT * beats as usize);
            Pair {
                gives: Handover::new(Side::Gives, &timing, RATE),
                takes: Handover::new(Side::Takes, &timing, RATE),
                timing,
                frame: 0,
            }
        }

        /// The loudest each side was over the last half beat, in decibels.
        fn play(&mut self, beats: f64, gives: impl Fn(f32) -> f32, takes: impl Fn(f32) -> f32) -> (f32, f32) {
            let until = self.frame + (BEAT as f64 * beats) as usize;
            let mut heard = (Vec::new(), Vec::new());
            while self.frame < until {
                let due = self.timing.frames_until_next(&self.gives);
                if due == Some(0) {
                    self.timing.decide(&mut self.gives, &mut self.takes);
                    continue;
                }
                let count = due.unwrap_or(512).min(512).min(until - self.frame);
                for (side, tone, kept) in [
                    (&mut self.gives, &gives as &dyn Fn(f32) -> f32, &mut heard.0),
                    (&mut self.takes, &takes, &mut heard.1),
                ] {
                    let mut left: Vec<f32> = (0..count)
                        .map(|i| tone((self.frame + i) as f32 / RATE as f32))
                        .collect();
                    let mut right = left.clone();
                    side.process(&mut left, &mut right, |_| 1.0);
                    assert_eq!(left, right);
                    kept.extend(left);
                }
                self.frame += count;
            }
            let loudest = |x: &[f32]| {
                let tail = &x[x.len() - BEAT / 2..];
                20.0 * tail.iter().fold(1e-6f32, |m, v| m.max(v.abs())).log10()
            };
            (loudest(&heard.0), loudest(&heard.1))
        }
    }

    fn tone(hertz: f32) -> impl Fn(f32) -> f32 {
        move |t| (t * hertz * std::f32::consts::TAU).sin()
    }

    #[test]
    fn the_bass_changes_hands_on_the_middle_bar() {
        let mut pair = Pair::new(8);
        let (gives, takes) = pair.play(3.0, tone(50.0), tone(60.0));
        assert!(gives.abs() < 0.5 && takes < -25.0, "{gives} {takes}");
        let (gives, takes) = pair.play(2.0, tone(50.0), tone(60.0));
        assert!(gives < -25.0 && takes.abs() < 0.5, "{gives} {takes}");
    }

    #[test]
    fn it_waits_for_a_bass_to_hand_over_to() {
        let comes_in_at = |seconds: f32| move |t: f32| if t < seconds { 0.0 } else { tone(60.0)(t) };
        let mut pair = Pair::new(16);
        let (gives, _) = pair.play(9.5, tone(50.0), comes_in_at(4.6));
        assert!(gives.abs() < 0.5, "none on the middle bar: {gives}");
        let (gives, takes) = pair.play(4.0, tone(50.0), comes_in_at(4.6));
        assert!(gives < -25.0 && takes.abs() < 0.5, "{gives} {takes}");

        let mut pair = Pair::new(16);
        let (gives, _) = pair.play(15.0, tone(50.0), |_| 0.0);
        assert!(gives.abs() < 0.5, "never one: the outgoing track keeps it, {gives}");
    }

    #[test]
    fn a_bass_that_is_gone_is_not_waited_for() {
        let mut pair = Pair::new(16);
        let (_, takes) = pair.play(5.0, |_| 0.0, tone(60.0));
        assert!(takes.abs() < 0.5, "{takes}");
    }

    #[test]
    fn what_is_above_the_bass_stays() {
        let mut pair = Pair::new(8);
        for beats in [3.0, 2.0] {
            let (gives, takes) = pair.play(beats, tone(2_000.0), tone(3_000.0));
            assert!(gives.abs() < 0.5 && takes.abs() < 0.5, "{gives} {takes}");
        }
    }

    #[test]
    fn the_curve_of_the_fade_is_undone_for_the_bass() {
        let mut gives = Pair::new(8).gives;
        let mut left: Vec<f32> = (0..BEAT * 2).map(|i| tone(50.0)(i as f32 / RATE as f32)).collect();
        let mut right = left.clone();
        gives.process(&mut left, &mut right, |_| 0.707);
        let peak = left[BEAT..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak * 0.707 - 1.0).abs() < 0.05, "{peak}");
    }

    #[test]
    fn the_one_that_took_it_is_bit_exact_after() {
        let mut pair = Pair::new(8);
        pair.play(5.0, tone(50.0), tone(60.0));
        assert!(pair.takes.is_over());
        let before: Vec<f32> = (0..4_000).map(|i| ((i * 7919) % 1000) as f32 / 1000.0 - 0.5).collect();
        let (mut left, mut right) = (before.clone(), before.clone());
        pair.takes.process(&mut left, &mut right, |_| 1.0);
        assert_eq!(left, before);
    }
}
