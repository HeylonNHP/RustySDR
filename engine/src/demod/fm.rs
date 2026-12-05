//! The FM detector.

use num_complex::Complex32;

/// Turns the angle between neighbouring samples into the frequency, scaled so the peak deviation
/// is 1.0.
#[derive(Debug)]
pub(super) struct Discriminator {
    previous: Complex32,
    /// Radians per sample to audio: the intermediate rate over 2 pi times the deviation.
    scale: f32,
}

impl Discriminator {
    pub(super) fn new(rate_hz: f64, deviation_hz: f64) -> Self {
        Self {
            previous: Complex32::new(1.0, 0.0),
            scale: (rate_hz / (std::f64::consts::TAU * deviation_hz)) as f32,
        }
    }

    pub(super) fn process(&mut self, input: &[Complex32], out: &mut Vec<f32>) {
        for &sample in input {
            let step = sample * self.previous.conj();
            out.push(step.im.atan2(step.re) * self.scale);
            self.previous = sample;
        }
    }
}
