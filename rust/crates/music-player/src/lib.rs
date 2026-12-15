//! The one player: sources, decoding, gapless, crossfade, DSP, output, analysis taps.
//! See AGENTS.md.
//!
//! Drawing stays in each UI; everything that decides what is heard, and what the
//! visualisers read, is here, once.

pub mod backend;
pub mod beatmatch;
pub mod decode;
pub mod dsp;
pub mod fft;
pub mod flac_skip;
pub mod http;
pub mod import;
pub mod log;
pub mod mixer;
pub mod output;
pub mod palette;
pub mod presets;
pub mod profiles;
pub mod programs;
pub mod queue_output;
pub mod sample_buffer;
pub mod source;
pub mod spectrum;
pub mod stores;
pub mod stretch;
pub mod track;
#[cfg(all(target_os = "linux", feature = "system-output"))]
pub mod video;
#[cfg(all(target_os = "linux", feature = "system-output"))]
pub mod video_player;
pub mod viz;
