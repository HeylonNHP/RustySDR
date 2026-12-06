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
mod tests;
