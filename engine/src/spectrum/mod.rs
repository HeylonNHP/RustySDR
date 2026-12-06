//! The spectrum: turns the sample stream into frames of power per frequency bin, for display.
//!
//! A [`SpectrumAnalyzer`] takes samples as they come and, once per display frame, hands back the
//! average power of the FFTs made from them, in decibels. Frames are paced by counting samples,
//! not by the clock, so they follow the signal exactly. Between frames there are many more
//! samples than a display can show, so at most [`MAX_FFTS_PER_FRAME`] segments, spread evenly
//! through the frame, are transformed; that bounds the work on slow machines. See
//! `docs/DSP_ARCH_DECISIONS.md`, answers AW to AZ.
//!
//! **Scale.** 0 dB is a complex tone of amplitude 1 centred on a bin. These are the powers of
//! single bins; the squelch compares the power of the whole channel, which is a different scale.

pub mod window;
pub mod worker;

use std::sync::Arc;

use messages::{FrameRate, SampleRate};
use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use thiserror::Error;

pub use window::Window;

/// Segments transformed for one frame, at most.
pub const MAX_FFTS_PER_FRAME: usize = 8;
/// The smallest and largest FFT sizes accepted.
pub const MIN_FFT_SIZE: usize = 64;
pub const MAX_FFT_SIZE: usize = 65_536;
/// Powers below this are reported as this, so silence has a finite value.
const FLOOR: f32 = 1e-20;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SpectrumError {
    #[error("an FFT size of {0} is not a power of two from {MIN_FFT_SIZE} to {MAX_FFT_SIZE}")]
    BadFftSize(usize),
}

/// Makes spectrum frames from complex samples.
pub struct SpectrumAnalyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// Turns the squared FFT output into power: one over the square of the window's sum.
    norm: f32,
    /// The windowed segment, transformed in place.
    work: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// Samples gathered toward the next segment.
    segment: Vec<Complex32>,
    /// Power added up over this frame's segments.
    sum: Vec<f32>,
    segments: usize,
    /// The finished frame in decibels, lowest frequency first.
    frame: Vec<f32>,
    samples_per_frame: f64,
    /// Samples left in this frame; carries the fraction from one frame to the next.
    left_in_frame: f64,
    /// Samples to pass over before the next segment starts.
    skip: usize,
}

impl std::fmt::Debug for SpectrumAnalyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpectrumAnalyzer")
            .field("size", &self.work.len())
            .field("samples_per_frame", &self.samples_per_frame)
            .finish_non_exhaustive()
    }
}

impl SpectrumAnalyzer {
    /// Plan the FFT and allocate everything, so that [`push`](Self::push) allocates nothing.
    ///
    /// # Errors
    ///
    /// Returns [`SpectrumError::BadFftSize`] for a size that is not a power of two in range.
    pub fn new(
        size: usize,
        window: Window,
        sample_rate: SampleRate,
        frame_rate: FrameRate,
    ) -> Result<Self, SpectrumError> {
        if !size.is_power_of_two() || !(MIN_FFT_SIZE..=MAX_FFT_SIZE).contains(&size) {
            return Err(SpectrumError::BadFftSize(size));
        }
        let fft = FftPlanner::<f32>::new().plan_fft_forward(size);
        let window = window.values(size);
        let window_sum: f32 = window.iter().sum();
        let samples_per_frame = f64::from(sample_rate.hz()) / f64::from(frame_rate.per_second());
        Ok(Self {
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            window,
            norm: 1.0 / (window_sum * window_sum),
            work: vec![Complex32::default(); size],
            segment: Vec::with_capacity(size),
            sum: vec![0.0; size],
            segments: 0,
            frame: vec![0.0; size],
            samples_per_frame,
            left_in_frame: samples_per_frame,
            skip: 0,
        })
    }

    /// The number of bins in a frame.
    pub fn size(&self) -> usize {
        self.work.len()
    }

    /// Change how often frames are made. The frame in progress is finished at its old length.
    pub fn set_frame_rate(&mut self, sample_rate: SampleRate, frame_rate: FrameRate) {
        self.samples_per_frame = f64::from(sample_rate.hz()) / f64::from(frame_rate.per_second());
    }

    /// Take samples, calling `emit` with each frame they complete. A frame has
    /// [`size`](Self::size) values in dB; the first is half the sample rate below the radio's
    /// centre frequency, the middle one is the centre, and frequency rises along it.
    pub fn push(&mut self, mut input: &[Complex32], mut emit: impl FnMut(&[f32])) {
        while !input.is_empty() {
            let to_frame_end = (self.left_in_frame.ceil() as usize).max(1);
            let mut taken = input.len().min(to_frame_end);
            if self.segments < MAX_FFTS_PER_FRAME {
                if self.skip > 0 {
                    taken = taken.min(self.skip);
                    self.skip -= taken;
                } else {
                    taken = taken.min(self.size() - self.segment.len());
                    self.segment.extend_from_slice(&input[..taken]);
                    if self.segment.len() == self.size() {
                        self.transform();
                    }
                }
            }
            input = &input[taken..];
            self.left_in_frame -= taken as f64;
            if self.left_in_frame <= 0.0 {
                self.finish_frame(&mut emit);
            }
        }
    }

    /// Transform the gathered segment and add its power to the frame.
    fn transform(&mut self) {
        for ((slot, sample), weight) in self.work.iter_mut().zip(&self.segment).zip(&self.window) {
            *slot = sample * weight;
        }
        self.fft
            .process_with_scratch(&mut self.work, &mut self.scratch);
        for (sum, bin) in self.sum.iter_mut().zip(&self.work) {
            *sum += bin.norm_sqr();
        }
        self.segments += 1;
        self.segment.clear();
        // Space the segments evenly through the frame.
        let stride = (self.samples_per_frame as usize) / MAX_FFTS_PER_FRAME;
        self.skip = stride.saturating_sub(self.size());
    }

    fn finish_frame(&mut self, emit: &mut impl FnMut(&[f32])) {
        // A frame shorter than the FFT has no segment of its own yet; carry on gathering.
        if self.segments > 0 {
            let scale = self.norm / self.segments as f32;
            let half = self.size() / 2;
            // Bin 0 of the FFT is the centre; the negative frequencies are in its upper half.
            let (upper, lower) = self.sum.split_at(half);
            for (out, power) in self.frame.iter_mut().zip(lower.iter().chain(upper)) {
                *out = 10.0 * (power * scale).max(FLOOR).log10();
            }
            emit(&self.frame);
            self.sum.fill(0.0);
            self.segments = 0;
            self.skip = 0;
        }
        self.left_in_frame += self.samples_per_frame;
    }
}

#[cfg(test)]
mod tests;
