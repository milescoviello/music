//! The 64 bands every visualiser reads, from one FFT's magnitudes. (Swift:
//! `VisualizerSpectrum`.)
//!
//! The bins up to 8 kHz are spread over the bands on a log scale, each band at least one
//! bin wide. A band's level is its loudest bin, weighted for how loud that pitch sounds
//! (ITU-R 468, at the band's top edge) and lifted 2.5 times, then put on a decibel scale
//! with 61 dB of range below full scale; full scale and above all read as the top. Every
//! program was tuned to these numbers, so they stay as they are.

/// 512 samples in, 256 magnitudes out.
pub const FFT_SIZE: usize = 512;
pub const BIN_COUNT: usize = FFT_SIZE / 2;
pub const BAND_COUNT: usize = 64;

/// The highest frequency the bands reach.
const TOP_HZ: f64 = 8000.0;
/// What a band reads at full scale and above: 61/129.
pub const FULL_SCALE: f32 = 0.4728682;

/// The band levels for one FFT, each 0 to [`FULL_SCALE`], into `output` (one per band).
pub fn bands(magnitudes: &[f32], sample_rate: i32, output: &mut [f32]) {
    let bins = magnitudes.len();
    if bins <= 1 || output.len() <= 1 || sample_rate <= 0 {
        output.iter_mut().for_each(|level| *level = 0.0);
        return;
    }
    let edges = band_edges(bins, sample_rate, output.len());
    for (level, (start, end)) in output.iter_mut().zip(edges) {
        let loudest = magnitudes
            .iter()
            .take(end.min(bins - 1) + 1)
            .skip(start + 1)
            .fold(0.0f32, |loudest, &m| if m > loudest { m } else { loudest });
        let top_hz = (end as f32 / bins as f32 * sample_rate as f32 * 0.5) as i32;
        *level = decibel_level(loudness_gain(top_hz) * loudest * 2.5);
    }
}

/// Each band's bins: after `start`, up to and including `end`. A band ends at bin
/// 2^(band × log2(usable) / (bands − 1)), where `usable` is the bins up to [`TOP_HZ`],
/// and starts where the one before ended.
fn band_edges(bins: usize, sample_rate: i32, count: usize) -> Vec<(usize, usize)> {
    let half_rate = sample_rate as f64 * 0.5;
    let usable = (bins as f64 / (half_rate / TOP_HZ)) as usize;
    let exponent = (usable as f64).log2();
    let mut edges = Vec::with_capacity(count);
    let mut start = 0usize;
    for band in 0..count {
        let mut end = (2f64.powf(band as f64 * exponent / (count - 1) as f64)) as usize;
        if end >= usable {
            end = usable - 1;
        }
        if end <= start {
            end = start + 1;
        }
        edges.push((start, end));
        start = end;
    }
    edges
}

/// A weighted peak as the bands show it: decibels from 35 below 96, over 86, over 1.5.
fn decibel_level(value: f32) -> f32 {
    if value.is_nan() || value >= 1.0 {
        return FULL_SCALE;
    }
    let decibels = (value.log10() * 20.0 + 96.0) - 35.0;
    if decibels > 0.0 { decibels / 86.0 / 1.5 } else { 0.0 }
}

/// ITU-R 468's weighting curve as a linear gain, 1 at 1 kHz (with the standard's
/// +18.2 dB): it lifts the presence region, +12 dB around 6 kHz, so treble moves the bars
/// more than a flat spectrum would.
pub fn loudness_gain(frequency: i32) -> f32 {
    let f = frequency as f64;
    let f2 = (frequency as f32 * frequency as f32) as f64;
    let f4 = f2 * f2;
    let real =
        ((-4.737338981378384e-24 * f4 * f2) + (2.043828333606125e-15 * f4) - (1.363894795463638e-07 * f2) + 1.0) as f32;
    let imaginary =
        ((5.559488023498642e-04 * f) + ((1.306612257412824e-19 * f4 * f) - (f2 * 2.118150887518656e-11 * f))) as f32;
    let magnitude = ((real * real + imaginary * imaginary) as f64).sqrt();
    if magnitude > 0.0 {
        (f * 1.0130572010774149e-03 / magnitude) as f32
    } else {
        0.0
    }
}
