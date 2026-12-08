//! The one player: sources, decoding, gapless, crossfade, DSP, output, analysis taps.
//! See rust/PORT.md.
//!
//! The Swift files this crate ports: `App/Core/{AudioOutput, AudioSampleBuffer, AudioTap,
//! AudioSettings, DSP, EqualizerProfiles, SeekbarLevels, BeatMatch, RhythmStore,
//! VisualizerHost, VisualizerPalette, VisualizerProgram}.swift` and
//! `Linux/Sources/MusicLogic/Audio/*.swift` plus the Linux output in
//! `Linux/Sources/MusicLogic/Platform/`. Drawing stays in each UI; everything that decides
//! what is heard — and what the visualisers read — is here, once.

pub mod backend;
pub mod beatmatch;
pub mod decode;
pub mod dsp;
pub mod fft;
pub mod flac_skip;
pub mod http;
pub mod import;
pub mod output;
pub mod palette;
pub mod presets;
pub mod programs;
pub mod profiles;
pub mod sample_buffer;
pub mod spectrum;
pub mod stores;
pub mod track;
#[cfg(target_os = "linux")]
pub mod video;
#[cfg(target_os = "linux")]
pub mod video_player;
pub mod viz;
pub mod log;
pub mod mixer;
pub mod source;
pub mod stretch;
pub mod queue_output;
