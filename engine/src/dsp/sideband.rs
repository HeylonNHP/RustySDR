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
mod tests {
    use super::*;
    use crate::dsp::test_util::{component, tone};

    const RATE: f64 = 48_000.0;

    /// The level of a tone at `hz` after the filter, in dB.
    fn level_db(hz: f64) -> f64 {
        let mut filter = SidebandFilter::new(RATE, 0.0, 5_000.0, 300.0, 80.0, 1_440);
        let mut out = Vec::new();
        filter.process(&tone(hz, RATE, 1.0, 0, 48_000), &mut out);
        let settled = &out[8_000..32_000];
        20.0 * component(settled, hz, RATE).max(1e-12).log10()
    }

    #[test]
    fn one_side_passes_and_its_mirror_is_removed() {
        for hz in [400.0, 2_500.0, 4_600.0] {
            assert!(level_db(hz).abs() < 0.1, "{hz}: {}", level_db(hz));
            assert!(level_db(-hz) < -70.0, "-{hz}: {}", level_db(-hz));
        }
        // Half way down at the edges.
        assert!((level_db(0.0) + 6.02).abs() < 0.2, "{}", level_db(0.0));
    }
}
