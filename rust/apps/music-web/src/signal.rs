//! The web player's signal path: the file, how it is streamed, and the browser, which
//! decodes it and mixes it with every other sound at the device's rate, so the best it can
//! be is lossless, never bit-perfect. The same light and words as the apps' (the engine's
//! `signal_path`), from what the page can know: the song, the server's check of where its
//! spectrum stops, and the rate Web Audio runs at.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Keeps,
    Changes,
    Lossy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub title: &'static str,
    pub detail: String,
    pub effect: Effect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    NotPlaying,
    Lossless,
    LossySource,
    Lossy,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reach {
    Full,
    LossySource { cutoff_hz: f64 },
    Upsampled { cutoff_hz: f64 },
}

impl Reach {
    /// The server's words, `{"kind", "cutoff_hz"}`; None for none, or a kind not known here.
    pub fn from_json(value: &Value) -> Option<Reach> {
        let cutoff_hz = value["cutoff_hz"].as_f64();
        match value["kind"].as_str()? {
            "full" => Some(Reach::Full),
            "lossySource" => Some(Reach::LossySource { cutoff_hz: cutoff_hz? }),
            "upsampled" => Some(Reach::Upsampled { cutoff_hz: cutoff_hz? }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Inputs {
    /// The server's FLAC conversion plays, the browser having failed to decode the file.
    pub converted: bool,
    /// The page's, 0 to 1.
    pub volume: f64,
    /// The rate the browser mixes at (Web Audio's), when it says.
    pub output_rate: Option<f64>,
    pub reach: Option<Reach>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub verdict: Verdict,
    pub summary: String,
    pub steps: Vec<Step>,
}

const LOSSLESS: [&str; 7] = ["flac", "wav", "aiff", "aif", "alac", "wv", "ape"];

pub fn path(song: Option<&Value>, inputs: Inputs) -> Path {
    let Inputs {
        converted,
        volume,
        output_rate,
        reach,
    } = inputs;
    let Some(song) = song else {
        return Path {
            verdict: Verdict::NotPlaying,
            summary: "Not playing".to_string(),
            steps: Vec::new(),
        };
    };
    let suffix = song["suffix"].as_str().unwrap_or("").to_lowercase();
    let lossless = LOSSLESS.contains(&suffix.as_str());
    let rate = song["samplingRate"].as_i64().filter(|r| *r > 0);
    let mut shape = Vec::new();
    if let Some(rate) = rate {
        shape.push(kilohertz(rate));
    }
    if let Some(bits) = song["bitDepth"].as_i64().filter(|b| *b > 0 && lossless) {
        shape.push(format!("{bits}-bit"));
    }
    shape.push(match song["channelCount"].as_i64() {
        Some(1) => "Mono".to_string(),
        Some(n) if n > 2 => format!("{n} channels"),
        _ => "Stereo".to_string(),
    });
    let mut source = vec![suffix.to_uppercase()];
    if let Some(kbps) = song["bitRate"].as_i64().filter(|b| *b > 0) {
        source.push(format!("{kbps} kbps"));
    }
    source.push(shape.join(" / "));
    let mut detail = source.join(" · ");
    let mut source_effect = if lossless { Effect::Keeps } else { Effect::Lossy };
    if lossless {
        match reach {
            Some(Reach::LossySource { cutoff_hz }) => {
                detail.push_str(&format!(
                    "\nIts sound stops at {} kHz, as a lossy encoder's does: probably made from a lossy file",
                    tenths(cutoff_hz)
                ));
                source_effect = Effect::Lossy;
            }
            Some(Reach::Upsampled { cutoff_hz }) => detail.push_str(&format!(
                "\nNothing above {} kHz: probably made from a 44.1 or 48 kHz master",
                tenths(cutoff_hz)
            )),
            Some(Reach::Full) => detail.push_str("\nIts sound reaches the top of the range"),
            None => {}
        }
    }
    let browser = match (output_rate, rate) {
        (Some(device), Some(file)) if (device - file as f64).abs() >= 1.0 => format!(
            "Decodes to 32-bit float, resamples it from {} to {}, and mixes it with other sound",
            kilohertz(file),
            kilohertz(device as i64)
        ),
        (Some(device), _) => format!(
            "Decodes to 32-bit float and mixes it with other sound at {}",
            kilohertz(device as i64)
        ),
        (None, _) => "Decodes to 32-bit float and mixes with other sound at the device's rate".to_string(),
    };
    let mut steps = vec![
        Step {
            title: "Source",
            detail,
            effect: source_effect,
        },
        Step {
            title: "Streamed",
            detail: if converted {
                "Converted to FLAC by the server, losslessly: this browser cannot decode the file".to_string()
            } else {
                "The original file".to_string()
            },
            effect: Effect::Keeps,
        },
        Step {
            title: "Browser",
            detail: browser,
            effect: Effect::Changes,
        },
    ];
    if volume < 1.0 {
        steps.push(Step {
            title: "Volume",
            detail: format!("{}%", (volume * 100.0).round()),
            effect: Effect::Changes,
        });
    }
    let (verdict, summary) = if lossless && matches!(reach, Some(Reach::LossySource { .. })) {
        (
            Verdict::LossySource,
            "Lossless file, probably from a lossy source".to_string(),
        )
    } else if lossless {
        let changed: Vec<String> = steps
            .iter()
            .filter(|s| s.effect == Effect::Changes)
            .map(|s| s.title.to_lowercase())
            .collect();
        (
            Verdict::Lossless,
            format!("Lossless, changed by the {}", changed.join(" and ")),
        )
    } else {
        (Verdict::Lossy, format!("Lossy: {} source", suffix.to_uppercase()))
    };
    Path {
        verdict,
        summary,
        steps,
    }
}

fn tenths(hertz: f64) -> String {
    let text = format!("{:.1}", (hertz / 100.0).round() / 10.0);
    text.trim_end_matches(".0").to_string()
}

fn kilohertz(rate: i64) -> String {
    let value = rate as f64 / 1000.0;
    let text = format!("{value:.2}");
    format!("{} kHz", text.trim_end_matches('0').trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_flac_is_lossless_and_the_browser_changes_it() {
        let song = json!({"id": "s1", "suffix": "flac", "bitRate": 1411, "samplingRate": 44100, "bitDepth": 16, "channelCount": 2});
        let made = path(Some(&song), plain());
        assert_eq!(made.verdict, Verdict::Lossless);
        assert_eq!(made.summary, "Lossless, changed by the browser");
        assert_eq!(made.steps[0].detail, "FLAC · 1411 kbps · 44.1 kHz / 16-bit / Stereo");
        let quieter = path(Some(&song), Inputs { volume: 0.5, ..plain() });
        assert_eq!(quieter.summary, "Lossless, changed by the browser and volume");
    }

    #[test]
    fn an_mp3_is_lossy_and_a_conversion_says_so() {
        let mp3 = json!({"suffix": "mp3", "bitRate": 320, "samplingRate": 44100});
        let made = path(Some(&mp3), plain());
        assert_eq!(made.verdict, Verdict::Lossy);
        assert_eq!(made.summary, "Lossy: MP3 source");
        let alac = json!({"suffix": "alac", "samplingRate": 96000, "bitDepth": 24});
        let converted = path(
            Some(&alac),
            Inputs {
                converted: true,
                ..plain()
            },
        );
        assert!(converted.steps[1].detail.starts_with("Converted to FLAC by the server"));
        assert_eq!(converted.verdict, Verdict::Lossless);
    }

    #[test]
    fn nothing_is_not_playing() {
        assert_eq!(path(None, plain()).verdict, Verdict::NotPlaying);
    }

    #[test]
    fn the_servers_check_and_the_browsers_rate_are_told() {
        let song = json!({"suffix": "flac", "samplingRate": 44100, "bitDepth": 16});
        let reach = Reach::from_json(&json!({"kind": "lossySource", "cutoff_hz": 16040.0}));
        assert_eq!(reach, Some(Reach::LossySource { cutoff_hz: 16040.0 }));
        let made = path(
            Some(&song),
            Inputs {
                output_rate: Some(48000.0),
                reach,
                ..plain()
            },
        );
        assert_eq!(made.verdict, Verdict::LossySource);
        assert_eq!(made.summary, "Lossless file, probably from a lossy source");
        assert!(
            made.steps[0]
                .detail
                .ends_with("Its sound stops at 16 kHz, as a lossy encoder's does: probably made from a lossy file")
        );
        assert_eq!(
            made.steps[2].detail,
            "Decodes to 32-bit float, resamples it from 44.1 kHz to 48 kHz, and mixes it with other sound"
        );
        let same_rate = path(
            Some(&song),
            Inputs {
                output_rate: Some(44100.0),
                reach: Some(Reach::Full),
                ..plain()
            },
        );
        assert_eq!(same_rate.verdict, Verdict::Lossless);
        assert_eq!(
            same_rate.steps[2].detail,
            "Decodes to 32-bit float and mixes it with other sound at 44.1 kHz"
        );
        assert_eq!(Reach::from_json(&json!(null)), None);
    }

    fn plain() -> Inputs {
        Inputs {
            volume: 1.0,
            ..Inputs::default()
        }
    }
}
