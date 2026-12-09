//! The live levels as a stream while a terminal shows the spectrum (Swift:
//! `LocalSpectrum`): thirty-two bands from the same tap and FFT the window's visualiser
//! reads, twenty times a second, only while something plays. The frames go out on the
//! connection the terminal holds; when it drops, the send fails and the task ends.

use std::sync::Arc;

use music_player::fft::Fft;
use music_player::sample_buffer::{CAPACITY, SampleBuffer};
use music_player::spectrum::BIN_COUNT;
use serde_json::json;
use tokio::sync::mpsc;

use crate::app::App;

pub const BAND_COUNT: usize = 32;

/// Log-spaced edges over the 256 bins, about 40 Hz to 16 kHz at 48 kHz. Each band at
/// least one bin wider than the last, so the low ones are not repeats. (Swift:
/// `LocalSpectrum`'s `edges`.)
pub fn edges() -> Vec<usize> {
    let mut edges = Vec::new();
    let (low, high) = (1.0f64, 200.0f64);
    for band in 0..=BAND_COUNT {
        let edge = (low * (high / low).powf(band as f64 / BAND_COUNT as f64)).round() as usize;
        let prev = edges.last().copied().unwrap_or(0);
        edges.push((BIN_COUNT - 1).min(edge.max(prev + 1)));
    }
    edges
}

/// The 32 band levels for one FFT, each in 0...1, falling slowly as the window's bars
/// do: `smoothed` carries the last frame's levels between calls. (Swift:
/// `LocalSpectrum`'s per-band loop.)
pub fn bands(magnitudes: &[f32], smoothed: &mut [f32; BAND_COUNT]) -> Vec<f64> {
    let edges = edges();
    (0..BAND_COUNT)
        .map(|band| {
            let from = edges[band];
            let to = (edges[band] + 1).max(edges[band + 1]);
            let mut peak = 0.0f32;
            for bin in from..to.min(magnitudes.len()) {
                peak = peak.max(magnitudes[bin]);
            }
            // Decibels over about 60 dB, falling back slowly as the window's bars do.
            let level = ((20.0 * (peak.max(1e-6f32) as f64).log10() + 60.0) / 54.0).clamp(0.0, 1.0) as f32;
            smoothed[band] = level.max(smoothed[band] * 0.82);
            (smoothed[band] as f64 * 1000.0).round() / 1000.0
        })
        .collect()
}

/// One frame of levels, or `None` when nothing plays or no ring is fed: the terminal
/// waits and asks again. `smoothed` carries the fall between frames.
pub async fn levels(app: &Arc<App>, smoothed: &mut [f32; BAND_COUNT], fft: &mut Fft) -> Option<Vec<f64>> {
    if !app.engine_ask(|e| e.playback.is_playing).await.unwrap_or(false) {
        return None;
    }
    let samples: Vec<f32> = app
        .engine_ask(|e| match e.playback.spectrum() {
            Some(sink) => {
                let mut samples = vec![0.0f32; CAPACITY];
                sink.lock().unwrap().snapshot(&mut samples);
                samples
            }
            None => Vec::new(),
        })
        .await
        .unwrap_or_default();
    if samples.len() < CAPACITY {
        return None;
    }
    let mut magnitudes = vec![0.0f32; BIN_COUNT];
    fft.magnitudes(&samples, &mut magnitudes);
    Some(bands(&magnitudes, smoothed))
}

/// The stream itself: twenty frames a second while something plays, one every
/// quarter-second while nothing does, ending when the terminal's connection drops.
pub async fn follow(app: Arc<App>, tx: mpsc::UnboundedSender<String>) {
    let mut smoothed = [0.0f32; BAND_COUNT];
    let mut fft = Fft::new();
    loop {
        match levels(&app, &mut smoothed, &mut fft).await {
            Some(bands) => {
                let frame = crate::remote::events::frame("levels", &json!({ "bands": bands }).to_string());
                if tx.send(frame).is_err() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            None => {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        }
    }
}

/// The ring a terminal's spectrum reads: made once, fed by the mixer while it plays.
/// (Swift: `AppState`'s `spectrumBuffer`.)
pub fn ring() -> Arc<std::sync::Mutex<SampleBuffer>> {
    Arc::new(std::sync::Mutex::new(SampleBuffer::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The edges climb, never repeat a bin, and stay inside the bins.
    #[test]
    fn edges_are_widening_and_bounded() {
        let edges = edges();
        assert_eq!(edges.len(), BAND_COUNT + 1);
        assert_eq!(edges[0], 1);
        assert!(*edges.last().unwrap() < BIN_COUNT);
        for pair in edges.windows(2) {
            assert!(pair[1] > pair[0], "edges must widen: {:?}", edges);
        }
    }

    /// A loud band reads near 1, a quiet one near 0, and the fall carries between frames.
    #[test]
    fn bands_read_loud_and_quiet() {
        let mut smoothed = [0.0f32; BAND_COUNT];
        // Band 0 covers bin 1; put energy there.
        let mut magnitudes = vec![0.0f32; BIN_COUNT];
        magnitudes[1] = 0.5;
        let loud = bands(&magnitudes, &mut smoothed);
        assert!(loud[0] > 0.5, "a full-scale-ish bin should read high, read {}", loud[0]);
        assert!(loud[1] < 0.05, "the next band should be quiet, read {}", loud[1]);
        // Silence falls: the next frame reads lower than the last.
        let quiet = bands(&vec![0.0f32; BIN_COUNT], &mut smoothed);
        assert!(quiet[0] < loud[0]);
        assert!(quiet[0] >= 0.0);
    }
}
