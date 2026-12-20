//! What a visualiser asks of the audio, and the frame-by-frame state behind its textures.
//! (Swift: `VisualizerData`, `VisualizerHostState`, `VisualizerCrossfade`,
//! `VisualizerLoudness`.)

/// What a visualiser asks of the audio, from its program's settings.
///
/// `alpha` is the weight each frame gives the new level against the smoothed one, 0.3
/// unless a program says otherwise.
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
    /// Whether the spectrum is read at all: a program that draws only the track's loudness
    /// (known in advance) needs none.
    pub fn wants_spectrum(&self) -> bool {
        self.frequency_history || self.frequency || self.peaks
    }
}

pub const BANDS: usize = 64;
pub const HISTORY_ROWS: usize = 32;

/// Frames a fall lasts after a new high, for the levels and the peaks alike.
const FALL_FRAMES: i32 = 100;

/// A level after this frame's `value`: a new high is taken at once and starts a fall; while
/// it lasts, the level drops `t² × 0.4` below where it was (`t` frames into the fall) but
/// never below the music. When the fall has run its frames the level stays until the music
/// passes it. In single precision.
fn follow_level(level: &mut f32, frames_left: &mut i32, value: f32) {
    if *level < value {
        *level = value;
        *frames_left = FALL_FRAMES;
    } else if *frames_left > 0 {
        let t = (FALL_FRAMES - *frames_left) as f32;
        *level = value.max(*level - t * t * 0.4);
        *frames_left -= 1;
    }
}

/// A peak over the smoothed level, as `follow_level` but far slower (`t² × 0.00005`), the
/// drop worked in double precision.
fn follow_peak(peak: &mut f32, frames_left: &mut i32, smoothed: f32) {
    if *peak < smoothed {
        *peak = smoothed;
        *frames_left = FALL_FRAMES;
    } else if *frames_left > 0 {
        let t = (FALL_FRAMES - *frames_left) as f64;
        let dropped = (*peak as f64 - 0.0001 * 0.5 * t * t) as f32;
        *peak = smoothed.max(dropped);
        *frames_left -= 1;
    }
}

/// The frame-by-frame state behind the textures: each band's level (`follow_level`), its
/// smoothed value (level × alpha + smoothed × (1 − alpha), the frequency texture's first
/// row, what every program reads), its peak (`follow_peak`, the second row, for programs
/// that ask), and for programs that want history a ring of 32 smoothed rows, one written
/// every second frame. Tuned per 60 Hz frame; the renderers run at 60.
#[derive(Debug, Clone)]
pub struct HostState {
    levels: Vec<f32>,
    level_falls: Vec<i32>,
    peak_falls: Vec<i32>,
    /// 64 smoothed levels then 64 peaks: the frequency texture's two rows, as they are.
    pub frequency_texels: Vec<f32>,
    /// 32 rows of 64, the ring the history programs walk back through.
    pub history_texels: Vec<f32>,
    /// The row written last, or -1 before the first.
    pub history_index: i32,
    /// Frames since history began, -1 before the first: a row is written on the even ones.
    history_frames: i32,
}

impl Default for HostState {
    fn default() -> Self {
        Self {
            levels: vec![0.0; BANDS],
            level_falls: vec![0; BANDS],
            peak_falls: vec![0; BANDS],
            frequency_texels: vec![0.0; BANDS * 2],
            history_texels: vec![0.0; BANDS * HISTORY_ROWS],
            history_index: -1,
            history_frames: -1,
        }
    }
}

impl HostState {
    /// A program chosen: one without history starts its ring afresh; one with history but
    /// no live spectrum starts its levels afresh. Smoothed values and peaks carry over.
    pub fn select(&mut self, data: &VisualizerData) {
        if !data.frequency_history {
            self.history_texels.fill(0.0);
            self.history_index = -1;
            self.history_frames = -1;
        } else if !data.frequency {
            self.levels.fill(0.0);
            self.level_falls.fill(0);
        }
    }

    /// One frame, given this frame's band levels (`BANDS` of them).
    pub fn tick(&mut self, bands: &[f32], data: &VisualizerData) {
        if !data.wants_spectrum() || bands.len() != BANDS {
            return;
        }
        for ((level, falls), &value) in self.levels.iter_mut().zip(&mut self.level_falls).zip(bands) {
            follow_level(level, falls, value);
        }
        let (smoothed, peaks) = self.frequency_texels.split_at_mut(BANDS);
        let alpha = data.alpha;
        for (smooth, &level) in smoothed.iter_mut().zip(&self.levels) {
            *smooth = ((level * alpha) as f64 + (*smooth as f64) * (1.0 - alpha as f64)) as f32;
        }
        if data.peaks {
            for ((peak, falls), &smooth) in peaks.iter_mut().zip(&mut self.peak_falls).zip(smoothed.iter()) {
                follow_peak(peak, falls, smooth);
            }
        }
        if data.frequency_history {
            self.history_frames += 1;
            if self.history_frames & 1 == 0 {
                self.history_index = (self.history_index + 1) % HISTORY_ROWS as i32;
                let row = self.history_index as usize * BANDS;
                self.history_texels[row..row + BANDS].copy_from_slice(smoothed);
            }
        }
    }
}

/// The palette and loudness change after a track change: 60 frames from the previous
/// track's row to the new one (the programs ease it). 1 when settled on the new row.
#[derive(Debug, Clone, Default)]
pub struct Crossfade {
    /// The frame of the change running, 0 to 60; `None` when settled.
    frame: Option<i32>,
}

impl Crossfade {
    const FRAMES: i32 = 60;

    pub fn value(&self) -> f32 {
        match self.frame {
            Some(frame) => frame as f32 / Self::FRAMES as f32,
            None => 1.0,
        }
    }

    /// Starts a change; one already running carries on, and reaches the newest row anyway.
    pub fn start(&mut self) {
        if self.frame.is_none() {
            self.frame = Some(0);
        }
    }

    pub fn advance(&mut self) {
        if let Some(frame) = self.frame {
            self.frame = (frame < Self::FRAMES).then_some(frame + 1);
        }
    }
}

/// The track's loudness over its length, for the programs that draw the whole track.
pub const LOUDNESS_TEXELS: usize = 128;

/// Loudness readings (LUFS-like) to [`LOUDNESS_TEXELS`] texels, 0 to about 0.82: below
/// −35 is silence; above, `x = (reading + 35) × 2.857143` gives `x² / 100 × 1.5`, so the
/// loud end stretches. The loudest becomes 40.90909, fewer readings than texels are
/// spread over them, and each texel is a fiftieth.
pub fn loudness_texels(readings: &[f32]) -> Vec<f32> {
    if readings.is_empty() {
        return Vec::new();
    }
    let mut shaped: Vec<f32> = readings.iter().map(|&reading| stretched(reading)).collect();
    let loudest = shaped.iter().fold(0.0f32, |a, b| a.max(*b));
    if loudest != 0.0 {
        let scale = 40.909_09 / loudest;
        shaped.iter_mut().for_each(|v| *v *= scale);
    }
    if shaped.len() < LOUDNESS_TEXELS {
        shaped = interpolate(&shaped, LOUDNESS_TEXELS);
    }
    let mut texels = vec![0.0f32; LOUDNESS_TEXELS];
    for (texel, value) in texels.iter_mut().zip(&shaped) {
        *texel = value / 50.0;
    }
    texels
}

fn stretched(reading: f32) -> f32 {
    if reading < -35.0 {
        return 0.0;
    }
    let x = (reading + 35.0) * 2.857_143;
    let value = x * (x / 100.0) * 1.5;
    if value.is_nan() { 0.0 } else { value }
}

/// `values` spread evenly over `count`, both ends kept exactly, each in between on the line
/// between its two nearest values. Fewer than two values give zeros.
pub fn interpolate(values: &[f32], count: usize) -> Vec<f32> {
    let mut output = vec![0.0f32; count];
    if values.len() <= 1 || count == 0 {
        return output;
    }
    let last = count - 1;
    output[0] = values[0];
    if last > 1 {
        let step = (values.len() - 1) as f32 / last as f32;
        for (index, slot) in output.iter_mut().enumerate().take(last).skip(1) {
            let position = index as f32 * step;
            let (below, above) = (position.floor(), position.ceil());
            *slot = (position - below) * (values[above as usize] - values[below as usize]) + values[below as usize];
        }
    }
    if last > 0 {
        output[last] = values[values.len() - 1];
    }
    output
}
