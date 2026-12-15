//! Band-edge conditioning for the 16 kHz MusiCNN input, independent of the playback resampler.

use std::sync::OnceLock;

const TAPS: usize = 193;
const HALF: usize = TAPS / 2;
const SPECTRUM_SIZE: usize = 4096;
const PASSBAND: f32 = 0.94;

fn kernel() -> &'static [f32; TAPS] {
    static KERNEL: OnceLock<[f32; TAPS]> = OnceLock::new();
    KERNEL.get_or_init(|| {
        let fft = realfft::RealFftPlanner::<f32>::new().plan_fft_inverse(SPECTRUM_SIZE);
        let mut spectrum = fft.make_input_vec();
        for (i, value) in spectrum.iter_mut().enumerate() {
            let position = (2 * i) as f32 / SPECTRUM_SIZE as f32;
            let ramp = ((position - PASSBAND) / (1.0 - PASSBAND)).clamp(0.0, 1.0);
            value.re = (1.0 + (std::f32::consts::PI * ramp).cos()) * 0.5;
        }
        let mut impulse = fft.make_output_vec();
        fft.process(&mut spectrum, &mut impulse).expect("fixed response shape");
        let mut taps = std::array::from_fn(|i| {
            let offset = i.abs_diff(HALF);
            let window = (1.0 + (std::f32::consts::PI * offset as f32 / HALF as f32).cos()) * 0.5;
            impulse[offset] * window / SPECTRUM_SIZE as f32
        });
        let gain = taps.iter().sum::<f32>();
        taps.iter_mut().for_each(|x| *x /= gain);
        taps
    })
}

/// A centered FIR with a bounded look-ahead, no phase shift and no change in sample count.
pub(crate) struct BandEdge {
    pending: Vec<f32>,
    output: Vec<f32>,
}

impl BandEdge {
    pub(crate) fn new() -> Self {
        Self {
            pending: vec![0.0; HALF],
            output: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, samples: &[f32]) -> &[f32] {
        self.pending.extend_from_slice(samples);
        let n = self.pending.len().saturating_sub(TAPS - 1);
        self.output.clear();
        let taps = kernel();
        for start in 0..n {
            let v = self.pending[start..start + TAPS]
                .iter()
                .zip(taps)
                .map(|(x, a)| x * a)
                .sum();
            self.output.push(v);
        }
        self.pending.drain(..n);
        &self.output
    }

    pub(crate) fn finish(&mut self) -> &[f32] {
        self.push(&[0.0; HALF])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(hz: f32) -> Vec<f32> {
        (0..4096)
            .map(|i| (std::f32::consts::TAU * hz * i as f32 / 16_000.0).cos())
            .collect()
    }

    fn filter(input: &[f32], block: usize) -> Vec<f32> {
        let mut edge = BandEdge::new();
        let mut output = Vec::new();
        for chunk in input.chunks(block) {
            output.extend_from_slice(edge.push(chunk));
        }
        output.extend_from_slice(edge.finish());
        output
    }

    #[test]
    fn arbitrary_chunk_boundaries_keep_center_alignment_and_length() {
        let data = samples(440.0);
        let shot = filter(&data, data.len());
        assert_eq!(shot, filter(&data, 71));
        assert_eq!(shot.len(), data.len());
        for i in HALF..data.len() - HALF {
            assert!((shot[i] - data[i]).abs() < 0.001);
        }
    }

    #[test]
    fn it_attenuates_the_high_edge_without_changing_the_baseband() {
        let central_energy = |v: &[f32]| v[HALF..v.len() - HALF].iter().map(|a| a * a).sum::<f32>();
        let high = samples(7920.0);
        assert!(central_energy(&filter(&high, 153)) < central_energy(&high) * 0.03);
        let lower = samples(6000.0);
        let ratio = central_energy(&filter(&lower, 153)) / central_energy(&lower);
        assert!((0.995..=1.005).contains(&ratio));
    }
}
