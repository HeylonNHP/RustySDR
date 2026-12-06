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
mod tests;
