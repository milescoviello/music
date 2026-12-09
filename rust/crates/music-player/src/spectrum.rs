//! Plexamp's spectrum, from FFT magnitudes to the 64 bands every visualiser reads.
//! (Swift: `VisualizerSpectrum`.)
//!
//! A port of `Utils::ProcessFrequencyData` in Plexamp's native engine (treble). The
//! numbers below are its constants, not taste: change one and every visualiser moves
//! differently from Plexamp's.

/// BASS_DATA_FFT512: 512 samples in, 256 magnitudes out.
pub const FFT_SIZE: usize = 512;
pub const BIN_COUNT: usize = FFT_SIZE / 2;
pub const BAND_COUNT: usize = 64;

/// The 64 band levels for one FFT, each in 0...~0.473. `output` must be [`BAND_COUNT`]
/// long.
///
/// - Only the bins up to 8 kHz are used, spread over the bands on a log2 scale: each
///   band ends at bin `2^(i * log2(bins) / 63)` and starts where the last one ended,
///   always at least one bin wide.
/// - A band is the loudest bin in it, weighted by ITU-R 468 at the band's top edge,
///   times 2.5.
/// - Then decibels: `20 log10(v) + 61` over 86 over 1.5, so 61 dB of range below full
///   scale, and anything at or past full scale pinned to 61/129.
pub fn bands(magnitudes: &[f32], sample_rate: i32, output: &mut [f32]) {
    let count = magnitudes.len();
    let band_count = output.len();
    if count <= 1 || band_count <= 1 || sample_rate <= 0 {
        output.iter_mut().for_each(|o| *o = 0.0);
        return;
    }

    let nyquist = sample_rate as f64 * 0.5;
    let usable = (count as f64 / (nyquist / 8000.0)) as usize;
    let exponent = (usable as f64).log2();

    let mut start = 0usize;
    for band in 0..band_count {
        let mut end = (2f64.powf(band as f64 * exponent / (band_count - 1) as f64)) as usize;
        if end >= usable {
            end = usable - 1;
        }
        if end <= start {
            end = start + 1;
        }

        let mut peak = 0.0f32;
        let mut bin = start + 1;
        while bin <= end && bin < count {
            if magnitudes[bin] > peak {
                peak = magnitudes[bin];
            }
            bin += 1;
        }

        let frequency = (end as f32 / count as f32 * sample_rate as f32 * 0.5) as i32;
        let value = weighting(frequency) * peak * 2.5;
        if value < 1.0 {
            let decibels = (value.log10() * 20.0 + 96.0) - 35.0;
            output[band] = if decibels > 0.0 { decibels / 86.0 / 1.5 } else { 0.0 };
        } else {
            output[band] = 0.4728682;
        }
        start = end;
    }
}

/// ITU-R 468 weighting as a linear gain, normalised so 1 kHz is unity (the +18.2 dB the
/// standard adds). It lifts the presence region — +12 dB around 6 kHz — which is why
/// treble moves Plexamp's bars more than a flat spectrum would.
pub fn weighting(frequency: i32) -> f32 {
    let f = frequency as f64;
    let f2 = (frequency as f32 * frequency as f32) as f64;
    let f4 = f2 * f2;

    // Spelled out term by term: as one expression this is too much for the type checker.
    let h1a: f64 = -4.737338981378384e-24 * f4 * f2;
    let h1b: f64 = 2.043828333606125e-15 * f4;
    let h1c: f64 = 1.363894795463638e-07 * f2;
    let h1 = (h1a + h1b - h1c + 1.0) as f32;

    let h2a: f64 = 5.559488023498642e-04 * f;
    let h2b: f64 = 1.306612257412824e-19 * f4 * f;
    let h2c: f64 = f2 * 2.118150887518656e-11 * f;
    let h2 = (h2a + (h2b - h2c)) as f32;

    let magnitude = (h1 * h1 + h2 * h2) as f64;
    let magnitude = magnitude.sqrt();
    if magnitude > 0.0 {
        (f * 1.0130572010774149e-03 / magnitude) as f32
    } else {
        0.0
    }
}
