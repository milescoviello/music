//! What a visualiser asks of the audio, and the frame-by-frame state behind the
//! textures. (Swift: `VisualizerData`, `VisualizerHostState`, `VisualizerCrossfade`,
//! `VisualizerLoudness`.)

/// What a visualiser asks of the audio, from its Plexamp config's `data` block.
///
/// `alpha` is not opacity, whatever the name suggests: it is the smoothing weight each
/// frame gives the new level against the old one. Plexamp's native host defaults it to
/// 0.3 when a program's config leaves it out, which most do.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualizerData {
    pub frequency_history: bool,
    pub frequency: bool,
    pub peaks: bool,
    pub alpha: f32,
}

impl Default for VisualizerData {
    fn default() -> Self {
        Self {
            frequency_history: false,
            frequency: true,
            peaks: false,
            alpha: 0.3,
        }
    }
}

impl VisualizerData {
    /// Nothing at all is analysed for a program that asks for none of it (Soundprint
    /// draws only the track's loudness, which is known in advance).
    pub fn wants_spectrum(&self) -> bool {
        self.frequency_history || self.frequency || self.peaks
    }
}

pub const BANDS: usize = 64;
pub const HISTORY_ROWS: usize = 32;

const HOLD_FRAMES: i32 = 100;
const LEVEL_GRAVITY: f32 = 0.4;
const PEAK_HOLD_FRAMES: i32 = 100;
const PEAK_GRAVITY: f64 = 0.0001;

/// The frame-by-frame state behind the textures, as Plexamp's `VisualizerHost` keeps it.
///
/// Three stages, every frame, in this order:
///
/// 1. **Level** per band, with gravity: a new high is taken at once; below it, the level
///    falls by `t² × 0.4`, `t` being frames since that high. So it holds for exactly the
///    frame after a rise and then meets the music. 100 frames after the last high the
///    fall stops, and the level stays put until the music exceeds it again — which looks
///    like an oversight in the original, and is kept, because it is how Plexamp moves.
/// 2. **Smoothed** = level × alpha + smoothed × (1 − alpha). This is what row 0 of the
///    frequency texture holds — the "amplitude" every shader reads.
/// 3. **Peak** per band, the same hold-and-fall over the smoothed value but much slower
///    (`t² × 0.00005`), in row 1. Only for programs that ask for peaks.
///
/// History, for the programs that want it, is the smoothed row written into a 32-row
/// ring every second frame.
///
/// The original ticks once per `requestAnimationFrame`, so these rates are per 60 Hz
/// frame; the renderer runs at 60 to match.
#[derive(Debug, Clone)]
pub struct HostState {
    levels: Vec<f32>,
    level_holds: Vec<i32>,
    peak_holds: Vec<i32>,
    /// 64 smoothed amplitudes then 64 peaks: the frequency texture's two rows, as-is.
    pub frequency_texels: Vec<f32>,
    /// 32 rows of 64, the ring the history programs walk backwards through.
    pub history_texels: Vec<f32>,
    /// The row written last, or -1 before the first.
    pub history_index: i32,
    history_ticks: i32,
}

impl Default for HostState {
    fn default() -> Self {
        Self {
            levels: vec![0.0; BANDS],
            level_holds: vec![0; BANDS],
            peak_holds: vec![0; BANDS],
            frequency_texels: vec![0.0; BANDS * 2],
            history_texels: vec![0.0; BANDS * HISTORY_ROWS],
            history_index: -1,
            history_ticks: -1,
        }
    }
}

impl HostState {
    /// What `VisualizerHost::setVisualizer` clears when a program is chosen: history for
    /// a program without it, the levels for one that reads no spectrum. The smoothed
    /// values and peaks carry over, as they do in Plexamp.
    pub fn select(&mut self, data: &VisualizerData) {
        if !data.frequency_history {
            self.history_texels.iter_mut().for_each(|t| *t = 0.0);
            self.history_index = -1;
            self.history_ticks = -1;
        } else if !data.frequency {
            self.levels.iter_mut().for_each(|l| *l = 0.0);
            self.level_holds.iter_mut().for_each(|h| *h = 0);
        }
    }

    /// One frame, given this frame's 64 band levels.
    pub fn tick(&mut self, bands: &[f32], data: &VisualizerData) {
        if !data.wants_spectrum() || bands.len() != BANDS {
            return;
        }

        for index in 0..BANDS {
            let value = bands[index];
            if self.levels[index] < value {
                self.levels[index] = value;
                self.level_holds[index] = HOLD_FRAMES;
            } else if self.level_holds[index] > 0 {
                let t = (HOLD_FRAMES - self.level_holds[index]) as f32;
                self.levels[index] = value.max(self.levels[index] - t * t * LEVEL_GRAVITY);
                self.level_holds[index] -= 1;
            }
        }

        let alpha = data.alpha;
        for index in 0..BANDS {
            self.frequency_texels[index] = ((self.levels[index] * alpha) as f64
                + (self.frequency_texels[index] as f64) * (1.0 - alpha as f64))
                as f32;
        }

        if data.peaks {
            for index in 0..BANDS {
                let smoothed = self.frequency_texels[index];
                let peak = BANDS + index;
                if self.frequency_texels[peak] < smoothed {
                    self.frequency_texels[peak] = smoothed;
                    self.peak_holds[index] = PEAK_HOLD_FRAMES;
                } else if self.peak_holds[index] > 0 {
                    let t = (PEAK_HOLD_FRAMES - self.peak_holds[index]) as f64;
                    let fallen = (self.frequency_texels[peak] as f64 - PEAK_GRAVITY * 0.5 * t * t) as f32;
                    self.frequency_texels[peak] = smoothed.max(fallen);
                    self.peak_holds[index] -= 1;
                }
            }
        }

        if data.frequency_history {
            self.history_ticks += 1;
            if self.history_ticks & 1 == 0 {
                self.history_index = (self.history_index + 1) % HISTORY_ROWS as i32;
                let row = self.history_index as usize * BANDS;
                for index in 0..BANDS {
                    self.history_texels[row + index] = self.frequency_texels[index];
                }
            }
        }
    }
}

/// The palette/loudness crossfade: 60 frames from the previous track's row to the new
/// one, eased by the shaders with a cubic-out. 1 means "settled on the new row".
#[derive(Debug, Clone)]
pub struct Crossfade {
    /// -1 while settled; 0...60 while a fade runs.
    frame: i32,
}

impl Default for Crossfade {
    fn default() -> Self {
        Self { frame: -1 }
    }
}

impl Crossfade {
    const FRAMES: i32 = 60;

    pub fn value(&self) -> f32 {
        if self.frame < 0 {
            1.0
        } else {
            self.frame as f32 / Self::FRAMES as f32
        }
    }

    /// A second start mid-fade is ignored, as in Plexamp: the fade already running
    /// arrives at the newest row anyway.
    pub fn start(&mut self) {
        if self.frame == -1 {
            self.frame = 0;
        }
    }

    pub fn advance(&mut self) {
        if self.frame >= 0 {
            self.frame = if self.frame == Self::FRAMES { -1 } else { self.frame + 1 };
        }
    }
}

/// The track's loudness over its length, for the visualisers that draw the whole track
/// (Soundprint). A port of `VisualizerHost::ProcessLoudnessData` and `updateLoudness`.
pub const LOUDNESS_TEXELS: usize = 128;

/// LUFS-style readings in, 128 texels out, 0...~0.82.
///
/// Each reading below −35 counts as silence; above it, `x = (v + 35) × 20/7` is squared
/// over 100 and scaled by 1.5, so the loud end is stretched. The result is normalised so
/// the loudest point is 40.9, resampled to 128 when there are fewer, and divided by 50
/// on the way into the texture.
pub fn loudness_texels(readings: &[f32]) -> Vec<f32> {
    if readings.is_empty() {
        return Vec::new();
    }

    let mut values: Vec<f32> = readings
        .iter()
        .map(|&reading| {
            if reading < -35.0 {
                0.0
            } else {
                let x = (reading + 35.0) * 2.857142925262451;
                let value = x * (x / 100.0) * 1.5;
                if value.is_nan() {
                    0.0
                } else {
                    value
                }
            }
        })
        .collect();

    let loudest = values.iter().fold(0.0f32, |a, b| a.max(*b));
    if loudest != 0.0 {
        let scale = 40.909088134765625 / loudest;
        values.iter_mut().for_each(|v| *v *= scale);
    }

    if values.len() < LOUDNESS_TEXELS {
        values = interpolate(&values, LOUDNESS_TEXELS);
    }

    let mut texels = vec![0.0f32; LOUDNESS_TEXELS];
    for index in 0..values.len().min(LOUDNESS_TEXELS) {
        texels[index] = values[index] / 50.0;
    }
    texels
}

/// `Utils::Interpolate`: linear resampling that keeps both ends exactly. One value in
/// gives zeros out — the original's quirk, harmless since a track has many.
pub fn interpolate(values: &[f32], count: usize) -> Vec<f32> {
    let mut output = vec![0.0f32; count];
    if values.len() <= 1 || count == 0 {
        return output;
    }

    output[0] = values[0];
    let last = count - 1;
    if last > 1 {
        let step = (values.len() - 1) as f32 / last as f32;
        for index in 1..last {
            let position = index as f32 * step;
            let low = position.floor() as usize;
            let high = position.ceil() as usize;
            output[index] = (position - low as f32) * (values[high] - values[low]) + values[low];
        }
    }
    if last > 0 {
        output[last] = values[values.len() - 1];
    }
    output
}