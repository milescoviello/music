//! The one pass: decode at the file's own rate, feed the meter, the 22.05 kHz features and
//! the 16 kHz network frontend as the samples come, then put the document together.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use music_player::decode::{Decoder, Resample};
use music_player::track::MediaLocation;

use crate::band_edge::BandEdge;
use crate::bandwidth::Spectrum;
use crate::document::{self, Analysis, Bandwidth, Fingerprint, Tag, Tempo};
use crate::features::{self, FRAME_RATE, Frames, TIMBRE};
use crate::loudness::Meter;
use crate::model::{self, Frontend, Model, TAGS};
use crate::structure::{self, Unit};
use crate::summary::{self, Inputs};
use crate::{MAX_SECONDS, VERSION, rhythm, tonal, vocals};

/// Without beats, the music is read in units of this many seconds.
const UNIT_SECONDS: f64 = 0.5;

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The file would not open or decode.
    Unreadable(String),
    TooLong,
    /// Nothing to hear.
    Empty,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Unreadable(why) => write!(f, "could not read it: {why}"),
            Failure::TooLong => write!(f, "too long to analyse"),
            Failure::Empty => write!(f, "no audio in it"),
        }
    }
}

/// The document, and the similarity vector (the store keeps it on its own).
pub struct Outcome {
    pub analysis: Analysis,
    pub vector: Option<Vec<f32>>,
}

struct Pass {
    rate: u32,
    frames: u64,
    meter: Meter,
    mid_side: (f64, f64),
    to_features: Option<Resample>,
    to_model: Option<Resample>,
    model_band_edge: Option<BandEdge>,
    features: features::Analyzer,
    /// The network's input, built only when there is a network to run.
    frontend: Option<Frontend>,
    mono: Vec<f32>,
    scratch: Vec<f32>,
    spectrum: Spectrum,
}

fn resampler(from: u32, to: u32) -> Result<Option<Resample>, Failure> {
    if from == to {
        return Ok(None);
    }
    Resample::new_sharp(from, to, 1)
        .map(Some)
        .ok_or_else(|| Failure::Unreadable(format!("cannot resample {from} Hz")))
}

impl Pass {
    /// `total`: the samples expected, so the spectrum check's windows spread over them all.
    fn new(rate: u32, total: Option<usize>, with_network: bool) -> Result<Self, Failure> {
        Ok(Pass {
            rate,
            frames: 0,
            meter: Meter::new(rate),
            mid_side: (0.0, 0.0),
            to_features: resampler(rate, features::RATE)?,
            to_model: if with_network {
                resampler(rate, model::RATE)?
            } else {
                None
            },
            model_band_edge: (with_network && rate > model::RATE).then(BandEdge::new),
            features: features::Analyzer::new(),
            frontend: with_network.then(Frontend::default),
            mono: Vec::new(),
            scratch: Vec::new(),
            spectrum: Spectrum::new(rate, total),
        })
    }

    fn seconds(&self) -> f64 {
        self.frames as f64 / self.rate as f64
    }

    fn push(&mut self, left: &[f32], right: &[f32]) {
        self.frames += left.len() as u64;
        self.meter.push(left, right);
        self.spectrum.push(left, right);
        self.mono.clear();
        for (l, r) in left.iter().zip(right) {
            let (mid, side) = ((l + r) * 0.5, (l - r) * 0.5);
            self.mid_side.0 += (mid * mid) as f64;
            self.mid_side.1 += (side * side) as f64;
            self.mono.push(mid);
        }
        Self::feed(&mut self.to_features, &self.mono, &mut self.scratch, |s| {
            self.features.push(s)
        });
        if let Some(frontend) = self.frontend.as_mut() {
            let edge = &mut self.model_band_edge;
            Self::feed(&mut self.to_model, &self.mono, &mut self.scratch, |s| {
                frontend.push(if let Some(edge) = edge { edge.push(s) } else { s });
            });
        }
    }

    fn feed(resample: &mut Option<Resample>, mono: &[f32], scratch: &mut Vec<f32>, mut sink: impl FnMut(&[f32])) {
        match resample {
            Some(r) => {
                scratch.clear();
                r.push(mono, scratch);
                sink(scratch);
            }
            None => sink(mono),
        }
    }

    fn finish(mut self, network: Option<&Model>) -> Result<Outcome, Failure> {
        if self.frames == 0 {
            return Err(Failure::Empty);
        }
        for (resample, is_features) in [(self.to_features.take(), true), (self.to_model.take(), false)] {
            if let Some(mut r) = resample {
                let mut tail = Vec::new();
                r.finish(&mut tail);
                if is_features {
                    self.features.push(&tail);
                } else if let Some(frontend) = self.frontend.as_mut() {
                    match self.model_band_edge.as_mut() {
                        Some(edge) => frontend.push(edge.push(&tail)),
                        None => frontend.push(&tail),
                    }
                }
            }
        }
        if let (Some(edge), Some(frontend)) = (self.model_band_edge.as_mut(), self.frontend.as_mut()) {
            frontend.push(edge.finish());
        }
        let duration = self.seconds();
        let (levels, loudness) = self.meter.finish(duration);
        let frames = self.features.finish();
        let predictions = match (network, &self.frontend) {
            (Some(m), Some(frontend)) => Some(model::run(m, frontend).map_err(Failure::Unreadable)?),
            _ => None,
        };
        let vector = predictions.as_deref().and_then(model::average);
        let analysis = assemble(
            &frames,
            duration,
            levels,
            loudness,
            self.mid_side,
            predictions.as_deref(),
            vector.as_deref(),
            Bandwidth {
                reach: self.spectrum.reach(),
            },
        );
        Ok(Outcome { analysis, vector })
    }
}

fn normalised(v: &[f64]) -> Vec<f64> {
    let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    if norm > 0.0 {
        v.iter().map(|x| x / norm).collect()
    } else {
        v.to_vec()
    }
}

/// The units the music is read in: the beats, or half seconds without them.
fn unit_bounds(frames: usize, beats: Option<&rhythm::Beats>) -> Vec<(usize, usize)> {
    if let Some(b) = beats.filter(|b| b.frames.len() >= 8) {
        let mut edges: Vec<usize> = vec![0];
        edges.extend(
            b.frames
                .iter()
                .map(|f| f.round() as usize)
                .filter(|f| *f > 0 && *f < frames),
        );
        edges.push(frames);
        edges.dedup();
        return edges.windows(2).map(|w| (w[0], w[1])).filter(|(a, b)| b > a).collect();
    }
    let step = (UNIT_SECONDS * FRAME_RATE).round() as usize;
    (0..frames)
        .step_by(step.max(1))
        .map(|a| (a, (a + step).min(frames)))
        .collect()
}

fn assemble(
    frames: &Frames,
    duration: f64,
    levels: Vec<f32>,
    loudness: document::Loudness,
    mid_side: (f64, f64),
    predictions: Option<&[[f32; model::OUTPUTS]]>,
    vector: Option<&[f32]>,
    bandwidth: Bandwidth,
) -> Analysis {
    let tuning = features::tuning(&frames.tuning);
    let chroma: Vec<[f32; 12]> = frames
        .fine_chroma
        .iter()
        .map(|f| features::fold(f, tuning.unwrap_or(0.0)))
        .collect();
    let mut global = [0.0f64; 12];
    for c in &chroma {
        for (g, v) in global.iter_mut().zip(c) {
            *g += *v as f64;
        }
    }
    let key = tonal::key(&global);
    let beats = rhythm::beats(&frames.flux);
    let bounds = unit_bounds(frames.rms.len(), beats.as_ref());
    let time = |frame: usize| rhythm::frame_time(frame as f64) as f32;
    let spans: Vec<(f32, f32)> = bounds
        .iter()
        .map(|(a, b)| {
            (
                if *a == 0 { 0.0 } else { time(*a) },
                if *b >= frames.rms.len() {
                    duration as f32
                } else {
                    time(*b)
                },
            )
        })
        .collect();
    let unit_chroma: Vec<[f64; 12]> = bounds
        .iter()
        .map(|(a, b)| {
            let mut sum = [0.0f64; 12];
            for c in &chroma[*a..*b] {
                for (s, v) in sum.iter_mut().zip(c) {
                    *s += *v as f64;
                }
            }
            sum
        })
        .collect();
    let changes: Vec<f32> = unit_chroma
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let previous = if i == 0 { c } else { &unit_chroma[i - 1] };
            let (a, b) = (normalised(previous), normalised(c));
            (1.0 - a.iter().zip(&b).map(|(x, y)| x * y).sum::<f64>()) as f32
        })
        .collect();
    let tempo = beats.as_ref().map(|b| {
        let (meter, phase) = rhythm::bars(&frames.bass_flux, &b.frames, &changes[1.min(changes.len())..]);
        let times: Vec<f32> = b.frames.iter().map(|f| rhythm::frame_time(*f) as f32).collect();
        Tempo {
            bpm: b.bpm,
            confidence: b.confidence,
            downbeats: times.iter().skip(phase).step_by(meter as usize).copied().collect(),
            beats: times,
            meter,
        }
    });
    let chords = tonal::chords(&spans, &unit_chroma);
    let timbre_stats = standardiser(&frames.timbre);
    let units: Vec<Unit> = bounds
        .iter()
        .zip(&spans)
        .zip(&unit_chroma)
        .map(|((&(a, b), &(start, end)), c)| {
            let mut description = normalised(c);
            let mut timbre = [0.0f64; TIMBRE];
            for t in &frames.timbre[a..b] {
                for (k, v) in timbre.iter_mut().zip(t) {
                    *k += *v as f64 / (b - a) as f64;
                }
            }
            description.extend((1..TIMBRE).map(|k| (timbre[k] - timbre_stats[k].0) / timbre_stats[k].1 * 0.3));
            let mean_square = frames.rms[a..b].iter().map(|r| (r * r) as f64).sum::<f64>() / (b - a) as f64;
            Unit {
                start,
                end,
                description,
                loudness: 10.0 * (mean_square + 1e-12).log10(),
            }
        })
        .collect();
    let (sections, novelty_values, novelty_times) = structure::sections(units);
    let tags = predictions.map_or_else(Vec::new, |_| tags(vector));
    let patch_seconds = (model::PATCH * 256) as f32 / model::RATE as f32;
    let vocals = predictions.and_then(|p| vocals::vocals(p, patch_seconds));
    let summary = summary::summary(Inputs {
        centroid: &frames.centroid,
        rms: &frames.rms,
        mid_side,
        tuning,
        loudness: &loudness,
        levels: &levels,
        sections: &sections,
        pitch_classes: &global,
    });
    Analysis {
        version: VERSION,
        duration,
        loudness,
        levels,
        tempo,
        key,
        chords,
        novelty: summary::resample_curve(&novelty_times, &novelty_values, duration),
        sections,
        energy: summary::energy(&frames.rms),
        spectrogram: summary::spectrogram(&frames.image),
        vocals,
        tags,
        fingerprint: Fingerprint {
            rate: FRAME_RATE as f32,
            data: document::encode_u32(&frames.print),
        },
        summary,
        bandwidth: Some(bandwidth),
        library: None,
    }
}

/// Each timbre coefficient's mean and deviation over the track.
fn standardiser(timbre: &[[f32; TIMBRE]]) -> [(f64, f64); TIMBRE] {
    let mut out = [(0.0, 1.0); TIMBRE];
    let n = timbre.len().max(1) as f64;
    for (k, slot) in out.iter_mut().enumerate() {
        let mean = timbre.iter().map(|t| t[k] as f64).sum::<f64>() / n;
        let deviation = (timbre.iter().map(|t| (t[k] as f64 - mean).powi(2)).sum::<f64>() / n).sqrt();
        *slot = (mean, if deviation > 0.0 { deviation } else { 1.0 });
    }
    out
}

fn tags(vector: Option<&[f32]>) -> Vec<Tag> {
    let Some(v) = vector else {
        return Vec::new();
    };
    let mut tags: Vec<Tag> = TAGS
        .iter()
        .zip(v)
        .map(|(name, score)| Tag {
            name: name.to_string(),
            score: *score,
        })
        .collect();
    tags.sort_by(|a, b| b.score.total_cmp(&a.score));
    tags
}

/// A file, decoded once at its own rate.
pub fn analyse_file(path: &Path, network: Option<&Model>) -> Result<Outcome, Failure> {
    let location = MediaLocation {
        url: path.to_string_lossy().into_owned(),
        mime_type: None,
        is_local: true,
        fallback: None,
    };
    analyse_location(&location, network)
}

/// A track wherever it is (a file, or a stream address the player can read), decoded once
/// at its own rate.
pub fn analyse_location(location: &MediaLocation, network: Option<&Model>) -> Result<Outcome, Failure> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let probe = Decoder::open(location, 44_100, cancelled.clone()).map_err(|e| Failure::Unreadable(e.to_string()))?;
    let rate = probe.source_rate();
    if probe.duration().is_some_and(|d| d > MAX_SECONDS) {
        return Err(Failure::TooLong);
    }
    let total = probe.duration().map(|seconds| (seconds * rate as f64) as usize);
    drop(probe);
    let mut decoder = Decoder::open(location, rate, cancelled).map_err(|e| Failure::Unreadable(e.to_string()))?;
    let mut pass = Pass::new(rate, total, network.is_some())?;
    while let Some(chunk) = decoder.next_chunk().map_err(|e| Failure::Unreadable(e.to_string()))? {
        pass.push(chunk.left, chunk.right);
        if pass.seconds() > MAX_SECONDS {
            return Err(Failure::TooLong);
        }
    }
    pass.finish(network)
}

/// Samples already in hand (the tests, and an app's own decoded copy).
pub fn analyse_samples(left: &[f32], right: &[f32], rate: u32, network: Option<&Model>) -> Result<Outcome, Failure> {
    let mut pass = Pass::new(rate, Some(left.len()), network.is_some())?;
    for (l, r) in left.chunks(4096).zip(right.chunks(4096)) {
        pass.push(l, r);
    }
    pass.finish(network)
}
