use crate::fft::Fft;
use crate::sample_buffer::{CAPACITY, SampleBuffer};
use crate::spectrum::{self, BAND_COUNT, BIN_COUNT, FULL_SCALE};

const VALUES: usize = BAND_COUNT + 2;

/// What a visualizer draws of a moment, small enough to send thirty times a second to a device that shows
/// what this one plays.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundFrame {
    pub bands: [f32; BAND_COUNT],
    pub levels: [f32; 2],
}

impl SoundFrame {
    pub fn of(buffer: &SampleBuffer, fft: &mut Fft) -> SoundFrame {
        let mut samples = vec![0.0; CAPACITY];
        let mut magnitudes = vec![0.0; BIN_COUNT];
        let mut bands = [0.0; BAND_COUNT];
        buffer.snapshot(&mut samples);
        fft.magnitudes(&samples, &mut magnitudes);
        spectrum::bands(&magnitudes, buffer.sample_rate as i32, &mut bands);
        SoundFrame {
            bands,
            levels: buffer.levels(),
        }
    }

    pub fn to_hex(&self) -> String {
        let bands = self.bands.iter().map(|band| band / FULL_SCALE);
        let values = bands.chain(self.levels);
        values
            .map(|value| format!("{:02x}", (value.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect()
    }

    pub fn from_hex(text: &str) -> Option<SoundFrame> {
        if text.len() != VALUES * 2 || !text.is_ascii() {
            return None;
        }
        let mut values = [0.0; VALUES];
        for (index, value) in values.iter_mut().enumerate() {
            let byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
            *value = byte as f32 / 255.0;
        }
        let mut frame = SoundFrame {
            bands: [0.0; BAND_COUNT],
            levels: [values[BAND_COUNT], values[BAND_COUNT + 1]],
        };
        for (band, value) in frame.bands.iter_mut().zip(values) {
            *band = value * FULL_SCALE;
        }
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_reads_the_same_on_the_device_it_is_sent_to() {
        let mut buffer = SampleBuffer::new();
        let tone: Vec<f32> = (0..CAPACITY)
            .map(|n| 0.5 * (n as f32 * std::f32::consts::TAU * 1_000.0 / 48_000.0).sin())
            .collect();
        for _ in 0..20 {
            buffer.write_stereo(&tone, &tone);
        }
        let sent = SoundFrame::of(&buffer, &mut Fft::new());
        let heard = SoundFrame::from_hex(&sent.to_hex()).unwrap();
        assert!(sent.bands.iter().any(|band| *band > 0.2));
        let off = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off(&sent.bands, &heard.bands) < 0.002 && off(&sent.levels, &heard.levels) < 0.003);
    }

    #[test]
    fn what_is_not_a_frame_is_no_frame() {
        assert_eq!(SoundFrame::from_hex(""), None);
        assert_eq!(SoundFrame::from_hex(&"zz".repeat(VALUES)), None);
        assert_eq!(SoundFrame::from_hex(&"\u{e9}".repeat(VALUES)), None);
    }
}
