//! The seek bar's shape: a track's loudness over its length as bar heights in points.
//! (Swift: `SeekbarShape`.)
//!
//! Readings at or below −35 count as silence. Above, each is put on a 0 to 100 scale and
//! squared for contrast (× 1.5 / 100); the loudest is set to 90/2.2, everything is curved
//! by a 1.2 power over 2.4, and the result is scaled so the loudest bar is
//! [`MAXIMUM_HEIGHT`] tall. A reading that comes out infinite or not a number stands at 3.

pub const FLOOR: f32 = -35.0;
pub const MAXIMUM_HEIGHT: f32 = 35.0;

/// Bar heights for loudness readings (LUFS), one each.
pub fn heights(levels: &[f32]) -> Vec<f32> {
    let contrasted: Vec<f32> = levels.iter().map(|&level| contrasted(level)).collect();
    let scaled: Vec<f32> = match loudest(&contrasted) {
        Some(top) if top != 0.0 => contrasted.iter().map(|v| v * (90.0 / 2.2) / top).collect(),
        _ => contrasted,
    };
    let curved: Vec<f32> = scaled.iter().map(|v| v.powf(1.2) / 2.4).collect();
    match loudest(&curved) {
        Some(peak) if peak != 0.0 => curved.iter().map(|v| v * (MAXIMUM_HEIGHT / peak)).collect(),
        _ => vec![0.0; curved.len()],
    }
}

fn contrasted(level: f32) -> f32 {
    let mut value = (level.max(FLOOR) - FLOOR) * (100.0 / -FLOOR);
    value *= value / 100.0 * 1.5;
    if value.is_finite() { value } else { 3.0 }
}

fn loudest(values: &[f32]) -> Option<f32> {
    values.iter().copied().reduce(f32::max)
}

/// `values` spread over `count` points, each on the line between its two nearest values, so
/// the bar has the same detail whatever the readings had. One value fills them all.
pub fn resampled(values: &[f32], count: usize) -> Vec<f32> {
    if count == 0 || values.is_empty() {
        return Vec::new();
    }
    if values.len() == 1 || count == 1 {
        return vec![values[0]; count];
    }
    let span = (values.len() - 1) as f32;
    (0..count)
        .map(|index| {
            let position = index as f32 * span / (count - 1) as f32;
            let below = position as usize;
            let above = (below + 1).min(values.len() - 1);
            values[below] + (values[above] - values[below]) * (position - below as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_flat_and_the_loudest_reaches_the_full_height() {
        let bars = heights(&[-60.0, -35.0, -20.0, -10.0, -10.0]);
        assert_eq!(bars[0], 0.0);
        assert_eq!(bars[1], 0.0);
        assert!((bars[3] - MAXIMUM_HEIGHT).abs() < 0.001);
        assert!(bars[2] > 0.0 && bars[2] < bars[3]);
        assert_eq!(heights(&[-50.0, -50.0]), [0.0, 0.0]);
    }

    #[test]
    fn resampling_keeps_the_ends_and_fills_between() {
        assert_eq!(resampled(&[0.0, 10.0], 5), [0.0, 2.5, 5.0, 7.5, 10.0]);
        assert_eq!(resampled(&[3.0], 3), [3.0, 3.0, 3.0]);
        assert!(resampled(&[], 3).is_empty());
    }
}
