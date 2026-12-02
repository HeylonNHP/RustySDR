//! A frequency shifter: moves a signal at an offset down to zero.

use std::f64::consts::TAU;

use num_complex::Complex32;

/// Multiplies a stream by a rotating phasor so a signal at `offset_hz` ends up at 0 Hz.
///
/// The phasor is stepped by a complex multiplication, which is cheap but slowly drifts in `f32`.
/// So each block starts from a phasor computed exactly from an `f64` phase, which keeps the
/// error to one block's worth and never lets it build up.
#[derive(Debug)]
pub struct Mixer {
    rate_hz: f64,
    /// Radians per sample; negative because the signal is moved down.
    step_angle: f64,
    /// Where the phasor is at the start of the next block, in radians.
    phase: f64,
}

impl Mixer {
    pub fn new(rate_hz: f64, offset_hz: f64) -> Self {
        let mut mixer = Self {
            rate_hz,
            step_angle: 0.0,
            phase: 0.0,
        };
        mixer.set_offset(offset_hz);
        mixer
    }

    /// Change the offset. The phase carries on, so there is no click at the change.
    pub fn set_offset(&mut self, offset_hz: f64) {
        self.step_angle = -TAU * offset_hz / self.rate_hz;
    }

    pub fn process(&mut self, samples: &mut [Complex32]) {
        let (sin, cos) = self.phase.sin_cos();
        let mut phasor = Complex32::new(cos as f32, sin as f32);
        let (step_sin, step_cos) = self.step_angle.sin_cos();
        let step = Complex32::new(step_cos as f32, step_sin as f32);
        for sample in samples.iter_mut() {
            *sample *= phasor;
            phasor *= step;
        }
        self.phase = (self.phase + self.step_angle * samples.len() as f64) % TAU;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::test_util::{component, tone};

    const RATE: f64 = 2_048_000.0;

    #[test]
    fn a_tone_at_the_offset_moves_to_zero() {
        let mut samples = tone(200_000.0, RATE, 0.5, 0, 32_768);
        Mixer::new(RATE, 200_000.0).process(&mut samples);
        assert!((component(&samples, 0.0, RATE) - 0.5).abs() < 1e-3);
        assert!(component(&samples, 200_000.0, RATE) < 1e-3);
    }

    #[test]
    fn a_negative_offset_moves_a_tone_up_to_zero() {
        let mut samples = tone(-75_000.0, RATE, 1.0, 0, 32_768);
        Mixer::new(RATE, -75_000.0).process(&mut samples);
        assert!((component(&samples, 0.0, RATE) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn blocks_of_any_size_match_the_exact_result() {
        let input = tone(123_456.0, RATE, 1.0, 0, 100_000);
        let mut pieces = input.clone();
        let mut mixer = Mixer::new(RATE, 100_000.0);
        let mut rest = &mut pieces[..];
        for size in [1, 7, 4_096, 33_333, 50_000] {
            let take = size.min(rest.len());
            let (head, tail) = rest.split_at_mut(take);
            mixer.process(head);
            rest = tail;
        }
        mixer.process(rest);
        // A tone at 123,456 Hz moved down by 100,000 Hz is a tone at 23,456 Hz.
        let exact = tone(23_456.0, RATE, 1.0, 0, 100_000);
        for (n, (got, want)) in pieces.iter().zip(&exact).enumerate() {
            assert!(
                (got - want).norm() < 2e-3,
                "sample {n}: {got} against {want}"
            );
        }
    }

    #[test]
    fn the_phase_does_not_drift_over_many_blocks() {
        // 1,000 blocks of 32,768 samples: 16 seconds of signal.
        let mut mixer = Mixer::new(RATE, 100_000.0);
        let mut last = Complex32::default();
        for block in 0..1_000 {
            let mut samples = tone(100_000.0, RATE, 1.0, block * 32_768, 32_768);
            mixer.process(&mut samples);
            last = samples[32_767];
        }
        assert!(
            (last - Complex32::new(1.0, 0.0)).norm() < 5e-3,
            "ended at {last}"
        );
    }

    #[test]
    fn changing_the_offset_keeps_the_phase_continuous() {
        let mut mixer = Mixer::new(RATE, 50_000.0);
        let mut first = vec![Complex32::new(1.0, 0.0); 1_000];
        mixer.process(&mut first);
        mixer.set_offset(60_000.0);
        let mut second = vec![Complex32::new(1.0, 0.0); 1_000];
        mixer.process(&mut second);
        // The step between the last sample before and the first after is one small rotation.
        let jump = (second[0] * first[999].conj()).arg().abs();
        assert!(jump < 0.2, "phase jumped by {jump} rad");
    }
}
