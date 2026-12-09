//! Plexamp's equaliser: ten octave bands, the classic graphic-EQ layout. (Swift: `Equalizer`.)

/// Plexamp's ten bands, in Hz, low to high.
pub const FREQUENCIES: [f64; 10] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];

pub const BAND_COUNT: usize = 10;

/// The short labels the UI draws under the sliders.
pub const LABELS: [&str; 10] = ["31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];

pub const GAIN_MIN: f32 = -12.0;
pub const GAIN_MAX: f32 = 12.0;

/// One octave per band, so neighbouring bells meet at their half-gain points and a row
/// of equal boosts sums to a near-flat shelf rather than a comb. It is also the Q of
/// 1.41 that AutoEQ's ten-band headphone corrections are computed for.
pub const BANDWIDTH_OCTAVES: f64 = 1.0;

/// Carries a curve set on different bands over to these ten, by interpolating on a
/// log-frequency axis and holding the end values flat beyond the old range.
///
/// For the five-band EQ this app used to have, so an existing curve survives the change
/// instead of resetting — the same thing Plexamp does when its band count changes.
pub fn resample(gains: &[f32], source: &[f64]) -> Vec<f32> {
    if gains.len() != source.len() {
        return vec![0.0; BAND_COUNT];
    }
    let (Some(&first), Some(&last)) = (gains.first(), gains.last()) else {
        return vec![0.0; BAND_COUNT];
    };

    // (log2 frequency, gain), lowest frequency first.
    let mut points: Vec<(f64, f32)> = source
        .iter()
        .copied()
        .zip(gains.iter().copied())
        .map(|(frequency, gain)| (frequency.log2(), gain))
        .collect();
    points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    FREQUENCIES
        .iter()
        .map(|&frequency| {
            let x = frequency.log2();
            match points.iter().position(|(px, _)| *px >= x) {
                // Past the top of the old range: hold the old top value.
                None => last,
                // At or below the old bottom: hold the old bottom value.
                Some(0) => first,
                Some(upper) => {
                    let (x0, y0) = points[upper - 1];
                    let (x1, y1) = points[upper];
                    let t = ((x - x0) / (x1 - x0)) as f32;
                    y0 + (y1 - y0) * t
                }
            }
        })
        .collect()
}
