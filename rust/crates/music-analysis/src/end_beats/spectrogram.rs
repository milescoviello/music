use realfft::RealFftPlanner;

use crate::mel::Bank;

pub const RATE: u32 = 22_050;
pub const HOP: usize = 441;
pub const BANDS: usize = 128;
const FFT: usize = 1024;
const BANK: Bank = Bank {
    bands: BANDS,
    rate: RATE,
    fft: FFT,
    low_hz: 30.0,
    high_hz: 11_000.0,
    unit_area: false,
};

fn reflected(samples: &[f32], at: isize) -> f32 {
    let last = samples.len() as isize - 1;
    let at = at.abs();
    let at = if at > last { 2 * last - at } else { at };
    samples[at.clamp(0, last) as usize]
}

/// Torchaudio's own scaling and mirrored ends, which the network was trained on.
pub fn spectrogram(samples: &[f32]) -> Vec<[f32; BANDS]> {
    if samples.is_empty() {
        return Vec::new();
    }
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> = (0..FFT)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FFT as f32).cos())
        .collect();
    let bank = BANK.weights();
    let scale = 1.0 / (FFT as f32).sqrt();
    let (mut input, mut bins) = (fft.make_input_vec(), fft.make_output_vec());
    (0..samples.len() / HOP + 1)
        .map(|frame| {
            let start = (frame * HOP) as isize - FFT as isize / 2;
            for (i, (value, weight)) in input.iter_mut().zip(&window).enumerate() {
                *value = reflected(samples, start + i as isize) * weight;
            }
            fft.process(&mut input, &mut bins)
                .expect("the buffers are the transform's own");
            std::array::from_fn(|band| {
                let magnitude: f32 = bank[band].iter().map(|(k, w)| bins[*k].norm() * w).sum();
                (1000.0 * scale * magnitude).ln_1p()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_input_is_what_the_network_was_trained_on() {
        let tau = std::f64::consts::TAU;
        let samples: Vec<f32> = (0..HOP * 40)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let pulse = 1.0 + (tau * 4.0 * t).sin();
                (0.4 * (tau * 220.0 * t).sin() + 0.2 * (tau * 3100.0 * t).sin() * pulse) as f32
            })
            .collect();
        let made = spectrogram(&samples);
        assert_eq!(made.len(), 41);
        // From `beat_this.preprocessing.LogMelSpect` on the same samples.
        let reference = [
            (0, [6.23957, 7.45351, 6.52671, 3.53809, 5.83998, 6.32699, 3.80615]),
            (1, [3.02065, 5.92645, 3.70432, 0.94563, 2.88288, 3.00125, 1.11637]),
            (7, [1.10768, 5.91903, 3.48089, 0.00506, 0.62454, 1.58604, 0.00038]),
            (40, [6.24482, 7.43612, 6.52132, 3.81937, 6.06127, 6.54908, 3.99246]),
        ];
        for (frame, values) in reference {
            for (band, value) in [0, 8, 9, 60, 77, 78, 127].into_iter().zip(values) {
                let ours = made[frame][band];
                assert!(
                    (ours - value).abs() < 0.002,
                    "frame {frame} band {band}: {ours}, not {value}"
                );
            }
        }
    }
}
