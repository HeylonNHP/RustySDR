//! Window functions, applied to a segment before its FFT to keep a strong signal from spreading
//! across the whole spectrum.

use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Window {
    #[default]
    Hann,
    Hamming,
    Blackman,
    Bartlett,
}

impl Window {
    /// The window's values for a segment of `len` samples, in the periodic form used for
    /// spectrum analysis.
    pub fn values(self, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| {
                let x = n as f64 / len as f64;
                let value = match self {
                    Self::Hann => 0.5 - 0.5 * (TAU * x).cos(),
                    Self::Hamming => 0.54 - 0.46 * (TAU * x).cos(),
                    Self::Blackman => 0.42 - 0.5 * (TAU * x).cos() + 0.08 * (2.0 * TAU * x).cos(),
                    Self::Bartlett => 1.0 - (2.0 * x - 1.0).abs(),
                };
                value as f32
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
