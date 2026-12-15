//! Tempo, beats, downbeats and the meter, from the onset strength.
//!
//! The tempo is the autocorrelation peak of the onset strength, weighted towards 120 BPM
//! (a log-normal prior an octave wide). Beats follow Ellis's dynamic programme: each beat
//! is the strongest onset a period from the last, with a cost for straying from the
//! period. Each beat is then moved to its onset peak between frames. The bar starts where
//! the bass hits and the harmony changes most, every third or fourth beat.

use crate::features::{FFT, FRAME_RATE, HOP, RATE};

const MIN_BPM: f64 = 40.0;
const MAX_BPM: f64 = 240.0;
const TIGHTNESS: f64 = 100.0;
/// The scale the stored confidence has always used (Essentia's beat tracker): below 1.5
/// the beats are not trusted for a beat-matched fade.
pub const CONFIDENCE_SCALE: f64 = 5.32;
/// Frames: how far apart the gaps between perfectly even beats can be on the frame grid.
const GRID_SPREAD: f64 = 0.5;
/// The raw measure against the stored scale at the same share of tracks, matched quantile
/// for quantile: the raw measure on 800 tracks drawn at random from a library against the
/// stored values of all 24,271 of its tracks. The fade line at 1.5 lets through the share
/// it always did (72%, where the raw measure let through 88%). The raw order is kept.
const CALIBRATION: [(f64, f64); 13] = [
    (0.0, 0.0),
    (0.609, 0.285),
    (1.358, 0.693),
    (2.088, 1.202),
    (2.879, 1.561),
    (3.655, 1.85),
    (4.139, 2.12),
    (4.374, 2.374),
    (4.527, 2.63),
    (4.68, 2.895),
    (4.867, 3.211),
    (5.007, 3.43),
    (CONFIDENCE_SCALE, CONFIDENCE_SCALE),
];

pub struct Beats {
    pub bpm: f64,
    pub confidence: f64,
    /// Frame positions, fractional.
    pub frames: Vec<f64>,
}

/// Seconds at the middle of a frame.
pub fn frame_time(frame: f64) -> f64 {
    (frame * HOP as f64 + FFT as f64 / 2.0) / RATE as f64
}

/// The onset strength with its slow drift removed and scaled to unit deviation.
fn envelope(flux: &[f32]) -> Vec<f64> {
    let n = flux.len();
    let half = (FRAME_RATE * 0.5) as usize;
    let prefix: Vec<f64> = std::iter::once(0.0)
        .chain(flux.iter().scan(0.0f64, |s, v| {
            *s += *v as f64;
            Some(*s)
        }))
        .collect();
    let detrended: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(n));
            let mean = (prefix[b] - prefix[a]) / (b - a) as f64;
            (flux[i] as f64 - mean).max(0.0)
        })
        .collect();
    let deviation = (detrended.iter().map(|v| v * v).sum::<f64>() / n.max(1) as f64).sqrt();
    if deviation <= 0.0 {
        return detrended;
    }
    detrended.iter().map(|v| v / deviation).collect()
}

/// The period in frames, fractional, and how well the onset strength repeats at it: the
/// correlation, its mean removed, of the onsets with themselves a period later.
fn period(raw: &[f64]) -> Option<(f64, f64)> {
    // Lightly smoothed, so onsets a frame early or late still line up with each other.
    let onsets = gaussian(raw, 1.0);
    let n = onsets.len();
    let shortest = (60.0 * FRAME_RATE / MAX_BPM).floor() as usize;
    let longest = ((60.0 * FRAME_RATE / MIN_BPM).ceil() as usize).min(n / 2);
    if longest <= shortest + 2 {
        return None;
    }
    let mean = onsets.iter().sum::<f64>() / n as f64;
    let centred: Vec<f64> = onsets.iter().map(|v| v - mean).collect();
    let energy: f64 = centred.iter().map(|v| v * v).sum();
    if energy <= 0.0 {
        return None;
    }
    let ac = |lag: usize| (0..n - lag).map(|i| centred[i] * centred[i + lag]).sum::<f64>() / energy;
    let correlations: Vec<f64> = (0..=longest + 1)
        .map(|lag| if lag < shortest - 1 { 0.0 } else { ac(lag) })
        .collect();
    let weight = |lag: f64| {
        let bpm = 60.0 * FRAME_RATE / lag;
        (-0.5 * (bpm / 120.0).log2().powi(2)).exp()
    };
    let best = (shortest..=longest)
        .max_by(|a, b| (correlations[*a] * weight(*a as f64)).total_cmp(&(correlations[*b] * weight(*b as f64))))?;
    let (a, b, c) = (correlations[best - 1], correlations[best], correlations[best + 1]);
    let denominator = a - 2.0 * b + c;
    let offset = if denominator.abs() > 1e-12 {
        (0.5 * (a - c) / denominator).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    Some((best as f64 + offset, b))
}

fn smooth(onsets: &[f64], period: f64) -> Vec<f64> {
    gaussian(onsets, (period / 32.0).max(0.5))
}

fn gaussian(onsets: &[f64], sigma: f64) -> Vec<f64> {
    let radius = (sigma * 3.0).ceil() as isize;
    let kernel: Vec<f64> = (-radius..=radius)
        .map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp())
        .collect();
    let n = onsets.len() as isize;
    (0..n)
        .map(|i| {
            (-radius..=radius)
                .map(|d| {
                    let j = i + d;
                    if (0..n).contains(&j) {
                        onsets[j as usize] * kernel[(d + radius) as usize]
                    } else {
                        0.0
                    }
                })
                .sum()
        })
        .collect()
}

/// Ellis's beat tracker over the smoothed onset strength.
fn track(local: &[f64], period: f64) -> Vec<usize> {
    let n = local.len();
    let mut score = vec![0.0f64; n];
    let mut back = vec![usize::MAX; n];
    let (near, far) = ((period / 2.0).round() as usize, (2.0 * period).round() as usize);
    for t in 0..n {
        let mut best = 0.0f64;
        let mut from = usize::MAX;
        if t >= near {
            for tau in t.saturating_sub(far)..=t - near {
                let gap = (t - tau) as f64 / period;
                let candidate = score[tau] - TIGHTNESS * gap.ln().powi(2);
                if candidate > best || from == usize::MAX {
                    best = candidate;
                    from = tau;
                }
            }
        }
        score[t] = local[t] + best.max(0.0);
        back[t] = if best > 0.0 { from } else { usize::MAX };
    }
    let tail = n.saturating_sub(period.ceil() as usize);
    let Some(mut t) = (tail..n).max_by(|a, b| score[*a].total_cmp(&score[*b])) else {
        return Vec::new();
    };
    let mut beats = vec![t];
    while back[t] != usize::MAX {
        t = back[t];
        beats.push(t);
    }
    beats.reverse();
    // Beats over silence at either end are the period carried on, not heard.
    let strength = (local.iter().map(|v| v * v).sum::<f64>() / n.max(1) as f64).sqrt();
    let heard = |b: &usize| local[*b] >= 0.5 * strength;
    let first = beats.iter().position(heard).unwrap_or(beats.len());
    let last = beats.iter().rposition(heard).map_or(first, |i| i + 1);
    beats[first..last.max(first)].to_vec()
}

/// Each beat moved to the onset peak within two frames, between frames.
fn refine(onsets: &[f64], beats: &[usize]) -> Vec<f64> {
    beats
        .iter()
        .map(|&b| {
            let (lo, hi) = (b.saturating_sub(2).max(1), (b + 2).min(onsets.len().saturating_sub(2)));
            let peak = (lo..=hi).max_by(|x, y| onsets[*x].total_cmp(&onsets[*y])).unwrap_or(b);
            if peak == 0 || peak + 1 >= onsets.len() {
                return b as f64;
            }
            let (a, c, d) = (onsets[peak - 1], onsets[peak], onsets[peak + 1]);
            let denominator = a - 2.0 * c + d;
            let offset = if denominator.abs() > 1e-12 {
                (0.5 * (a - d) / denominator).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            peak as f64 + offset
        })
        .collect()
}

/// A raw confidence on the stored scale (see `CALIBRATION`).
fn calibrated(raw: f64) -> f64 {
    let raw = raw.clamp(0.0, CONFIDENCE_SCALE);
    let i = CALIBRATION
        .windows(2)
        .position(|w| raw <= w[1].0)
        .unwrap_or(CALIBRATION.len() - 2);
    let ((x0, y0), (x1, y1)) = (CALIBRATION[i], CALIBRATION[i + 1]);
    y0 + (y1 - y0) * (raw - x0) / (x1 - x0)
}

/// How clear and steady the beat is, on the stored scale: the onsets at the beats over the
/// onsets overall, and the evenness of the gaps between the refined beats. Onsets arrive on
/// the frame grid, so gaps between perfectly even beats differ by up to a frame: spread
/// within half a frame either way is the grid's, not the music's.
fn confidence(onsets: &[f64], beats: &[usize], frames: &[f64], explained: f64) -> f64 {
    if beats.len() < 8 {
        return 0.0;
    }
    let overall = onsets.iter().sum::<f64>() / onsets.len() as f64;
    let at_beats = beats.iter().map(|b| onsets[*b]).sum::<f64>() / beats.len() as f64;
    let salience = if overall > 0.0 { at_beats / overall } else { 0.0 };
    let gaps: Vec<f64> = frames.windows(2).map(|w| w[1] - w[0]).collect();
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    let variance = gaps.iter().map(|g| (g - mean).powi(2)).sum::<f64>() / gaps.len() as f64;
    let spread = (variance - GRID_SPREAD * GRID_SPREAD).max(0.0).sqrt() / mean;
    let clarity = ((salience - 1.0) / 2.0).clamp(0.0, 1.0);
    let steadiness = (1.0 - spread * 4.0).clamp(0.0, 1.0);
    // Noise repeats at its best lag by chance to about 0.1.
    let periodic = ((explained - 0.1) / 0.3).clamp(0.0, 1.0);
    calibrated(CONFIDENCE_SCALE * clarity * steadiness * periodic)
}

pub fn beats(flux: &[f32]) -> Option<Beats> {
    let onsets = envelope(flux);
    let (period, explained) = period(&onsets)?;
    let local = smooth(&onsets, period);
    let found = track(&local, period);
    if found.len() < 2 {
        return None;
    }
    let frames = refine(&onsets, &found);
    let confidence = confidence(&onsets, &found, &frames, explained);
    let span = frames.last()? - frames.first()?;
    let bpm = if span > 0.0 {
        60.0 * FRAME_RATE * (frames.len() - 1) as f64 / span
    } else {
        60.0 * FRAME_RATE / period
    };
    Some(Beats {
        bpm,
        confidence,
        frames,
    })
}

/// The meter (3 or 4) and which beat starts the bar: where the bass onsets and the change
/// of harmony line up best. `chroma_change[i]` is how much the harmony moved at beat `i`.
pub fn bars(bass: &[f32], beats: &[f64], chroma_change: &[f32]) -> (u8, usize) {
    if beats.len() < 8 {
        return (4, 0);
    }
    let accent: Vec<f64> = beats
        .iter()
        .map(|b| {
            let centre = b.round() as usize;
            let (lo, hi) = (centre.saturating_sub(2), (centre + 2).min(bass.len().saturating_sub(1)));
            bass.get(lo..=hi)
                .map_or(0.0, |s| s.iter().cloned().fold(0.0f32, f32::max) as f64)
        })
        .collect();
    let standardise = |v: &[f64]| -> Vec<f64> {
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let deviation = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
        v.iter()
            .map(|x| if deviation > 0.0 { (x - mean) / deviation } else { 0.0 })
            .collect()
    };
    let change: Vec<f64> = chroma_change.iter().map(|c| *c as f64).collect();
    let (a, c) = (standardise(&accent), standardise(&change));
    let strength: Vec<f64> = a.iter().zip(&c).map(|(x, y)| x + y).collect();
    let score = |meter: usize, phase: usize| -> f64 {
        let (mut on, mut off, mut n_on, mut n_off) = (0.0, 0.0, 0usize, 0usize);
        for (i, s) in strength.iter().enumerate() {
            if i % meter == phase {
                on += s;
                n_on += 1;
            } else {
                off += s;
                n_off += 1;
            }
        }
        on / n_on.max(1) as f64 - off / n_off.max(1) as f64
    };
    let best = |meter: usize| {
        (0..meter)
            .map(|p| (score(meter, p), p))
            .fold((f64::MIN, 0), |a, b| if b.0 > a.0 { b } else { a })
    };
    let (four, four_phase) = best(4);
    let (three, three_phase) = best(3);
    // Most music is in four: three only when it is plainly better.
    if three > four * 1.3 && three > 0.3 {
        (3, three_phase)
    } else {
        (4, four_phase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Onset strength with a click every `period` seconds.
    fn clicks(bpm: f64, seconds: f64) -> Vec<f32> {
        let n = (seconds * FRAME_RATE) as usize;
        let step = 60.0 * FRAME_RATE / bpm;
        let mut flux = vec![0.05f32; n];
        let mut t = 10.0f64;
        while (t as usize) < n {
            flux[t.round() as usize] = 1.0;
            t += step;
        }
        flux
    }

    #[test]
    fn a_steady_click_gives_its_tempo_and_a_beat_on_every_click() {
        for bpm in [90.0, 120.0, 128.0, 150.0] {
            let found = beats(&clicks(bpm, 60.0)).unwrap();
            assert!((found.bpm - bpm).abs() < 1.0, "{bpm}: {}", found.bpm);
            assert!(found.confidence >= 3.5, "{bpm}: confidence {}", found.confidence);
            let expected = (60.0 - 10.0 / FRAME_RATE) * bpm / 60.0;
            assert!(
                (found.frames.len() as f64 - expected).abs() < 3.0,
                "{bpm}: {} beats",
                found.frames.len()
            );
        }
    }

    #[test]
    fn the_raw_confidence_maps_onto_the_stored_scale_in_order() {
        assert_eq!(calibrated(0.0), 0.0);
        assert!((calibrated(2.879) - 1.561).abs() < 1e-9);
        assert!((calibrated(CONFIDENCE_SCALE) - CONFIDENCE_SCALE).abs() < 1e-9);
        let sweep: Vec<f64> = (0..=532).map(|i| calibrated(i as f64 / 100.0)).collect();
        assert!(sweep.windows(2).all(|w| w[1] >= w[0]));
    }

    #[test]
    fn noise_is_not_trusted() {
        let mut state = 12345u64;
        let noise: Vec<f32> = (0..(60.0 * FRAME_RATE) as usize)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                (state >> 40) as f32 / (1u64 << 24) as f32
            })
            .collect();
        let confidence = beats(&noise).map_or(0.0, |b| b.confidence);
        assert!(confidence < 1.5, "{confidence}");
    }

    #[test]
    fn the_bar_starts_where_the_bass_and_the_harmony_move() {
        let beats: Vec<f64> = (0..64).map(|i| 20.0 + i as f64 * 21.5).collect();
        let mut bass = vec![0.1f32; 1500];
        let mut change = vec![0.1f32; 64];
        for (i, b) in beats.iter().enumerate() {
            if i % 4 == 1 {
                bass[b.round() as usize] = 1.0;
                change[i] = 0.9;
            }
        }
        assert_eq!(bars(&bass, &beats, &change), (4, 1));
        let mut waltz_bass = vec![0.1f32; 1500];
        let mut waltz_change = vec![0.1f32; 64];
        for (i, b) in beats.iter().enumerate() {
            if i % 3 == 0 {
                waltz_bass[b.round() as usize] = 1.0;
                waltz_change[i] = 0.9;
            }
        }
        assert_eq!(bars(&waltz_bass, &beats, &waltz_change).0, 3);
    }
}
