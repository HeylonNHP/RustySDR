//! De-emphasis: the single-pole low-pass that undoes FM's high-frequency boost.

use messages::DeEmphasis;

/// A first-order low-pass with a time constant of 50 or 75 microseconds, or none.
///
/// It runs at the audio rate (48 kHz); the filter's response depends on the rate it is built for.
#[derive(Debug, Clone, Copy)]
pub struct Deemphasis {
    /// How far each sample moves the output toward the input; 1.0 passes the signal unchanged.
    alpha: f32,
    state: f32,
}

impl Deemphasis {
    pub fn new(kind: DeEmphasis, rate_hz: f64) -> Self {
        let alpha = match time_constant_s(kind) {
            None => 1.0,
            Some(tau) => (1.0 - (-1.0 / (rate_hz * tau)).exp()) as f32,
        };
        Self { alpha, state: 0.0 }
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        if self.alpha >= 1.0 {
            return;
        }
        for sample in samples {
            self.state += self.alpha * (*sample - self.state);
            *sample = self.state;
        }
    }
}

/// The time constant in seconds, or `None` when de-emphasis is off.
fn time_constant_s(kind: DeEmphasis) -> Option<f64> {
    match kind {
        DeEmphasis::Off => None,
        DeEmphasis::Us50 => Some(50e-6),
        DeEmphasis::Us75 => Some(75e-6),
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::dsp::test_util::{real_component, real_tone};

    const RATE: f64 = 48_000.0;

    /// The size of a tone after the filter, relative to before, in decibels.
    fn attenuation_db(kind: DeEmphasis, frequency_hz: f64) -> f64 {
        let mut samples = real_tone(frequency_hz, RATE, 1.0, 0, 48_000);
        Deemphasis::new(kind, RATE).process(&mut samples);
        let after = real_component(&samples[4_800..], frequency_hz, RATE);
        20.0 * (after / 0.5).log10()
    }

    /// The exact response of the discrete filter, from its transfer function.
    fn expected_db(tau: f64, frequency_hz: f64) -> f64 {
        let alpha = 1.0 - (-1.0 / (RATE * tau)).exp();
        let keep = 1.0 - alpha;
        let omega = TAU * frequency_hz / RATE;
        let magnitude_squared = alpha * alpha / (1.0 - 2.0 * keep * omega.cos() + keep * keep);
        10.0 * magnitude_squared.log10()
    }

    #[test]
    fn off_leaves_the_signal_alone() {
        assert!(attenuation_db(DeEmphasis::Off, 10_000.0).abs() < 1e-3);
    }

    #[test]
    fn the_response_matches_the_transfer_function_at_both_time_constants() {
        for (kind, tau) in [(DeEmphasis::Us50, 50e-6), (DeEmphasis::Us75, 75e-6)] {
            for frequency in [500.0, 2_122.0, 5_000.0, 10_000.0, 15_000.0] {
                let got = attenuation_db(kind, frequency);
                let want = expected_db(tau, frequency);
                assert!(
                    (got - want).abs() < 0.05,
                    "{kind:?} {frequency} Hz: {got} against {want}"
                );
            }
        }
    }

    #[test]
    fn the_corner_is_near_the_analogue_value() {
        // The -3 dB point of a 50 microsecond filter is 1 / (2 pi tau) = 3,183 Hz.
        let gain = attenuation_db(DeEmphasis::Us50, 3_183.0);
        assert!((gain + 3.0).abs() < 0.6, "gain was {gain} dB");
    }

    #[test]
    fn seventy_five_microseconds_cuts_high_tones_more_than_fifty() {
        assert!(
            attenuation_db(DeEmphasis::Us75, 10_000.0) < attenuation_db(DeEmphasis::Us50, 10_000.0)
        );
    }

    #[test]
    fn a_constant_signal_passes_at_unity() {
        let mut samples = vec![0.25_f32; 10_000];
        Deemphasis::new(DeEmphasis::Us50, RATE).process(&mut samples);
        assert!((samples[9_999] - 0.25).abs() < 1e-4);
    }
}
