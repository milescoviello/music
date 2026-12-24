mod band_edge;
pub mod bandwidth;
mod detail;
pub mod document;
pub mod duplicates;
#[cfg(feature = "model")]
pub mod end_beats;
mod features;
mod fingerprint;
mod loudness;
mod mel;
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

pub const VERSION: u32 = 4;

/// Longer than this is a whole concert or a broadcast: not analysed.
pub const MAX_SECONDS: f64 = 3.0 * 3600.0;
