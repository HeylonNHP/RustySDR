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
mod tests;
