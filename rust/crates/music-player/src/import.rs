//! A curve from text, pasted or from a file: AutoEQ's downloads (FixedBandEQ,
//! ParametricEQ, GraphicEQ), Equalizer APO's filter lines, or just ten numbers, one per
//! band. (Swift: `EqualizerImport`.)
//!
//! A ten-band curve on these bands is taken as it is. Anything else (a parametric curve's
//! shelves and bells at their own frequencies, a GraphicEQ's hundred points) is the shape
//! to match: the ten bands are set so the EQ's own response passes through it at each
//! band.

use crate::dsp::biquad::Biquad;
use crate::dsp::equalizer::{BAND_COUNT, BANDWIDTH_OCTAVES, FREQUENCIES, GAIN_MAX, GAIN_MIN};

const SAMPLE_RATE: f64 = 48_000.0;

/// What came out of the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub bands: Vec<f32>,
    pub preamp: Option<f32>,
    /// Which kind of text it was, for the log.
    pub format: String,
}

pub fn parse(text: &str) -> Option<Curve> {
    let mut preamp: Option<f32> = None;
    let mut filters: Vec<Filter> = Vec::new();
    let mut graphic: Vec<(f64, f64)> = Vec::new();
    let mut rest: Vec<String> = Vec::new();

    for raw in text.split('\n') {
        let line = raw.trim();
        let lower = line.to_lowercase();
        if lower.starts_with("preamp") {
            preamp = numbers(line).first().map(|value| *value as f32);
        } else if lower.starts_with("graphiceq") {
            if let Some((_, points)) = line.split_once(':') {
                for pair in points.split(';') {
                    let values = numbers(pair);
                    if values.len() >= 2 {
                        graphic.push((values[0], values[1]));
                    }
                }
            }
        } else if lower.starts_with("filter") {
            if let Some(filter) = Filter::new(line) {
                filters.push(filter);
            }
        } else {
            rest.push(line.to_string());
        }
    }

    if !filters.is_empty() {
        if let Some(bands) = ten_bands(&filters) {
            return Some(Curve {
                bands,
                preamp,
                format: "ten-band filters".to_string(),
            });
        }
        let bands = fit(|frequency| filters.iter().fold(0.0, |sum, filter| sum + filter.response(frequency)));
        return Some(Curve {
            bands,
            preamp,
            format: format!("parametric ({} filters)", filters.len()),
        });
    }
    if graphic.len() >= 2 {
        graphic.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let count = graphic.len();
        let bands = fit(|frequency| interpolate(&graphic, frequency));
        return Some(Curve {
            bands,
            preamp,
            format: format!("GraphicEQ ({} points)", count),
        });
    }
    // Ten numbers and nothing else: one per band, low to high.
    let plain = numbers(&rest.join(" "));
    if plain.len() == BAND_COUNT {
        return Some(Curve {
            bands: plain.iter().map(|gain| clamp(*gain as f32)).collect(),
            preamp,
            format: "ten numbers".to_string(),
        });
    }
    None
}

/// The curve as AutoEQ's FixedBandEQ text, which `parse` reads back as it is, and which
/// Equalizer APO and other apps read too.
pub fn text(bands: &[f32], preamp: f32) -> String {
    let mut lines = vec![format!("Preamp: {:.1} dB", preamp)];
    for (index, gain) in bands.iter().enumerate().take(FREQUENCIES.len()) {
        lines.push(format!(
            "Filter {}: ON PK Fc {} Hz Gain {:.1} dB Q 1.41",
            index + 1,
            FREQUENCIES[index] as i64,
            gain
        ));
    }
    lines.join("\n") + "\n"
}

/// "Apple AirPods Max FixedBandEQ.txt" is "Apple AirPods Max".
pub fn name_from_file(file: &str) -> String {
    let file_name = file.rsplit('/').next().unwrap_or(file);
    let stem = match file_name.rfind('.') {
        Some(0) | None => file_name,
        Some(index) => &file_name[..index],
    };
    let mut name = stem.to_string();
    for suffix in [" FixedBandEQ", " ParametricEQ", " GraphicEQ"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            name = stripped.to_string();
            break;
        }
    }
    name.trim().to_string()
}

// MARK: - Reading

/// One `Filter 1: ON PK Fc 105 Hz Gain 6.2 dB Q 0.70` line. A filter switched off, or of
/// a kind that is not a bell or a shelf, is not one.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Bell,
    LowShelf,
    HighShelf,
}

struct Filter {
    kind: Kind,
    frequency: f64,
    gain: f64,
    q: f64,
}

impl Filter {
    fn new(line: &str) -> Option<Filter> {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let on = tokens.iter().position(|token| token.to_uppercase() == "ON")?;
        if on + 1 >= tokens.len() {
            return None;
        }
        let kind = match tokens[on + 1].to_uppercase().as_str() {
            "PK" | "PEQ" => Kind::Bell,
            "LSC" | "LS" | "LSQ" => Kind::LowShelf,
            "HSC" | "HS" | "HSQ" => Kind::HighShelf,
            _ => return None,
        };
        let value = |key: &str| -> Option<f64> {
            let index = tokens.iter().position(|token| token.to_lowercase() == key)?;
            if index + 1 >= tokens.len() {
                return None;
            }
            tokens[index + 1].parse().ok()
        };
        let frequency = value("fc").filter(|frequency| *frequency > 0.0)?;
        let gain = value("gain")?;
        // A shelf with no Q given is Equalizer APO's default slope, near enough 0.71.
        let default_q = if matches!(kind, Kind::Bell) { 1.41 } else { 0.71 };
        let q = value("q").filter(|q| *q > 0.0).unwrap_or(default_q);
        Some(Filter {
            kind,
            frequency,
            gain,
            q,
        })
    }

    fn response(&self, frequency: f64) -> f64 {
        match self.kind {
            Kind::Bell => {
                // Q to bandwidth in octaves, the way the cookbook relates them.
                let octaves = 2.0 / std::f64::consts::LN_2 * (1.0 / (2.0 * self.q)).asinh();
                Biquad::peaking(self.frequency, self.gain, octaves, SAMPLE_RATE).response(frequency, SAMPLE_RATE)
            }
            Kind::LowShelf => {
                Biquad::low_shelf(self.frequency, self.gain, self.q, SAMPLE_RATE).response(frequency, SAMPLE_RATE)
            }
            Kind::HighShelf => {
                Biquad::high_shelf(self.frequency, self.gain, self.q, SAMPLE_RATE).response(frequency, SAMPLE_RATE)
            }
        }
    }
}

/// The filters as they are, when they are bells on these ten bands: AutoEQ's
/// FixedBandEQ, or this app's own export.
fn ten_bands(filters: &[Filter]) -> Option<Vec<f32>> {
    let mut bands = vec![0.0f32; BAND_COUNT];
    let mut used: Vec<usize> = Vec::new();
    for filter in filters {
        if !matches!(filter.kind, Kind::Bell) {
            return None;
        }
        if !(1.2..=1.7).contains(&filter.q) {
            return None;
        }
        let index = FREQUENCIES
            .iter()
            .position(|frequency| (frequency - filter.frequency).abs() / frequency < 0.1)?;
        if used.contains(&index) {
            return None;
        }
        used.push(index);
        bands[index] = clamp(filter.gain as f32);
    }
    Some(bands)
}

/// The ten gains whose combined response meets `target` at each band's centre. The bells
/// overlap, so a band's own gain is not the curve's height there; a few rounds of
/// correcting each by what is still missing settles it.
pub fn fit(target: impl Fn(f64) -> f64) -> Vec<f32> {
    let centres = FREQUENCIES;
    let goal: Vec<f64> = centres.iter().map(|&frequency| target(frequency)).collect();
    let mut gains = goal.clone();
    for _ in 0..60 {
        let response: Vec<f64> = centres
            .iter()
            .map(|&frequency| {
                centres
                    .iter()
                    .zip(gains.iter())
                    .map(|(&band_frequency, &gain)| {
                        Biquad::peaking(band_frequency, gain, BANDWIDTH_OCTAVES, SAMPLE_RATE)
                            .response(frequency, SAMPLE_RATE)
                    })
                    .sum::<f64>()
            })
            .collect();
        for index in gains.iter_mut().enumerate() {
            let (index, gain) = index;
            *gain = (*gain + goal[index] - response[index]).clamp(-24.0, 24.0);
        }
    }
    gains
        .iter()
        .map(|gain| clamp(((gain * 10.0).round() / 10.0) as f32))
        .collect()
}

/// Linear on a log-frequency axis, held flat past either end.
fn interpolate(points: &[(f64, f64)], frequency: f64) -> f64 {
    let (Some(&(first_f, first_g)), Some(&(last_f, last_g))) = (points.first(), points.last()) else {
        return 0.0;
    };
    if frequency <= first_f {
        return first_g;
    }
    if frequency >= last_f {
        return last_g;
    }
    let upper = points
        .iter()
        .position(|(f, _)| *f >= frequency)
        .unwrap_or(points.len() - 1);
    let (f0, g0) = points[upper - 1];
    let (f1, g1) = points[upper];
    let t = (frequency.ln() - f0.ln()) / (f1.ln() - f0.ln());
    g0 + (g1 - g0) * t
}

fn numbers(text: &str) -> Vec<f64> {
    let mut values = Vec::new();
    let mut token = String::new();
    let flush = |token: &mut String, values: &mut Vec<f64>| {
        if !token.is_empty() {
            if let Ok(value) = token.parse::<f64>() {
                values.push(value);
            }
            token.clear();
        }
    };
    for character in text.chars() {
        if character.is_numeric() || character == '.' || character == '-' || character == '+' {
            token.push(character);
        } else {
            flush(&mut token, &mut values);
        }
    }
    flush(&mut token, &mut values);
    values
}

fn clamp(gain: f32) -> f32 {
    gain.clamp(GAIN_MIN, GAIN_MAX)
}
