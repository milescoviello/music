use crate::dsp::svf::{Curve, Section, Tuning};

const LINES: usize = 8;
/// Seconds, no two with a common factor in samples: shared ones ring as a note.
const DELAYS: [f32; LINES] = [0.0211, 0.0277, 0.0317, 0.0389, 0.0427, 0.0481, 0.0529, 0.0583];
const DIFFUSERS: [f32; 2] = [0.0047, 0.0036];
const DIFFUSION: f32 = 0.6;
const BEFORE_THE_WALLS: f32 = 0.012;
const DECAY_SECONDS: f32 = 0.7;
const DAMPING_HERTZ: f32 = 5_500.0;
const LOWEST_HERTZ: f32 = 180.0;
const SILENT: f32 = 1e-6;
/// Longer than the longest delay, in which a sound is held without being heard.
const SECONDS_TO_BE_SURE: f32 = 0.3;

struct Delay {
    samples: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(seconds: f32, rate: f32) -> Delay {
        Delay {
            samples: vec![0.0; ((seconds * rate) as usize).max(1) | 1],
            at: 0,
        }
    }

    fn oldest(&self) -> f32 {
        self.samples[self.at]
    }

    fn push(&mut self, sample: f32) {
        self.samples[self.at] = sample;
        self.at = if self.at + 1 == self.samples.len() {
            0
        } else {
            self.at + 1
        };
    }
}

/// A feedback delay network: eight delays that feed each other through a Householder matrix.
pub struct Room {
    before: Delay,
    diffusers: [Delay; 2],
    lines: [Delay; LINES],
    keeps: [f32; LINES],
    damped: [f32; LINES],
    damping: f32,
    low_cut: Curve,
    low: Section,
    loudest: f32,
    forgets: f32,
}

impl Room {
    pub fn new(rate: f32) -> Room {
        let lines = DELAYS.map(|seconds| Delay::new(seconds, rate));
        let keeps = std::array::from_fn(|i| 10f32.powf(-3.0 * lines[i].samples.len() as f32 / (DECAY_SECONDS * rate)));
        Room {
            before: Delay::new(BEFORE_THE_WALLS, rate),
            diffusers: DIFFUSERS.map(|seconds| Delay::new(seconds, rate)),
            lines,
            keeps,
            damped: [0.0; LINES],
            damping: 1.0 - (-std::f32::consts::TAU * DAMPING_HERTZ / rate).exp(),
            low_cut: Curve::high_pass(Tuning::new(LOWEST_HERTZ, rate), 0.7),
            low: Section::default(),
            loudest: 0.0,
            forgets: SILENT.powf(1.0 / (SECONDS_TO_BE_SURE * rate)),
        }
    }

    pub fn is_silent(&self) -> bool {
        self.loudest < SILENT
    }

    /// Adds the room to what it hears, `level` of it.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], level: f32) {
        let mut loudest = self.loudest * self.forgets.powi(left.len() as i32);
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let mut heard = [(*l + *r) * 0.5];
            self.low.run(&mut heard, &self.low_cut);
            let mut x = self.before.oldest();
            self.before.push(heard[0]);
            for diffuser in &mut self.diffusers {
                let delayed = diffuser.oldest();
                let fed = x - DIFFUSION * delayed;
                diffuser.push(fed);
                x = delayed + DIFFUSION * fed;
            }
            let mut out = [0.0; LINES];
            for (i, line) in self.lines.iter().enumerate() {
                self.damped[i] += self.damping * (line.oldest() - self.damped[i]);
                out[i] = self.damped[i] * self.keeps[i];
            }
            let shared = out.iter().sum::<f32>() * (2.0 / LINES as f32);
            for (line, y) in self.lines.iter_mut().zip(out) {
                line.push(x + y - shared);
            }
            let wet_left = out[0] - out[1] + out[2] - out[3] + out[4] - out[5] + out[6] - out[7];
            let wet_right = out[0] + out[1] - out[2] - out[3] + out[4] + out[5] - out[6] - out[7];
            loudest = loudest.max(wet_left.abs()).max(wet_right.abs()).max(heard[0].abs());
            *l += wet_left * level;
            *r += wet_right * level;
        }
        self.loudest = loudest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_rings_out_in_under_a_second_and_differs_between_the_ears() {
        let mut room = Room::new(48_000.0);
        let mut left = vec![0.0; 72_000];
        left[0] = 1.0;
        let mut right = left.clone();
        room.process(&mut left, &mut right, 1.0);
        let energy = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>();
        assert_eq!(
            (left[0], right[0]),
            (1.0, 1.0),
            "the sound itself comes first, untouched"
        );
        assert!(left[1..500].iter().all(|v| *v == 0.0));
        let early = energy(&left[500..10_000]);
        assert!(early > 0.05, "{early}");
        assert!(energy(&left[38_000..48_000]) < early * 1e-5, "it has died away");
        assert_ne!(left[2_000..9_000], right[2_000..9_000]);
    }

    #[test]
    fn it_knows_when_it_is_silent() {
        let mut room = Room::new(48_000.0);
        let (mut left, mut right) = (vec![0.5; 4_800], vec![0.5; 4_800]);
        room.process(&mut left, &mut right, 0.2);
        assert!(!room.is_silent());
        for _ in 0..40 {
            left.fill(0.0);
            right.fill(0.0);
            room.process(&mut left, &mut right, 0.2);
        }
        assert!(room.is_silent());
    }
}
