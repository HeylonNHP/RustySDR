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

/// How big a sample of the multiplex may be before it is taken for a click: 1.0 is the broadcast
/// peak of 75 kHz, and the most a station is allowed is about 1.33.
const CLICK_LEVEL: f32 = 1.7;
/// How many samples after a click are patched too: it rings in the detector's last step.
const CLICK_AFTER: u32 = 2;

/// Patches the sharp clicks that a weak FM signal makes, where the phase slips a whole turn. A
/// click is a few samples far beyond anything the station could send, so each is replaced by the
/// last good sample. Anything within the station's own swing is left exactly as it was.
#[derive(Debug, Clone, Copy)]
pub(super) struct ClickSuppressor {
    last_good: f32,
    patching: u32,
}

impl ClickSuppressor {
    pub(super) fn new() -> Self {
        Self {
            last_good: 0.0,
            patching: 0,
        }
    }

    pub(super) fn process(&mut self, baseband: &mut [f32]) {
        for sample in baseband {
            if sample.abs() > CLICK_LEVEL {
                self.patching = CLICK_AFTER;
                *sample = self.last_good;
            } else if self.patching > 0 {
                self.patching -= 1;
                *sample = self.last_good;
            } else {
                self.last_good = *sample;
            }
        }
    }
}

#[cfg(test)]
mod tests;
