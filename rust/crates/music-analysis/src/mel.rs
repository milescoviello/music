fn slaney_mel(hz: f64) -> f64 {
    let (min_log_hz, linear_step) = (1000.0, 200.0 / 3.0);
    if hz < min_log_hz {
        hz / linear_step
    } else {
        min_log_hz / linear_step + (hz / min_log_hz).ln() / (6.4f64.ln() / 27.0)
    }
}

fn slaney_hz(mel: f64) -> f64 {
    let (min_log_hz, linear_step) = (1000.0, 200.0 / 3.0);
    let min_log_mel = min_log_hz / linear_step;
    if mel < min_log_mel {
        mel * linear_step
    } else {
        min_log_hz * ((mel - min_log_mel) * (6.4f64.ln() / 27.0)).exp()
    }
}

pub(crate) struct Bank {
    pub bands: usize,
    pub rate: u32,
    pub fft: usize,
    pub low_hz: f64,
    pub high_hz: f64,
    pub unit_area: bool,
}

impl Bank {
    pub fn weights(&self) -> Vec<Vec<(usize, f32)>> {
        let (lo, hi) = (slaney_mel(self.low_hz), slaney_mel(self.high_hz));
        let edges: Vec<f64> = (0..self.bands + 2)
            .map(|i| slaney_hz(lo + (hi - lo) * i as f64 / (self.bands + 1) as f64))
            .collect();
        edges
            .windows(3)
            .map(|edge| {
                let (left, centre, right) = (edge[0], edge[1], edge[2]);
                let scale = if self.unit_area { 2.0 / (right - left) } else { 1.0 };
                (0..self.fft / 2 + 1)
                    .filter_map(|k| {
                        let f = k as f64 * self.rate as f64 / self.fft as f64;
                        let w = ((f - left) / (centre - left)).min((right - f) / (right - centre));
                        (w > 0.0).then_some((k, (w * scale) as f32))
                    })
                    .collect()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_slaneys_and_a_band_has_unit_area_when_asked() {
        assert!((slaney_hz(slaney_mel(3000.0)) - 3000.0).abs() < 1e-6);
        assert!((slaney_mel(1000.0) - 15.0).abs() < 1e-9);
        let mut bank = Bank {
            bands: 96,
            rate: 16_000,
            fft: 512,
            low_hz: 0.0,
            high_hz: 8000.0,
            unit_area: true,
        };
        let weights = bank.weights();
        assert_eq!(weights.len(), 96);
        let bin = 16_000.0 / 512.0;
        let area: f32 = weights[60].iter().map(|(_, w)| w * bin).sum();
        assert!((area - 1.0).abs() < 0.1, "{area}");
        bank.unit_area = false;
        assert!(bank.weights().iter().flatten().all(|(_, w)| *w <= 1.0));
    }
}
