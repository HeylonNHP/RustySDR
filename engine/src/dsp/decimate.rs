//! A decimating FIR filter: filters and keeps one sample in every `factor`.
//!
//! This runs at the capture rate, where a block-FFT filter would compute outputs that decimation
//! throws away (see `docs/DSP_ARCH_DECISIONS.md`, answer AQ). Computing only the outputs that are
//! kept makes the cost the filter length divided by the factor, per input sample.

use num_complex::Complex32;

/// A real-tap FIR over complex samples, followed by keeping every `factor`-th output.
#[derive(Debug)]
pub struct Decimator {
    taps: Vec<f32>,
    factor: usize,
    /// The samples not yet used up: the filter's memory followed by the new input.
    buffer: Vec<Complex32>,
    /// Where in `buffer` the next output's window starts.
    next: usize,
}

impl Decimator {
    /// `taps` is the filter, for example from [`design::lowpass`](super::design::lowpass).
    ///
    /// # Panics
    ///
    /// Panics if `taps` is empty or `factor` is zero.
    pub fn new(taps: Vec<f32>, factor: usize) -> Self {
        assert!(
            !taps.is_empty() && factor > 0,
            "a decimator needs taps and a factor"
        );
        // Start with silence in the filter's memory, so the first outputs are a ramp-up.
        let buffer = vec![Complex32::default(); taps.len() - 1];
        Self {
            taps,
            factor,
            buffer,
            next: 0,
        }
    }

    /// The group delay, in input samples.
    pub fn delay_samples(&self) -> usize {
        (self.taps.len() - 1) / 2
    }

    /// Filter `input` and append the kept samples to `out`.
    pub fn process(&mut self, input: &[Complex32], out: &mut Vec<Complex32>) {
        self.buffer.extend_from_slice(input);
        let len = self.taps.len();
        while self.next + len <= self.buffer.len() {
            let window = &self.buffer[self.next..self.next + len];
            let (mut re, mut im) = (0.0_f32, 0.0_f32);
            for (tap, sample) in self.taps.iter().zip(window) {
                re += tap * sample.re;
                im += tap * sample.im;
            }
            out.push(Complex32::new(re, im));
            self.next += self.factor;
        }
        // Nothing before `next` is needed again.
        let used = self.next.min(self.buffer.len());
        self.buffer.drain(..used);
        self.next -= used;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::design::{STOPBAND_DB, lowpass};
    use crate::dsp::test_util::{component, tone};

    const RATE: f64 = 192_000.0;

    fn decimator() -> Decimator {
        // Keeps 0 to 8 kHz; the output rate is 24 kHz, so 16 kHz and up must be rejected.
        Decimator::new(lowpass(12_000.0, 8_000.0, RATE, STOPBAND_DB), 8)
    }

    fn run(decimator: &mut Decimator, input: &[Complex32]) -> Vec<Complex32> {
        let mut out = Vec::new();
        decimator.process(input, &mut out);
        out
    }

    #[test]
    fn a_tone_in_the_passband_keeps_its_size() {
        let out = run(&mut decimator(), &tone(5_000.0, RATE, 1.0, 0, 48_000));
        // Skip the ramp-up from the empty filter memory.
        let settled = &out[100..];
        assert!((component(settled, 5_000.0, RATE / 8.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn a_tone_that_would_alias_is_rejected() {
        // 40 kHz folds to 40 - 24 = 16 kHz after decimation to 24 kHz... and is removed first.
        let out = run(&mut decimator(), &tone(40_000.0, RATE, 1.0, 0, 48_000));
        let settled = &out[100..];
        let level = component(settled, 40_000.0 - 24_000.0, RATE / 8.0);
        assert!(level < 1e-3, "aliased tone was {level}");
    }

    #[test]
    fn the_output_count_is_the_input_over_the_factor() {
        let out = run(&mut decimator(), &tone(1_000.0, RATE, 1.0, 0, 48_000));
        assert_eq!(out.len(), 6_000);
    }

    #[test]
    fn blocks_of_any_size_give_identical_output() {
        let input = tone(3_000.0, RATE, 1.0, 0, 20_011);
        let whole = run(&mut decimator(), &input);
        let mut pieces = Vec::new();
        let mut chunked = decimator();
        let mut rest = &input[..];
        for size in [1, 2, 7, 100, 1_001, 5_000] {
            let (head, tail) = rest.split_at(size.min(rest.len()));
            chunked.process(head, &mut pieces);
            rest = tail;
        }
        chunked.process(rest, &mut pieces);
        assert_eq!(whole, pieces);
    }

    #[test]
    fn a_factor_larger_than_the_filter_still_works() {
        let mut decimator = Decimator::new(vec![0.5, 0.5], 5);
        let input = vec![Complex32::new(1.0, 0.0); 20];
        let out = run(&mut decimator, &input);
        assert_eq!(out.len(), 4);
        assert_eq!(out[3], Complex32::new(1.0, 0.0));
    }
}
