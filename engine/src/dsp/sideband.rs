//! A filter that passes one band beside zero, not mirrored on the other side: moved down so the
//! band sits at zero, low-passed with real taps, and moved back.

use num_complex::Complex32;

use super::design::lowpass;
use super::fir::OverlapAdd;
use super::mixer::Mixer;

#[derive(Debug)]
pub struct SidebandFilter {
    down: Mixer,
    filter: OverlapAdd,
    up: Mixer,
    shifted: Vec<Complex32>,
}

impl SidebandFilter {
    /// Pass from `low_hz` to `high_hz` (either may be negative), 6 dB down at those edges and
    /// `stop_db` down half a transition beyond them.
    ///
    /// # Panics
    ///
    /// Panics where [`lowpass`] does: callers check that the band is wider than the transition
    /// and fits below half the rate.
    pub fn new(
        rate_hz: f64,
        low_hz: f64,
        high_hz: f64,
        transition_hz: f64,
        stop_db: f64,
        most_block: usize,
    ) -> Self {
        let centre = f64::midpoint(low_hz, high_hz);
        let taps = lowpass((high_hz - low_hz) / 2.0, transition_hz, rate_hz, stop_db);
        Self {
            down: Mixer::new(rate_hz, centre),
            filter: OverlapAdd::with_block_limit(&taps, most_block),
            up: Mixer::new(rate_hz, -centre),
            shifted: Vec::new(),
        }
    }

    /// Filter `input` and append whatever is ready to `out`.
    pub fn process(&mut self, input: &[Complex32], out: &mut Vec<Complex32>) {
        self.shifted.clear();
        self.shifted.extend_from_slice(input);
        self.down.process(&mut self.shifted);
        let start = out.len();
        self.filter.process(&self.shifted, out);
        // Output sample n is the input sample n, so the two mixers stay in step.
        self.up.process(&mut out[start..]);
    }
}

#[cfg(test)]
mod tests;
