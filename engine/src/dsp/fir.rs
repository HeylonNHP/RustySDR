//! A FIR filter run as fast convolution by overlap-add, with `rustfft`.
//!
//! This is for the channel filter, which runs at a low rate after decimation. At the capture
//! rate the direct form in [`decimate`](super::decimate) is cheaper.

use std::sync::Arc;

use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// A real-tap FIR over complex samples, with no change of rate.
///
/// Output appears in blocks: samples wait inside until a whole block has arrived, so the latency
/// is up to one block plus the filter's group delay.
pub struct OverlapAdd {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    /// The filter's spectrum, already divided by the FFT length.
    response: Vec<Complex32>,
    /// New samples per block.
    block: usize,
    /// Samples received but not yet filtered.
    pending: Vec<Complex32>,
    /// The end of the previous block's result, to be added to the start of the next.
    tail: Vec<Complex32>,
    work: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl std::fmt::Debug for OverlapAdd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlapAdd")
            .field("fft_len", &self.work.len())
            .field("block", &self.block)
            .field("taps", &(self.tail.len() + 1))
            .finish_non_exhaustive()
    }
}

impl OverlapAdd {
    /// Plan the transforms for a filter. This allocates, so do it when the filter changes, not
    /// per block.
    ///
    /// # Panics
    ///
    /// Panics if `taps` is empty.
    pub fn new(taps: &[f32]) -> Self {
        Self::with_block_limit(taps, usize::MAX)
    }

    /// As [`OverlapAdd::new`], holding back no more than `most_block` samples where a shorter
    /// transform can do that and still be twice the filter. A long block makes the audio arrive
    /// in bursts, which the sound output only rides out up to a point.
    ///
    /// # Panics
    ///
    /// Panics if `taps` is empty.
    pub fn with_block_limit(taps: &[f32], most_block: usize) -> Self {
        assert!(!taps.is_empty(), "a filter needs taps");
        // A transform at least four times the filter, so most of each transform is new signal.
        let mut fft_len = (taps.len() * 4).next_power_of_two().max(64);
        while fft_len - (taps.len() - 1) > most_block && fft_len / 2 >= taps.len() * 2 {
            fft_len /= 2;
        }
        let mut planner = FftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(fft_len);
        let inverse = planner.plan_fft_inverse(fft_len);
        let mut scratch = vec![
            Complex32::default();
            forward
                .get_inplace_scratch_len()
                .max(inverse.get_inplace_scratch_len())
        ];
        let mut response = vec![Complex32::default(); fft_len];
        for (slot, tap) in response.iter_mut().zip(taps) {
            *slot = Complex32::new(*tap, 0.0);
        }
        forward.process_with_scratch(&mut response, &mut scratch);
        let scale = 1.0 / fft_len as f32;
        for bin in &mut response {
            *bin *= scale;
        }
        let tail_len = taps.len() - 1;
        Self {
            forward,
            inverse,
            response,
            block: fft_len - tail_len,
            pending: Vec::with_capacity(fft_len * 2),
            tail: vec![Complex32::default(); tail_len],
            work: vec![Complex32::default(); fft_len],
            scratch,
        }
    }

    /// The group delay, in samples.
    pub fn delay_samples(&self) -> usize {
        self.tail.len() / 2
    }

    /// Filter `input` and append whatever whole blocks are ready to `out`.
    pub fn process(&mut self, input: &[Complex32], out: &mut Vec<Complex32>) {
        self.pending.extend_from_slice(input);
        let mut used = 0;
        while self.pending.len() - used >= self.block {
            let block = &self.pending[used..used + self.block];
            self.work[..self.block].copy_from_slice(block);
            self.work[self.block..].fill(Complex32::default());
            self.forward
                .process_with_scratch(&mut self.work, &mut self.scratch);
            for (bin, response) in self.work.iter_mut().zip(&self.response) {
                *bin *= response;
            }
            self.inverse
                .process_with_scratch(&mut self.work, &mut self.scratch);
            // The start of this result overlaps the end of the last one.
            for (i, sample) in self.work[..self.block].iter().enumerate() {
                out.push(self.tail.get(i).map_or(*sample, |tail| sample + tail));
            }
            self.tail.copy_from_slice(&self.work[self.block..]);
            used += self.block;
        }
        self.pending.drain(..used);
    }
}

#[cfg(test)]
mod tests;
