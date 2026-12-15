//! The frames turned into what is shown: the spectrogram picture, the energy curve, the
//! silence at either end, and the summary figures.

use crate::document::{self, Curve, Loudness, Section, Spectrogram, Summary};
use crate::features::{FRAME_RATE, IMAGE_BANDS, IMAGE_HIGH, IMAGE_LOW, IMAGE_RATE, SILENCE};

/// The picture's range below its loudest cell.
const IMAGE_RANGE_DB: f32 = 80.0;
const CURVE_RATE: f32 = 2.0;

pub fn spectrogram(columns: &[[f32; IMAGE_BANDS]]) -> Spectrogram {
    let decibels: Vec<f32> = columns
        .iter()
        .flat_map(|c| c.iter().map(|p| 10.0 * (p + 1e-12).log10()))
        .collect();
    let ceiling = decibels.iter().cloned().fold(f32::MIN, f32::max);
    let ceiling = if ceiling.is_finite() { ceiling } else { 0.0 };
    let floor = ceiling - IMAGE_RANGE_DB;
    let cells: Vec<u8> = decibels
        .iter()
        .map(|d| (((d - floor) / IMAGE_RANGE_DB).clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    Spectrogram {
        bands: IMAGE_BANDS as u16,
        rate: IMAGE_RATE as f32,
        low_hz: IMAGE_LOW,
        high_hz: IMAGE_HIGH,
        floor_db: floor,
        ceiling_db: ceiling,
        data: document::encode(&cells),
    }
}

/// RMS in dBFS, twice a second.
pub fn energy(rms: &[f32]) -> Curve {
    let per = (FRAME_RATE / CURVE_RATE as f64).round() as usize;
    let values = rms
        .chunks(per.max(1))
        .map(|c| {
            let mean_square = c.iter().map(|r| r * r).sum::<f32>() / c.len() as f32;
            (10.0 * (mean_square + 1e-12).log10()).max(-100.0)
        })
        .collect();
    Curve {
        rate: CURVE_RATE,
        values,
    }
}

/// Values given at `times` (each held until the next), sampled twice a second.
pub fn resample_curve(times: &[f32], values: &[f32], duration: f64) -> Curve {
    let count = (duration * CURVE_RATE as f64).ceil() as usize;
    let mut out = Vec::with_capacity(count);
    let mut index = 0;
    for i in 0..count {
        let t = i as f32 / CURVE_RATE;
        while index + 1 < times.len() && times[index + 1] <= t {
            index += 1;
        }
        out.push(values.get(index).copied().unwrap_or(0.0));
    }
    Curve {
        rate: CURVE_RATE,
        values: out,
    }
}

/// Seconds of silence (below -50 dBFS) at the start and the end.
pub fn silence(rms: &[f32]) -> (f32, f32) {
    let lead = rms.iter().position(|r| *r >= SILENCE).unwrap_or(rms.len());
    let tail = rms.iter().rev().position(|r| *r >= SILENCE).unwrap_or(rms.len());
    ((lead as f64 / FRAME_RATE) as f32, (tail as f64 / FRAME_RATE) as f32)
}

pub struct Inputs<'a> {
    pub centroid: &'a [f32],
    pub rms: &'a [f32],
    pub mid_side: (f64, f64),
    pub tuning: Option<f32>,
    pub loudness: &'a Loudness,
    pub levels: &'a [f32],
    pub sections: &'a [Section],
    pub pitch_classes: &'a [f64; 12],
}

pub fn summary(i: Inputs<'_>) -> Summary {
    let weights: f64 = i.rms.iter().map(|r| *r as f64).sum();
    let brightness = (weights > 0.0).then(|| {
        (i.centroid
            .iter()
            .zip(i.rms)
            .map(|(c, r)| *c as f64 * *r as f64)
            .sum::<f64>()
            / weights) as f32
    });
    let (mid, side) = i.mid_side;
    let stereo_width = (mid > 0.0).then(|| (side / mid) as f32);
    let (silence_at_start, silence_at_end) = silence(i.rms);
    let intro = i
        .sections
        .first()
        .filter(|s| s.name == "intro")
        .map(|s| s.end - s.start);
    let outro = i.sections.last().filter(|s| s.name == "outro").map(|s| s.end - s.start);
    let peak_to_loudness = match (i.loudness.true_peak, i.loudness.integrated) {
        (Some(p), Some(l)) => Some((p - l) as f32),
        _ => None,
    };
    let crest = match (i.loudness.sample_peak, i.loudness.rms) {
        (Some(p), Some(r)) => Some((p - r) as f32),
        _ => None,
    };
    let energy = i.loudness.integrated.and_then(|average| {
        let heard: Vec<&f32> = i.levels.iter().filter(|l| **l > -40.0).collect();
        (!heard.is_empty()).then(|| heard.iter().filter(|l| ***l as f64 > average).count() as f32 / heard.len() as f32)
    });
    let loudest = i.pitch_classes.iter().cloned().fold(0.0f64, f64::max);
    let pitch_classes = i
        .pitch_classes
        .iter()
        .map(|v| if loudest > 0.0 { (v / loudest) as f32 } else { 0.0 })
        .collect();
    Summary {
        pitch_classes,
        brightness,
        stereo_width,
        tuning: i.tuning,
        silence_at_start,
        silence_at_end,
        intro,
        outro,
        peak_to_loudness,
        crest,
        energy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_spans_eighty_decibels_below_its_loudest_cell() {
        let mut columns = vec![[1e-12f32; IMAGE_BANDS]; 2];
        columns[0][3] = 1.0;
        columns[1][5] = 1e-4;
        let picture = spectrogram(&columns);
        let cells = picture.cells();
        assert_eq!(cells.len(), 2 * IMAGE_BANDS);
        assert_eq!(cells[3], 255);
        assert_eq!(cells[IMAGE_BANDS + 5], 128);
        assert_eq!(cells[0], 0);
    }

    #[test]
    fn silence_is_measured_at_both_ends() {
        let mut rms = vec![0.0f32; 430];
        for r in rms.iter_mut().take(300).skip(86) {
            *r = 0.1;
        }
        let (start, end) = silence(&rms);
        assert!((start - 2.0).abs() < 0.05, "{start}");
        assert!((end - 3.0).abs() < 0.05, "{end}");
    }
}
