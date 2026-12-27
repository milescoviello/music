use std::sync::Mutex;

use music_player::fft::Fft;
use music_player::sound_frame::SoundFrame;

use crate::of_spectrum;

/// The bands of what another device plays, `None` for this one's own sound. Asked at every frame drawn, by
/// which the sound is known to be wanted.
#[uniffi::export]
pub fn bands_from_afar() -> Option<Vec<f32>> {
    of_spectrum(|buffer| buffer.watch())
        .flatten()
        .map(|frame| frame.bands.to_vec())
}

#[uniffi::export]
pub fn is_sound_watched() -> bool {
    of_spectrum(|buffer| buffer.is_watched()).unwrap_or(false)
}

#[uniffi::export]
pub fn hear_from_afar(frame: String) {
    if let Some(frame) = SoundFrame::from_hex(&frame) {
        of_spectrum(|buffer| buffer.hear_from_afar(frame));
    }
}

#[uniffi::export]
pub fn sound_frame() -> Option<String> {
    static FFT: Mutex<Option<Fft>> = Mutex::new(None);
    let mut fft = FFT.lock().ok()?;
    let fft = fft.get_or_insert_with(Fft::new);
    of_spectrum(|buffer| SoundFrame::of(buffer, fft).to_hex())
}
