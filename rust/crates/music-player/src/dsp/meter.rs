//! Momentary loudness and Sweet Fades' ramps. (Swift: `LoudnessMeter`, `MomentaryLoudness`,
//! `LoudnessRamp`.)

/// Momentary loudness, after ITU-R BS.1770: K-weighted, 400 ms windows, measured every
/// 100 ms. What Sweet Fades reads a track's intro and outro with.
///
/// K-weighting is two filters — a shelf that adds 4 dB above ~1.5 kHz, roughly how the
/// head boosts presence, and a high-pass that ignores sub-bass — and it is what makes the
/// numbers LUFS rather than plain RMS, and so comparable with the server's ReplayGain.
pub const WINDOW: f64 = 0.4;
pub const HOP: f64 = 0.1;

/// One value per hop, in LUFS. `channels` are equal-length, non-interleaved.
pub fn momentary(channels: &[&[f32]], sample_rate: f64) -> Vec<f32> {
    if channels.is_empty() {
        return Vec::new();
    }
    let mut meter = match MomentaryLoudness::new(sample_rate, channels.len()) {
        Some(meter) => meter,
        None => return Vec::new(),
    };
    meter.add(channels);
    meter.finish()
}

/// Gated integrated loudness of whatever was measured: BS.1770's −70 LUFS absolute
/// gate, then a −10 LU relative one. Over a track's first and last seconds rather than
/// the whole thing, it is an estimate — used only when the server has no gain.
pub fn integrated(levels: &[f32]) -> Option<f64> {
    let audible: Vec<f64> = levels.iter().filter(|l| **l > -70.0).map(|l| *l as f64).collect();
    if audible.is_empty() {
        return None;
    }
    let mean_power: f64 = audible.iter().map(|l| 10f64.powf(*l / 10.0)).sum::<f64>() / audible.len() as f64;
    let gate = 10.0 * mean_power.log10() - 10.0;
    let kept: Vec<f64> = audible.iter().copied().filter(|l| *l > gate).collect();
    if kept.is_empty() {
        return None;
    }
    let kept_power: f64 = kept.iter().map(|l| 10f64.powf(*l / 10.0)).sum::<f64>() / kept.len() as f64;
    Some(10.0 * kept_power.log10())
}

/// `momentary` a block at a time, so a whole track can be measured in the memory of one
/// block rather than of the whole file: the seekbar draws a track's momentary loudness
/// from its first second to its last.
///
/// Fed in one piece or in many, the readings are the same, to the bit.
pub struct MomentaryLoudness {
    shelf: super::biquad::Biquad,
    high_pass: super::biquad::Biquad,
    window_frames: usize,
    hop_frames: usize,
    /// Each channel's filter state, carried from one block into the next.
    state: Vec<(f32, f32, f32, f32)>,
    /// Weighted power summed since the first frame, so a window is one subtraction.
    total: f64,
    frames: usize,
    next_start: usize,
    /// Windows begun and not yet full: where each starts, and the total there.
    open: Vec<(usize, f64)>,
    /// One block's weighted power, kept between blocks to save reallocating it.
    power: Vec<f64>,
    levels: Vec<f32>,
}

impl MomentaryLoudness {
    /// `None` for no channels or no sample rate, which measure nothing.
    pub fn new(sample_rate: f64, channels: usize) -> Option<Self> {
        if sample_rate <= 0.0 || channels == 0 {
            return None;
        }
        Some(Self {
            shelf: super::biquad::Biquad::high_shelf(1_500.0, 4.0, 1.0 / 2.0f64.sqrt(), sample_rate),
            high_pass: super::biquad::Biquad::high_pass(38.0, 0.5, sample_rate),
            window_frames: ((WINDOW * sample_rate) as usize).max(1),
            hop_frames: ((HOP * sample_rate) as usize).max(1),
            state: vec![(0.0, 0.0, 0.0, 0.0); channels],
            total: 0.0,
            frames: 0,
            next_start: 0,
            open: Vec::new(),
            power: Vec::new(),
            levels: Vec::new(),
        })
    }

    /// The next frames of every channel, equal-length and non-interleaved.
    pub fn add(&mut self, channels: &[&[f32]]) {
        let Some(length) = channels.first().map(|c| c.len()) else {
            return;
        };
        if length == 0 {
            return;
        }
        if self.power.len() < length {
            self.power = vec![0.0; length];
        }
        self.power.iter_mut().take(length).for_each(|p| *p = 0.0);

        // Squared, weighted samples summed across channels (equal channel weights: front
        // left and right, which is everything this app will meet).
        for (channel, samples) in channels.iter().take(self.state.len()).enumerate() {
            let (mut z0, mut z1, mut z2, mut z3) = self.state[channel];
            for index in 0..length.min(samples.len()) {
                let x = samples[index];
                let y1 = self.shelf.b0 * x + z0;
                z0 = self.shelf.b1 * x - self.shelf.a1 * y1 + z1;
                z1 = self.shelf.b2 * x - self.shelf.a2 * y1;
                let y2 = self.high_pass.b0 * y1 + z2;
                z2 = self.high_pass.b1 * y1 - self.high_pass.a1 * y2 + z3;
                z3 = self.high_pass.b2 * y1 - self.high_pass.a2 * y2;
                self.power[index] += (y2 * y2) as f64;
            }
            self.state[channel] = (z0, z1, z2, z3);
        }

        for index in 0..length {
            if self.frames == self.next_start {
                self.open.push((self.frames, self.total));
                self.next_start += self.hop_frames;
            }
            self.total += self.power[index];
            self.frames += 1;
            // Windows fill in the order they began, so only the oldest can be full.
            if let Some(&(start, total)) = self.open.first() {
                if self.frames - start == self.window_frames {
                    self.close(start, total);
                    self.open.remove(0);
                }
            }
        }
    }

    /// One value per hop, in LUFS. The last windows run past the end and are measured
    /// over what there is.
    pub fn finish(&mut self) -> Vec<f32> {
        let open = std::mem::take(&mut self.open);
        for (start, total) in open {
            self.close(start, total);
        }
        std::mem::take(&mut self.levels)
    }

    fn close(&mut self, start: usize, total: f64) {
        let mean = (self.total - total) / (self.frames - start) as f64;
        self.levels.push(if mean > 0.0 {
            (-0.691 + 10.0 * mean.log10()) as f32
        } else {
            -120.0
        });
    }
}

/// The loudness shape of a track's first or last seconds. (Swift: `LoudnessRamp`.)
///
/// `levels` run forwards in time for an intro and **backwards from the end** for an
/// outro, so in both cases index 0 is the track boundary and "how long until the music
/// is properly going" is the same search.
#[derive(Debug, Clone, PartialEq)]
pub struct LoudnessRamp {
    pub levels: Vec<f32>,
    pub hop: f64,
}

impl LoudnessRamp {
    pub fn new(levels: Vec<f32>) -> Self {
        Self { levels, hop: HOP }
    }

    /// Seconds from the boundary until the level first reaches `threshold`, interpolated
    /// between measurements. Zero when it never does in the measured span — Plexamp's own
    /// answer for "no ramp", and the safe one: no overlap rather than a guessed one.
    pub fn time_to_reach(&self, threshold: f64) -> f64 {
        let target = threshold as f32;
        for (index, &level) in self.levels.iter().enumerate() {
            if level >= target {
                if index == 0 {
                    return 0.0;
                }
                let previous = self.levels[index - 1];
                let fraction = if previous < level {
                    ((target - previous) / (level - previous)) as f64
                } else {
                    0.0
                };
                return ((index - 1) as f64 + fraction.clamp(0.0, 1.0)) * self.hop;
            }
        }
        0.0
    }
}
