//! A DC blocker: removes the constant a receiver adds at its centre frequency.
//!
//! It tracks the average of the stream with a slow leaky integrator and subtracts it, which is a
//! first-order high-pass filter. The notch is a fixed width in hertz, so it stays the same size if
//! the sample rate changes. See `docs/DSP_ARCH_DECISIONS.md`, answers T to Z.

use std::f64::consts::TAU;

use num_complex::Complex32;

/// The width of the notch, as its -3 dB frequency in hertz.
pub const NOTCH_HZ: f64 = 30.0;

/// Subtracts the slowly moving average of a complex stream.
#[derive(Debug, Clone)]
pub struct DcBlocker {
    notch_hz: f64,
    /// How far each sample moves the estimate toward the signal.
    rate: f32,
    estimate: Complex32,
    /// Whether the estimate has been set from the signal yet.
    primed: bool,
}

impl DcBlocker {
    pub fn new(sample_rate_hz: f64, notch_hz: f64) -> Self {
        Self {
            notch_hz,
            rate: step(sample_rate_hz, notch_hz),
            estimate: Complex32::default(),
            primed: false,
        }
    }

    /// Follow a change of sample rate, keeping the notch the same width in hertz.
    pub fn set_sample_rate(&mut self, sample_rate_hz: f64) {
        self.rate = step(sample_rate_hz, self.notch_hz);
    }

    /// Forget the estimate. The next block starts it from its own average, so there is no long
    /// settling when the blocker is switched on.
    pub fn reset(&mut self) {
        self.primed = false;
    }

    pub fn process(&mut self, samples: &mut [Complex32]) {
        if samples.is_empty() {
            return;
        }
        if !self.primed {
            self.estimate = samples.iter().sum::<Complex32>() / samples.len() as f32;
            self.primed = true;
        }
        for sample in samples {
            self.estimate += (*sample - self.estimate) * self.rate;
            *sample -= self.estimate;
        }
    }
}

/// The integrator's step for a -3 dB frequency: `1 - exp(-2 pi f / rate)`.
fn step(sample_rate_hz: f64, notch_hz: f64) -> f32 {
    (1.0 - (-TAU * notch_hz / sample_rate_hz).exp()) as f32
}

#[cfg(test)]
mod tests;
