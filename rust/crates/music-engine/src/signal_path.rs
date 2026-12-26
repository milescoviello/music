use music_analysis::bandwidth::Reach;
use music_core::models::Song;
use music_player::backend::DirectReading;
use music_player::dsp::{DspParameters, EnhancementPart, leveling_gain};
use music_player::output::PlayingFormat;
use serde::{Deserialize, Serialize};

use crate::context::{Delivery, Variant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    Keeps,
    Changes,
    Lossy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepKind {
    Source,
    Delivery,
    Decoder,
    Resampler,
    Speed,
    Leveling,
    Equalizer,
    Enhancement,
    Limiter,
    Fade,
    Volume,
    Output,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub kind: StepKind,
    pub title: String,
    pub detail: String,
    pub effect: Effect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    NotPlaying,
    BitPerfect,
    Lossless,
    LossySource,
    Lossy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalPath {
    pub verdict: Verdict,
    pub high_resolution: bool,
    pub summary: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputKind {
    BuiltIn,
    Wired,
    Usb,
    Bluetooth,
    AirPlay,
    CarPlay,
    Hdmi,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutputRoute {
    pub name: String,
    pub kind: OutputKind,
    pub rate: Option<u32>,
    pub shared: Option<bool>,
    pub bits: Option<u32>,
    pub scales_samples: bool,
}

impl OutputRoute {
    pub fn from_sink(id: &str, name: &str) -> Self {
        let id = id.to_lowercase();
        let kind = if id.starts_with("bluez") {
            OutputKind::Bluetooth
        } else if id.contains("usb") {
            OutputKind::Usb
        } else if id.contains("hdmi") || id.contains("displayport") {
            OutputKind::Hdmi
        } else if id.contains("pci") || id.contains("platform") {
            OutputKind::BuiltIn
        } else {
            OutputKind::Unknown
        };
        OutputRoute {
            name: name.to_string(),
            kind,
            rate: None,
            shared: Some(true),
            bits: None,
            scales_samples: false,
        }
    }

    pub fn alone(id: &str, name: &str, reading: &DirectReading) -> Self {
        OutputRoute {
            shared: Some(false),
            bits: reading.bits,
            scales_samples: reading.scales_samples,
            ..Self::from_sink(id, name)
        }
    }
}

pub struct Inputs<'a> {
    pub song: &'a Song,
    pub format: Option<&'a PlayingFormat>,
    pub delivery: Option<Delivery>,
    pub dsp: &'a DspParameters,
    pub equalizer_name: Option<&'a str>,
    pub route: Option<&'a OutputRoute>,
    pub reach: Option<Reach>,
    pub checking: bool,
}

pub fn build(inputs: &Inputs) -> SignalPath {
    let Some(format) = inputs.format else {
        return SignalPath {
            verdict: Verdict::NotPlaying,
            high_resolution: false,
            summary: "Not playing".to_string(),
            steps: Vec::new(),
        };
    };
    let source = &format.source;
    let mut steps = vec![source_step(inputs, format)];
    if let Some(delivery) = inputs.delivery {
        steps.push(delivery_step(delivery));
    }
    steps.push(decoder_step(format));
    if source.sample_rate != format.output_rate {
        steps.push(Step {
            kind: StepKind::Resampler,
            title: "Resampler".to_string(),
            detail: format!(
                "{} › {}, the output's rate",
                kilohertz(source.sample_rate),
                kilohertz(format.output_rate)
            ),
            effect: Effect::Changes,
        });
    }
    if (format.speed - 1.0).abs() > 1e-6 {
        steps.push(Step {
            kind: StepKind::Speed,
            title: "Speed".to_string(),
            detail: format!("{}× with the pitch kept", trim(format.speed)),
            effect: Effect::Changes,
        });
    }
    steps.extend(processing_steps(inputs));
    let fade = if format.crossfading {
        Some(("Fading in over the track before".to_string(), Effect::Changes))
    } else {
        format
            .fade_planned
            .as_ref()
            .map(|plan| (planned_fade(plan), Effect::Keeps))
    };
    if let Some((detail, effect)) = fade {
        steps.push(Step {
            kind: StepKind::Fade,
            title: "Fade".to_string(),
            detail,
            effect,
        });
    }
    if format.volume < 1.0 {
        steps.push(Step {
            kind: StepKind::Volume,
            title: "Sleep timer".to_string(),
            detail: "Fading to silence".to_string(),
            effect: Effect::Changes,
        });
    }
    steps.push(output_step(inputs, format));
    verdict(inputs, format, steps)
}

fn planned_fade(plan: &music_player::mixer::FadePlan) -> String {
    let tenths = |seconds: f64| trim((seconds * 10.0).round() / 10.0);
    match (&plan.beats, &plan.plain_because) {
        (Some(beats), _) => {
            let bpm = 60.0 * beats.beats as f64 / beats.overlap().max(0.001);
            let ending = if beats.cut > 0.0 {
                format!("ending {} s early", tenths(beats.cut))
            } else {
                "at the end".to_string()
            };
            let speed = if (beats.rate - 1.0).abs() >= 0.0005 {
                format!(", the next at {:.1}% speed", beats.rate * 100.0)
            } else {
                String::new()
            };
            let section = if beats.at_section_start {
                " from a section change"
            } else {
                ""
            };
            let bars = if beats.on_the_bar { " bar on bar" } else { "" };
            format!(
                "{} s into the next track{section}, {ending}, beat-matched{bars}: {} beats at about {bpm:.0} BPM{speed}",
                tenths(beats.overlap()),
                beats.beats
            )
        }
        (None, Some(why)) => format!(
            "{} s into the next track, at the end, a plain fade: {why}",
            trim(plan.overlap)
        ),
        (None, None) => format!("{} s into the next track, at the end", trim(plan.overlap)),
    }
}

fn source_step(inputs: &Inputs, format: &PlayingFormat) -> Step {
    let source = &format.source;
    let mut parts = vec![codec_name(&source.codec)];
    if let Some(rate) = inputs.song.bit_rate.filter(|r| *r > 0) {
        parts.push(format!("{} kbps", group_thousands(rate)));
    }
    let mut shape = vec![kilohertz(source.sample_rate)];
    if let Some(bits) = source.bits {
        shape.push(format!("{bits}-bit"));
    }
    shape.push(channels(source.channels));
    parts.push(shape.join(" / "));
    let mut detail = parts.join(" · ");
    let mut effect = if source.lossless { Effect::Keeps } else { Effect::Lossy };
    if format.converted {
        detail = format!("The server's conversion, {detail}: the file itself would not open here");
        effect = Effect::Lossy;
    }
    if source.lossless {
        match inputs.reach {
            Some(Reach::LossySource { cutoff_hz }) => {
                detail.push_str(&format!(
                    "\nIts sound stops at {} kHz, as a lossy encoder's does: probably made from a lossy file",
                    trim((cutoff_hz / 100.0).round() as f64 / 10.0)
                ));
                effect = Effect::Lossy;
            }
            Some(Reach::Upsampled { cutoff_hz }) => detail.push_str(&format!(
                "\nNothing above {} kHz: probably made from a 44.1 or 48 kHz master",
                trim((cutoff_hz / 100.0).round() as f64 / 10.0)
            )),
            Some(Reach::Full) => detail.push_str("\nIts sound reaches the top of the range"),
            None if inputs.checking => detail.push_str("\nChecking its spectrum…"),
            None => {}
        }
    }
    Step {
        kind: StepKind::Source,
        title: "Source".to_string(),
        detail,
        effect,
    }
}

fn delivery_step(delivery: Delivery) -> Step {
    let (title, detail, effect) = match delivery {
        Delivery::Download => (
            "Downloaded",
            "Played from its file on this device".to_string(),
            Effect::Keeps,
        ),
        Delivery::Cache => (
            "Cached",
            "Played from a copy kept on this device".to_string(),
            Effect::Keeps,
        ),
        Delivery::Peer => (
            "Another device",
            "Streamed from its download there".to_string(),
            Effect::Keeps,
        ),
        Delivery::Offline => ("On this device", "A copy kept for offline".to_string(), Effect::Keeps),
        Delivery::Stream(Variant::Original, network) => (
            "Streamed",
            format!("The original file, over {}", network_name(network)),
            Effect::Keeps,
        ),
        Delivery::Stream(Variant::Mp3, network) => (
            "Streamed",
            format!("Converted to MP3 by the server, over {}", network_name(network)),
            Effect::Lossy,
        ),
    };
    Step {
        kind: StepKind::Delivery,
        title: title.to_string(),
        detail,
        effect,
    }
}

fn decoder_step(format: &PlayingFormat) -> Step {
    let source = &format.source;
    let (detail, effect) = match source.bits {
        // Float holds 24 bits exactly; a 32-bit integer loses its lowest 8.
        Some(bits) if bits > 24 => (format!("{bits}-bit integer › 32-bit float"), Effect::Changes),
        Some(bits) => (format!("{bits}-bit integer › 32-bit float"), Effect::Keeps),
        None => (format!("{} › 32-bit float", codec_name(&source.codec)), Effect::Keeps),
    };
    Step {
        kind: StepKind::Decoder,
        title: "Decoder".to_string(),
        detail,
        effect,
    }
}

fn processing_steps(inputs: &Inputs) -> Vec<Step> {
    let dsp = inputs.dsp;
    let mut steps = Vec::new();
    if dsp.loudness_leveling {
        let (detail, effect) = match leveling_gain(inputs.song.replay_gain.as_ref(), true, dsp.preamp, dsp.limiter) {
            Some(gain) if gain.abs() < 0.05 => ("0.0 dB".to_string(), Effect::Keeps),
            Some(gain) => (format!("{gain:+.1} dB"), Effect::Changes),
            None => ("No ReplayGain in the file: left as it is".to_string(), Effect::Keeps),
        };
        steps.push(Step {
            kind: StepKind::Leveling,
            title: "Volume leveling".to_string(),
            detail,
            effect,
        });
    }
    let flat = dsp.is_equalizer_flat();
    if !flat {
        let name = inputs
            .equalizer_name
            .filter(|n| !n.is_empty())
            .unwrap_or("A curve of its own");
        let detail = if dsp.equalizer_preamp.abs() > 0.05 {
            format!("{name}, preamp {:+.1} dB", dsp.equalizer_preamp)
        } else {
            name.to_string()
        };
        steps.push(Step {
            kind: StepKind::Equalizer,
            title: "Equalizer".to_string(),
            detail,
            effect: Effect::Changes,
        });
    }
    let enhancement = &dsp.enhancement;
    if enhancement.is_heard() {
        let parts: Vec<String> = EnhancementPart::ALL
            .into_iter()
            .filter(|part| enhancement.level(*part) > 0.0)
            .map(|part| format!("{} {:.0}%", part.title(), enhancement.level(part) * 100.0))
            .collect();
        steps.push(Step {
            kind: StepKind::Enhancement,
            title: "Sound enhancement".to_string(),
            detail: parts.join(", "),
            effect: Effect::Changes,
        });
    }
    if dsp.limiter && (dsp.loudness_leveling || !flat || enhancement.is_heard()) {
        steps.push(Step {
            kind: StepKind::Limiter,
            title: "Limiter".to_string(),
            detail: "Holds peaks under −1 dBFS".to_string(),
            effect: Effect::Changes,
        });
    }
    steps
}

fn output_step(inputs: &Inputs, format: &PlayingFormat) -> Step {
    let source = &format.source;
    let route = inputs.route;
    let rate = route.and_then(|r| r.rate).unwrap_or(format.output_rate);
    let mut detail = format!(
        "{}{} / Stereo · {} ms",
        route.map(|r| format!("{} · ", r.name)).unwrap_or_default(),
        kilohertz(rate),
        (format.latency * 1000.0).round()
    );
    let mut effect = Effect::Keeps;
    match route.and_then(|r| r.shared) {
        Some(true) => detail.push_str("\nShared: the sound server mixes in any other app's sound"),
        Some(false) => detail.push_str("\nExclusive: no other app's sound is mixed in"),
        None => {}
    }
    if let Some(bits) = route.and_then(|r| r.bits) {
        detail.push_str(&format!(", {bits}-bit"));
        if source.bits.is_some_and(|b| b > bits) {
            effect = Effect::Changes;
        }
    }
    if route.is_some_and(|r| r.scales_samples) {
        detail.push_str("\nIts volume is set in the samples: at 100% they are left as they are");
        effect = Effect::Changes;
    }
    if rate != format.output_rate {
        detail.push_str(&format!(
            "\nThe system resamples from {}",
            kilohertz(format.output_rate)
        ));
        effect = Effect::Changes;
    }
    match route.map(|r| r.kind) {
        Some(OutputKind::Bluetooth) => {
            detail.push_str("\nBluetooth sends the sound compressed, losing some of it");
            effect = Effect::Lossy;
        }
        Some(OutputKind::AirPlay) => {
            detail.push_str("\nAirPlay sends 44.1 kHz / 16-bit, losslessly");
            if source.sample_rate > 44_100 || source.bits.is_some_and(|b| b > 16) {
                effect = Effect::Changes;
            }
        }
        Some(OutputKind::CarPlay) => {
            detail.push_str("\nCarPlay sets a rate of its own");
            effect = Effect::Changes;
        }
        _ => {}
    }
    Step {
        kind: StepKind::Output,
        title: "Output".to_string(),
        detail,
        effect,
    }
}

fn verdict(inputs: &Inputs, format: &PlayingFormat, steps: Vec<Step>) -> SignalPath {
    let source = &format.source;
    let lossy_source = source.lossless
        && !format.converted
        && matches!(inputs.reach, Some(Reach::LossySource { .. }))
        && steps
            .iter()
            .filter(|s| s.kind != StepKind::Source)
            .all(|s| s.effect != Effect::Lossy);
    let lossy: Vec<&Step> = steps.iter().filter(|s| s.effect == Effect::Lossy).collect();
    let changed: Vec<&Step> = steps.iter().filter(|s| s.effect == Effect::Changes).collect();
    let (verdict, summary) = if lossy_source {
        (
            Verdict::LossySource,
            "Lossless file, probably from a lossy source".to_string(),
        )
    } else if let Some(first) = lossy.first() {
        (Verdict::Lossy, format!("Lossy: {}", lossy_reason(first, format)))
    } else if !changed.is_empty() {
        let names: Vec<String> = changed.iter().map(|s| s.title.to_lowercase()).collect();
        (Verdict::Lossless, format!("Lossless, changed by {}", list(&names)))
    } else {
        (Verdict::BitPerfect, "Bit-perfect".to_string())
    };
    let device_rate = inputs.route.and_then(|r| r.rate).unwrap_or(format.output_rate);
    let high_resolution = matches!(verdict, Verdict::BitPerfect | Verdict::Lossless)
        && (source.sample_rate > 48_000 || source.bits.is_some_and(|b| b > 16))
        && format.output_rate.min(device_rate) >= source.sample_rate
        && !matches!(inputs.route.map(|r| r.kind), Some(OutputKind::AirPlay))
        && !matches!(inputs.reach, Some(Reach::Upsampled { .. }));
    SignalPath {
        verdict,
        high_resolution,
        summary,
        steps,
    }
}

fn lossy_reason(step: &Step, format: &PlayingFormat) -> String {
    match step.kind {
        StepKind::Source if format.converted => "the server's conversion".to_string(),
        StepKind::Source => format!("{} source", codec_name(&format.source.codec)),
        StepKind::Delivery => "converted to MP3 by the server".to_string(),
        StepKind::Output => "Bluetooth".to_string(),
        _ => step.title.to_lowercase(),
    }
}

fn codec_name(codec: &str) -> String {
    match codec {
        "flac" => "FLAC".to_string(),
        "alac" => "ALAC".to_string(),
        "mp3" => "MP3".to_string(),
        "aac" => "AAC".to_string(),
        "vorbis" => "Vorbis".to_string(),
        "opus" => "Opus".to_string(),
        "wavpack" => "WavPack".to_string(),
        pcm if pcm.starts_with("pcm") => "PCM".to_string(),
        other => other.to_uppercase(),
    }
}

fn kilohertz(rate: u32) -> String {
    format!("{} kHz", trim(rate as f64 / 1000.0))
}

fn channels(count: usize) -> String {
    match count {
        1 => "Mono".to_string(),
        2 => "Stereo".to_string(),
        n => format!("{n} channels"),
    }
}

fn network_name(network: crate::context::Network) -> &'static str {
    match network {
        crate::context::Network::Wifi => "Wi-Fi",
        crate::context::Network::Cellular => "cellular",
        crate::context::Network::Wired => "a wired network",
        crate::context::Network::Offline => "no network",
    }
}

fn trim(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn group_thousands(value: i64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl crate::app::App {
    pub fn signal_path(
        self: &std::sync::Arc<Self>,
        route: Option<OutputRoute>,
        equalizer_name: Option<String>,
    ) -> SignalPath {
        let snapshot = self.engine().map(|engine| engine.snapshot()).unwrap_or_default();
        let dsp = self.audio.dsp.current();
        let audio = self.audio.state();
        let reading = self.sound_output.get().and_then(|output| output.direct_reading());
        let alone = reading.as_ref().filter(|r| r.bits.is_some());
        let route = route.or_else(|| {
            audio.output.as_ref().map(|d| match alone {
                Some(reading) => OutputRoute::alone(&d.id, &d.name, reading),
                None => OutputRoute::from_sink(&d.id, &d.name),
            })
        });
        let equalizer_name = equalizer_name.or_else(|| audio.equalizer.then(|| audio.preset_name.clone()));
        let fallback = Song::default();
        let song = snapshot.current.as_ref().unwrap_or(&fallback);
        if snapshot.playing_format.is_some() {
            crate::spectrum_checks::SpectrumChecks::request(self, song);
        }
        build(&Inputs {
            song,
            format: snapshot.playing_format.as_ref(),
            delivery: snapshot.delivery,
            dsp: &dsp,
            equalizer_name: equalizer_name.as_deref(),
            route: route.as_ref(),
            reach: self.spectrum_checks.get(self, &song.id).flatten(),
            checking: self.spectrum_checks.is_running(&song.id),
        })
    }
}

#[cfg(test)]
mod tests;
