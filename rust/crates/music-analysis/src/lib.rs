//! One pass over a track's samples, for everything the apps show and use about how a song
//! sounds: loudness, a spectrogram, tempo and beats, key and chords, sections, a
//! fingerprint, where the voice is, and the MusiCNN tags and similarity vector. Every
//! value is estimated from the audio.
//!
//! The pass decodes once, at the file's own rate, and feeds three streams from it: the
//! stereo signal to the loudness meter, a 22.05 kHz mono signal to the short-time Fourier
//! transform every musical feature reads, and a 16 kHz mono signal to the network's mel
//! frontend. Nothing holds the whole decoded track.

mod band_edge;
pub mod bandwidth;
mod detail;
pub mod document;
pub mod duplicates;
mod features;
mod fingerprint;
mod loudness;
pub mod model;
mod pass;
mod rhythm;
mod structure;
mod summary;
mod tonal;
mod vocals;

pub use detail::{detail_file, detail_samples};
pub use document::Analysis;
pub use fingerprint::{Fingerprint, SAME_RECORDING, likeness, likeness_of_words, same_recording};
pub use model::Model;
pub use pass::{Failure, Outcome, analyse_file, analyse_location, analyse_samples};

/// Bumped whenever the analysis changes in a way that makes stored results stale.
pub const VERSION: u32 = 4;

/// Longer than this is a whole concert or a broadcast: not analysed.
pub const MAX_SECONDS: f64 = 3.0 * 3600.0;
