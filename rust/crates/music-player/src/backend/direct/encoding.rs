use alsa::pcm::{Format, HwParams};

/// A 32-bit float holds every 24-bit integer, so a track of up to 24 bits leaves any of these that
/// is as deep with the bits it came in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    S32,
    S24Packed,
    S24,
    S16,
}

impl Encoding {
    const DEEPEST_FIRST: [Encoding; 4] = [Encoding::S32, Encoding::S24Packed, Encoding::S24, Encoding::S16];

    pub fn deepest(params: &HwParams) -> Option<Encoding> {
        Encoding::DEEPEST_FIRST
            .into_iter()
            .find(|encoding| params.test_format(encoding.format()).is_ok())
    }

    pub fn format(self) -> Format {
        match self {
            Encoding::S32 => Format::S32LE,
            Encoding::S24Packed => Format::S243LE,
            Encoding::S24 => Format::S24LE,
            Encoding::S16 => Format::S16LE,
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            Encoding::S32 => 32,
            Encoding::S24Packed | Encoding::S24 => 24,
            Encoding::S16 => 16,
        }
    }

    pub fn bytes(self) -> usize {
        match self {
            Encoding::S32 | Encoding::S24 => 4,
            Encoding::S24Packed => 3,
            Encoding::S16 => 2,
        }
    }

    pub fn encode(self, samples: &[f32], gain: f32, out: &mut Vec<u8>) {
        out.clear();
        let full = (1i64 << (self.bits() - 1)) as f64;
        for sample in samples {
            let value = (*sample as f64 * gain as f64 * full).round().clamp(-full, full - 1.0) as i32;
            out.extend_from_slice(&value.to_le_bytes()[..self.bytes()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bit_of_a_16_or_24_bit_file_arrives() {
        let mut out = Vec::new();
        for value in [-32_768i32, -12_345, -1, 0, 1, 777, 32_767] {
            let sample = [value as f32 / 32_768.0];
            Encoding::S16.encode(&sample, 1.0, &mut out);
            assert_eq!(out, (value as i16).to_le_bytes());
            Encoding::S32.encode(&sample, 1.0, &mut out);
            assert_eq!(out, (value << 16).to_le_bytes());
        }
        for value in [-8_388_608i32, -8_388_607, -1, 1, 4_194_305, 8_388_607] {
            let sample = [value as f32 / 8_388_608.0];
            Encoding::S24Packed.encode(&sample, 1.0, &mut out);
            assert_eq!(out, value.to_le_bytes()[..3]);
            Encoding::S24.encode(&sample, 1.0, &mut out);
            assert_eq!(out, value.to_le_bytes());
            Encoding::S32.encode(&sample, 1.0, &mut out);
            assert_eq!(out, (value << 8).to_le_bytes());
        }
    }

    #[test]
    fn past_full_scale_it_stops_there() {
        let mut out = Vec::new();
        Encoding::S16.encode(&[1.5, -1.5], 1.0, &mut out);
        assert_eq!(out, [i16::MAX.to_le_bytes(), i16::MIN.to_le_bytes()].concat());
        Encoding::S32.encode(&[1.0], 1.0, &mut out);
        assert_eq!(out, i32::MAX.to_le_bytes());
    }
}
