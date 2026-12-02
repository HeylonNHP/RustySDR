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
mod tests {
    use super::*;
    use crate::dsp::test_util::{component, tone};

    const RATE: f64 = 2_048_000.0;

    #[test]
    fn a_constant_is_removed_and_a_tone_is_kept() {
        let dc = Complex32::new(0.3, -0.2);
        let mut samples = tone(100_000.0, RATE, 0.5, 0, 200_000);
        for sample in &mut samples {
            *sample += dc;
        }
        DcBlocker::new(RATE, NOTCH_HZ).process(&mut samples);
        // After the start, the mean is gone and the tone is untouched.
        let settled = &samples[100_000..];
        assert!(component(settled, 0.0, RATE) < 1e-3);
        assert!((component(settled, 100_000.0, RATE) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn the_notch_is_3_db_down_at_its_frequency_and_flat_well_above() {
        let gain_db = |frequency_hz: f64| {
            // Long enough for 30 Hz to settle: several time constants of 5 ms.
            let len = 2_048_000;
            let mut samples = tone(frequency_hz, RATE, 1.0, 0, len);
            DcBlocker::new(RATE, NOTCH_HZ).process(&mut samples);
            let settled = &samples[len / 2..];
            20.0 * component(settled, frequency_hz, RATE).log10()
        };
        assert!(
            (gain_db(NOTCH_HZ) + 3.0).abs() < 0.6,
            "at the notch: {}",
            gain_db(NOTCH_HZ)
        );
        assert!(gain_db(3_000.0).abs() < 0.01);
        assert!(gain_db(300.0) > -0.1);
    }

    #[test]
    fn the_notch_stays_the_same_width_when_the_rate_changes() {
        let mut blocker = DcBlocker::new(RATE, NOTCH_HZ);
        blocker.set_sample_rate(2_400_000.0);
        let reference = DcBlocker::new(2_400_000.0, NOTCH_HZ);
        assert_eq!(blocker.rate, reference.rate);
        assert!(DcBlocker::new(RATE, NOTCH_HZ).rate > reference.rate);
    }

    #[test]
    fn starting_or_resetting_takes_the_first_blocks_average_so_it_does_not_ring() {
        let dc = Complex32::new(0.5, 0.5);
        let mut samples = vec![dc; 1_000];
        let mut blocker = DcBlocker::new(RATE, NOTCH_HZ);
        blocker.process(&mut samples);
        assert!(samples[0].norm() < 1e-6, "first sample was {}", samples[0]);
        // A new constant after a reset is also taken at once.
        blocker.reset();
        let mut next = vec![Complex32::new(-0.25, 0.1); 1_000];
        blocker.process(&mut next);
        assert!(next[0].norm() < 1e-6);
    }

    #[test]
    fn the_estimate_carries_across_blocks_and_follows_a_slow_drift() {
        let mut blocker = DcBlocker::new(RATE, NOTCH_HZ);
        let mut first = vec![Complex32::new(0.3, 0.0); 1_000];
        blocker.process(&mut first);
        // A second block continues the estimate: it is not primed again from its own average.
        let mut second = vec![Complex32::new(0.3, 0.0); 1_000];
        blocker.process(&mut second);
        assert!(
            second[0].norm() < 1e-5,
            "second block started at {}",
            second[0]
        );

        // A step in the constant shows at once, then decays with the 5 ms time constant.
        let mut step = vec![Complex32::new(0.5, 0.0); 200_000];
        blocker.process(&mut step);
        assert!(
            (step[0].re - 0.2).abs() < 1e-3,
            "step started at {}",
            step[0]
        );
        assert!(
            step[199_999].norm() < 1e-3,
            "step ended at {}",
            step[199_999]
        );
    }
}
