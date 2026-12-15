//! What the pass finds, as one document: what the server stores per track, what it serves,
//! and what an app caches, in one shape. Times are seconds from the start of the track.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub version: u32,
    pub duration: f64,
    pub loudness: Loudness,
    /// Momentary loudness every 100 ms in LUFS, floored at -40: the seek bar's levels.
    pub levels: Vec<f32>,
    pub tempo: Option<Tempo>,
    pub key: Option<Key>,
    pub chords: Vec<Chord>,
    pub sections: Vec<Section>,
    /// How much the music changes at each moment: where sections were cut.
    pub novelty: Curve,
    /// RMS level in dBFS over the track.
    pub energy: Curve,
    pub spectrogram: Spectrogram,
    /// `None` without the network, which is what hears the voice.
    pub vocals: Option<Vocals>,
    /// The network's tags, most likely first.
    pub tags: Vec<Tag>,
    pub fingerprint: Fingerprint,
    pub summary: Summary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loudness {
    /// LUFS, gated, over the whole track.
    pub integrated: Option<f64>,
    /// LU between the quiet and loud parts (EBU Tech 3342).
    pub range: Option<f64>,
    /// dBTP, from 4x oversampling.
    pub true_peak: Option<f64>,
    pub sample_peak: Option<f64>,
    /// dBFS.
    pub rms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tempo {
    pub bpm: f64,
    /// How steady and clear the beat is, on the 0 to 5.32 scale the stored beats used.
    pub confidence: f64,
    pub beats: Vec<f32>,
    pub downbeats: Vec<f32>,
    /// Beats in a bar: 3 or 4.
    pub meter: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    /// "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb" or "B".
    pub tonic: String,
    /// "major" or "minor".
    pub scale: String,
    /// The profile's correlation with the music, 0 to 1.
    pub strength: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chord {
    pub start: f32,
    pub end: f32,
    /// "C", "Am", or "N" where no chord sounds.
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub start: f32,
    pub end: f32,
    /// Sections that sound alike share a letter: "A", "B", "C".
    pub group: String,
    /// "intro", "verse", "chorus", "bridge", "outro" or "section": a guess from where the
    /// section falls, how often its group returns and how loud it is.
    pub name: String,
}

/// Values at a fixed rate from the start of the track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Curve {
    /// Values per second.
    pub rate: f32,
    pub values: Vec<f32>,
}

/// A grid of levels: `bands` rows, one column every `1 / rate` seconds, column after
/// column, 0 for the track's quietest and 255 for its loudest, in base64.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spectrogram {
    pub bands: u16,
    pub rate: f32,
    pub low_hz: f32,
    pub high_hz: f32,
    /// What 0 and 255 stand for, in dB.
    pub floor_db: f32,
    pub ceiling_db: f32,
    pub data: String,
}

impl Spectrogram {
    pub fn cells(&self) -> Vec<u8> {
        STANDARD.decode(&self.data).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vocals {
    /// The part of the track with a voice in it, 0 to 1.
    pub share: f32,
    pub spans: Vec<Span>,
    /// Mostly without a voice.
    pub instrumental: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start: f32,
    pub end: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub name: String,
    pub score: f32,
}

/// Sub-fingerprints of 32 bits, `rate` per second, in base64 (little-endian u32).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Fingerprint {
    pub rate: f32,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Spectral centroid, Hz: higher is brighter.
    pub brightness: Option<f32>,
    /// Side over mid energy: 0 for mono.
    pub stereo_width: Option<f32>,
    /// How far the tuning is from A = 440 Hz, in cents.
    pub tuning: Option<f32>,
    pub silence_at_start: f32,
    pub silence_at_end: f32,
    pub intro: Option<f32>,
    pub outro: Option<f32>,
    /// True peak over the integrated loudness, dB: how much room the peaks have.
    pub peak_to_loudness: Option<f32>,
    /// Peak over RMS, dB.
    pub crest: Option<f32>,
    /// The part of the track, 0 to 1, louder than its average.
    pub energy: Option<f32>,
    /// How much each pitch class sounds over the whole track, C first, the loudest 1.
    pub pitch_classes: Vec<f32>,
}

/// Bytes to base64.
pub fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Little-endian u32s to base64.
pub fn encode_u32(values: &[u32]) -> String {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    STANDARD.encode(bytes)
}

pub fn decode_u32(text: &str) -> Vec<u32> {
    STANDARD
        .decode(text)
        .unwrap_or_default()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}

/// The levels as the store keeps them: little-endian half floats.
pub fn levels_f16(levels: &[f32]) -> Vec<u8> {
    levels
        .iter()
        .flat_map(|v| half::f16::from_f32(*v).to_le_bytes())
        .collect()
}

/// Little-endian f32s, as the store keeps vectors and beats.
pub fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn u32s_and_levels_go_through_base64_and_half_floats() {
        let values = [0u32, 1, 0xdead_beef, u32::MAX];
        assert_eq!(decode_u32(&encode_u32(&values)), values);
        let bytes = levels_f16(&[-40.0, -12.5]);
        assert_eq!(bytes.len(), 4);
        assert_eq!(half::f16::from_le_bytes([bytes[2], bytes[3]]).to_f32(), -12.5);
    }
}
