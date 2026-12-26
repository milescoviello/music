//! Andrew Simper's trapezoidal state variable filter. Unlike a biquad it stays quiet while its gain
//! moves, and with none it passes its input through bit for bit.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    a1: f32,
    a2: f32,
    a3: f32,
    m0: f32,
    m1: f32,
    m2: f32,
}

/// `tan(pi f / rate)`: worked out once for a filter whose gain moves and whose frequency does not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning(f32);

impl Tuning {
    pub fn new(frequency: f32, sample_rate: f32) -> Tuning {
        Tuning((std::f32::consts::PI * (frequency / sample_rate).min(0.45)).tan())
    }
}

impl Curve {
    fn new(g: f32, k: f32, m: [f32; 3]) -> Curve {
        let a1 = 1.0 / (1.0 + g * (g + k));
        Curve {
            a1,
            a2: g * a1,
            a3: g * g * a1,
            m0: m[0],
            m1: m[1],
            m2: m[2],
        }
    }

    pub fn bell(tuning: Tuning, q: f32, decibels: f32) -> Curve {
        let a = 10f32.powf(decibels / 40.0);
        let k = 1.0 / (q * a);
        Curve::new(tuning.0, k, [1.0, k * (a * a - 1.0), 0.0])
    }

    pub fn low_shelf(tuning: Tuning, q: f32, decibels: f32) -> Curve {
        let a = 10f32.powf(decibels / 40.0);
        let k = 1.0 / q;
        Curve::new(tuning.0 / a.sqrt(), k, [1.0, k * (a - 1.0), a * a - 1.0])
    }

    pub fn high_shelf(tuning: Tuning, q: f32, decibels: f32) -> Curve {
        let a = 10f32.powf(decibels / 40.0);
        let k = 1.0 / q;
        Curve::new(tuning.0 * a.sqrt(), k, [a * a, k * (1.0 - a) * a, 1.0 - a * a])
    }

    pub fn high_pass(tuning: Tuning, q: f32) -> Curve {
        let k = 1.0 / q;
        Curve::new(tuning.0, k, [1.0, -k, -1.0])
    }
}

pub struct PowerBelow(pub f32);

#[derive(Debug, Clone, Copy, Default)]
pub struct Section {
    first: f32,
    second: f32,
}

impl Section {
    pub fn run(&mut self, samples: &mut [f32], curve: &Curve) -> PowerBelow {
        let mut below = 0.0;
        for sample in samples {
            let v3 = *sample - self.second;
            let v1 = curve.a1 * self.first + curve.a2 * v3;
            let v2 = self.second + curve.a2 * self.first + curve.a3 * v3;
            self.first = 2.0 * v1 - self.first;
            self.second = 2.0 * v2 - self.second;
            below += v2 * v2;
            *sample = curve.m0 * *sample + curve.m1 * v1 + curve.m2 * v2;
        }
        PowerBelow(below)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn gain(curve: Curve, frequency: f32) -> f32 {
        let mut samples: Vec<f32> = (0..24_000)
            .map(|i| (i as f32 * frequency * std::f32::consts::TAU / RATE).sin())
            .collect();
        Section::default().run(&mut samples, &curve);
        let power = samples[12_000..].iter().map(|v| v * v).sum::<f32>() / 12_000.0;
        10.0 * (2.0 * power).log10()
    }

    #[test]
    fn each_curve_has_its_gain_where_it_should_and_none_elsewhere() {
        let bell = Curve::bell(Tuning::new(100.0, RATE), 0.8, 6.0);
        assert!((gain(bell, 100.0) - 6.0).abs() < 0.1 && gain(bell, 5_000.0).abs() < 0.1);
        let shelf = Curve::high_shelf(Tuning::new(4_000.0, RATE), 0.7, 5.0);
        assert!((gain(shelf, 16_000.0) - 5.0).abs() < 0.3 && gain(shelf, 200.0).abs() < 0.1);
        let pass = Curve::high_pass(Tuning::new(200.0, RATE), 0.7);
        assert!(gain(pass, 40.0) < -25.0 && gain(pass, 5_000.0).abs() < 0.1);
    }

    #[test]
    fn no_gain_changes_no_bit() {
        let samples: Vec<f32> = (0..500).map(|i| ((i * 7919) % 1000) as f32 / 1000.0 - 0.5).collect();
        for curve in [
            Curve::bell(Tuning::new(100.0, RATE), 0.8, 0.0),
            Curve::low_shelf(Tuning::new(180.0, RATE), 0.7, 0.0),
            Curve::high_shelf(Tuning::new(4_000.0, RATE), 0.7, 0.0),
        ] {
            let mut out = samples.clone();
            Section::default().run(&mut out, &curve);
            assert_eq!(out, samples);
        }
    }
}
