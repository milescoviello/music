//! Decibel arithmetic. (Swift: `Decibels`.)

/// Linear amplitude for a decibel level.
pub fn linear(decibels: f32) -> f32 {
    10f32.powf(decibels / 20.0)
}

/// Linear amplitude for a decibel level, in double precision.
pub fn linear_f64(decibels: f64) -> f64 {
    10f64.powf(decibels / 20.0)
}

/// Decibels for a linear amplitude; negative infinity for zero or less.
pub fn from_linear(value: f64) -> f64 {
    if value > 0.0 {
        20.0 * value.log10()
    } else {
        f64::NEG_INFINITY
    }
}
