//! One second-order section, normalised so `a0 == 1`. (Swift: `Biquad`.)
//!
//! Designs are Robert Bristow-Johnson's "Audio EQ Cookbook", which is what nearly every
//! parametric EQ — `AVAudioUnitEQ` and the BASS library Plexamp uses included — is built
//! from, so a preset means the same thing here as it does there.

/// A biquad section: `y[n] = b0*x[n] + b1*x[n-1] + b2*x[n-2] - a1*y[n-1] - a2*y[n-2]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Biquad {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl Biquad {
    /// A section that does nothing.
    pub const IDENTITY: Biquad = Biquad {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    /// A bell around `frequency`, `octaves` wide at its half-gain points.
    pub fn peaking(frequency: f64, decibels: f64, octaves: f64, sample_rate: f64) -> Biquad {
        // A band at or past Nyquist cannot be built, and one just below it is unstable in
        // practice. At 32 kHz the 16 kHz band would be exactly that, so it simply drops out.
        if decibels.abs() <= 0.001 || sample_rate <= 0.0 || frequency >= sample_rate * 0.45 {
            return Biquad::IDENTITY;
        }

        let a = 10f64.powf(decibels / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * frequency / sample_rate;
        let sin_w0 = w0.sin();
        let alpha = sin_w0 * ((2.0f64.ln() / 2.0) * octaves * w0 / sin_w0).sinh();
        let cos_w0 = w0.cos();

        normalised(
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        )
    }

    pub fn high_shelf(frequency: f64, decibels: f64, q: f64, sample_rate: f64) -> Biquad {
        let a = 10f64.powf(decibels / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * frequency / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let root = 2.0 * a.sqrt() * alpha;

        normalised(
            a * ((a + 1.0) + (a - 1.0) * cos_w0 + root),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
            a * ((a + 1.0) + (a - 1.0) * cos_w0 - root),
            (a + 1.0) - (a - 1.0) * cos_w0 + root,
            2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
            (a + 1.0) - (a - 1.0) * cos_w0 - root,
        )
    }

    /// For reading AutoEQ's and Equalizer APO's low shelves (`EqualizerImport`); the
    /// player's own EQ is bells only.
    pub fn low_shelf(frequency: f64, decibels: f64, q: f64, sample_rate: f64) -> Biquad {
        let a = 10f64.powf(decibels / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * frequency / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let root = 2.0 * a.sqrt() * alpha;

        normalised(
            a * ((a + 1.0) - (a - 1.0) * cos_w0 + root),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
            a * ((a + 1.0) - (a - 1.0) * cos_w0 - root),
            (a + 1.0) + (a - 1.0) * cos_w0 + root,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
            (a + 1.0) + (a - 1.0) * cos_w0 - root,
        )
    }

    pub fn high_pass(frequency: f64, q: f64, sample_rate: f64) -> Biquad {
        let w0 = 2.0 * std::f64::consts::PI * frequency / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        normalised(
            (1.0 + cos_w0) / 2.0,
            -(1.0 + cos_w0),
            (1.0 + cos_w0) / 2.0,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        )
    }

    /// Magnitude response in decibels at one frequency. For tests and for drawing the
    /// curve; never called on the audio thread.
    pub fn response(&self, frequency: f64, sample_rate: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * frequency / sample_rate;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let b0 = self.b0 as f64;
        let b1 = self.b1 as f64;
        let b2 = self.b2 as f64;
        let a1 = self.a1 as f64;
        let a2 = self.a2 as f64;
        let num_re = b0 + b1 * c1 + b2 * c2;
        let num_im = -(b1 * s1 + b2 * s2);
        let den_re = 1.0 + a1 * c1 + a2 * c2;
        let den_im = -(a1 * s1 + a2 * s2);
        let magnitude = ((num_re * num_re + num_im * num_im) / (den_re * den_re + den_im * den_im)).sqrt();
        super::decibels::from_linear(magnitude)
    }
}

fn normalised(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Biquad {
    Biquad {
        b0: (b0 / a0) as f32,
        b1: (b1 / a0) as f32,
        b2: (b2 / a0) as f32,
        a1: (a1 / a0) as f32,
        a2: (a2 / a0) as f32,
    }
}
