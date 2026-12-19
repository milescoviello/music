//! The web player's signal path: the file, how it is streamed, and the browser, which
//! decodes it and mixes it with every other sound at the device's rate, so the best it can
//! be is lossless, never bit-perfect. The same light and words as the apps' (the engine's
//! `signal_path`), from what the page can know.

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
    Lossy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub verdict: Verdict,
    pub summary: String,
    pub steps: Vec<Step>,
}

const LOSSLESS: [&str; 7] = ["flac", "wav", "aiff", "aif", "alac", "wv", "ape"];

/// `converted`: the server's FLAC conversion plays, the browser having failed to decode
/// the file; `volume`: the page's, 0 to 1.
pub fn path(song: Option<&Value>, converted: bool, volume: f64) -> Path {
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
    let mut steps = vec![
        Step {
            title: "Source",
            detail: source.join(" · "),
            effect: if lossless { Effect::Keeps } else { Effect::Lossy },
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
            detail: "Decodes to 32-bit float and mixes with other sound at the device's rate".to_string(),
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
    let (verdict, summary) = if lossless {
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
        let made = path(Some(&song), false, 1.0);
        assert_eq!(made.verdict, Verdict::Lossless);
        assert_eq!(made.summary, "Lossless, changed by the browser");
        assert_eq!(made.steps[0].detail, "FLAC · 1411 kbps · 44.1 kHz / 16-bit / Stereo");
        let quieter = path(Some(&song), false, 0.5);
        assert_eq!(quieter.summary, "Lossless, changed by the browser and volume");
    }

    #[test]
    fn an_mp3_is_lossy_and_a_conversion_says_so() {
        let mp3 = json!({"suffix": "mp3", "bitRate": 320, "samplingRate": 44100});
        let made = path(Some(&mp3), false, 1.0);
        assert_eq!(made.verdict, Verdict::Lossy);
        assert_eq!(made.summary, "Lossy: MP3 source");
        let alac = json!({"suffix": "alac", "samplingRate": 96000, "bitDepth": 24});
        let converted = path(Some(&alac), true, 1.0);
        assert!(converted.steps[1].detail.starts_with("Converted to FLAC by the server"));
        assert_eq!(converted.verdict, Verdict::Lossless);
    }

    #[test]
    fn nothing_is_not_playing() {
        assert_eq!(path(None, false, 1.0).verdict, Verdict::NotPlaying);
    }
}
