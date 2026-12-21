use music_engine::signal_path::{self as path, OutputKind, OutputRoute};

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum SignalVerdict {
    NotPlaying,
    BitPerfect,
    Lossless,
    LossySource,
    Lossy,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum SignalEffect {
    Keeps,
    Changes,
    Lossy,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum SignalStepKind {
    Source,
    Delivery,
    Decoder,
    Resampler,
    Speed,
    Leveling,
    Equalizer,
    Limiter,
    Fade,
    Volume,
    Output,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum AudioPortKind {
    BuiltIn,
    Wired,
    Usb,
    Bluetooth,
    AirPlay,
    CarPlay,
    Hdmi,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SignalStep {
    pub kind: SignalStepKind,
    pub title: String,
    pub detail: String,
    pub effect: SignalEffect,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SignalPathInfo {
    pub verdict: SignalVerdict,
    pub high_resolution: bool,
    pub summary: String,
    pub steps: Vec<SignalStep>,
}

#[uniffi::export]
pub fn signal_path(
    output_name: String,
    output_kind: AudioPortKind,
    output_rate: Option<u32>,
    equalizer_name: Option<String>,
) -> Option<SignalPathInfo> {
    let app = crate::app_slot().lock().unwrap().clone()?;
    let route = OutputRoute {
        name: output_name,
        kind: kind(output_kind),
        rate: output_rate,
        shared: None,
    };
    Some(info(app.signal_path(Some(route), equalizer_name)))
}

fn kind(port: AudioPortKind) -> OutputKind {
    match port {
        AudioPortKind::BuiltIn => OutputKind::BuiltIn,
        AudioPortKind::Wired => OutputKind::Wired,
        AudioPortKind::Usb => OutputKind::Usb,
        AudioPortKind::Bluetooth => OutputKind::Bluetooth,
        AudioPortKind::AirPlay => OutputKind::AirPlay,
        AudioPortKind::CarPlay => OutputKind::CarPlay,
        AudioPortKind::Hdmi => OutputKind::Hdmi,
        AudioPortKind::Unknown => OutputKind::Unknown,
    }
}

fn info(made: path::SignalPath) -> SignalPathInfo {
    SignalPathInfo {
        verdict: match made.verdict {
            path::Verdict::NotPlaying => SignalVerdict::NotPlaying,
            path::Verdict::BitPerfect => SignalVerdict::BitPerfect,
            path::Verdict::Lossless => SignalVerdict::Lossless,
            path::Verdict::LossySource => SignalVerdict::LossySource,
            path::Verdict::Lossy => SignalVerdict::Lossy,
        },
        high_resolution: made.high_resolution,
        summary: made.summary,
        steps: made
            .steps
            .into_iter()
            .map(|step| SignalStep {
                kind: match step.kind {
                    path::StepKind::Source => SignalStepKind::Source,
                    path::StepKind::Delivery => SignalStepKind::Delivery,
                    path::StepKind::Decoder => SignalStepKind::Decoder,
                    path::StepKind::Resampler => SignalStepKind::Resampler,
                    path::StepKind::Speed => SignalStepKind::Speed,
                    path::StepKind::Leveling => SignalStepKind::Leveling,
                    path::StepKind::Equalizer => SignalStepKind::Equalizer,
                    path::StepKind::Limiter => SignalStepKind::Limiter,
                    path::StepKind::Fade => SignalStepKind::Fade,
                    path::StepKind::Volume => SignalStepKind::Volume,
                    path::StepKind::Output => SignalStepKind::Output,
                },
                title: step.title,
                detail: step.detail,
                effect: match step.effect {
                    path::Effect::Keeps => SignalEffect::Keeps,
                    path::Effect::Changes => SignalEffect::Changes,
                    path::Effect::Lossy => SignalEffect::Lossy,
                },
            })
            .collect(),
    }
}

#[uniffi::export(with_foreign)]
pub trait AudioSessionStarter: Send + Sync {
    fn activate(&self) -> bool;
}

#[uniffi::export]
pub fn register_audio_session_starter(starter: std::sync::Arc<dyn AudioSessionStarter>) {
    #[cfg(target_vendor = "apple")]
    music_player::backend::apple::set_session_starter(Box::new(move || starter.activate()));
    #[cfg(not(target_vendor = "apple"))]
    drop(starter);
}
