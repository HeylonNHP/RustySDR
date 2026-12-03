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
mod tests {
    use super::*;
    use crate::dsp::test_util::tone;

    const RATE: u32 = 2_048_000;

    fn analyzer(size: usize, rate: u32, fps: u32) -> SpectrumAnalyzer {
        SpectrumAnalyzer::new(
            size,
            Window::Hann,
            SampleRate::from_hz(rate).expect("rate"),
            FrameRate::new(fps).expect("fps"),
        )
        .expect("analyzer")
    }

    fn frames(analyzer: &mut SpectrumAnalyzer, input: &[Complex32]) -> Vec<Vec<f32>> {
        let mut out = Vec::new();
        analyzer.push(input, |frame| out.push(frame.to_vec()));
        out
    }

    /// The bin that holds `offset_hz` from the centre.
    fn bin(offset_hz: f64, size: usize, rate: u32) -> usize {
        let from_start = offset_hz + f64::from(rate) / 2.0;
        (from_start / (f64::from(rate) / size as f64)).round() as usize
    }

    fn peak(frame: &[f32]) -> (usize, f32) {
        frame
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .expect("bins")
    }

    #[test]
    fn a_tone_lands_in_the_right_bin_at_both_capture_rates() {
        for rate in [2_048_000_u32, 2_400_000] {
            // Whole bins from the centre, on both sides.
            let width = f64::from(rate) / 2_048.0;
            for offset_bins in [-700.0, -1.0, 0.0, 1.0, 256.0, 900.0] {
                let offset = offset_bins * width;
                let mut analyzer = analyzer(2_048, rate, 30);
                let input = tone(offset, f64::from(rate), 1.0, 0, 100_000);
                let frame = &frames(&mut analyzer, &input)[0];
                let (at, db) = peak(frame);
                assert_eq!(at, bin(offset, 2_048, rate), "{rate} Hz, offset {offset}");
                assert!(db.abs() < 0.1, "a full-scale tone reads {db} dB");
            }
        }
    }

    #[test]
    fn half_the_amplitude_reads_six_db_lower_with_any_window() {
        for window in [
            Window::Hann,
            Window::Hamming,
            Window::Blackman,
            Window::Bartlett,
        ] {
            let mut analyzer = SpectrumAnalyzer::new(
                1_024,
                window,
                SampleRate::from_hz(RATE).expect("rate"),
                FrameRate::new(30).expect("fps"),
            )
            .expect("analyzer");
            let input = tone(100_000.0, f64::from(RATE), 0.5, 0, 100_000);
            let (_, db) = peak(&frames(&mut analyzer, &input)[0]);
            assert!((db + 6.02).abs() < 0.1, "{window:?}: {db} dB");
        }
    }

    #[test]
    fn frames_follow_the_sample_count_including_the_fraction() {
        for (rate, fps) in [(2_048_000_u32, 30_u32), (2_400_000, 30), (2_048_000, 7)] {
            let mut analyzer = analyzer(2_048, rate, fps);
            let second = vec![Complex32::default(); rate as usize];
            let count = frames(&mut analyzer, &second).len().cast_signed() as i64;
            assert!(
                (count - i64::from(fps)).abs() <= 1,
                "{count} frames at {rate} Hz and {fps} fps"
            );
            // And it does not drift over many seconds.
            let mut total = count;
            for _ in 0..9 {
                total += frames(&mut analyzer, &second).len().cast_signed() as i64;
            }
            assert!(
                (total - 10 * i64::from(fps)).abs() <= 1,
                "{total} frames in ten seconds"
            );
        }
    }

    #[test]
    fn the_output_does_not_depend_on_how_the_input_is_cut_up() {
        let input = tone(321_000.0, f64::from(RATE), 0.7, 0, 400_000);
        let whole = frames(&mut analyzer(2_048, RATE, 30), &input);
        let mut pieces = analyzer(2_048, RATE, 30);
        let mut chunked = Vec::new();
        let mut rest = &input[..];
        for size in [1_usize, 7, 32_768, 1_000, 5].iter().cycle() {
            if rest.is_empty() {
                break;
            }
            let (head, tail) = rest.split_at((*size).min(rest.len()));
            pieces.push(head, |frame| chunked.push(frame.to_vec()));
            rest = tail;
        }
        assert_eq!(whole, chunked);
    }

    #[test]
    fn at_most_the_capped_number_of_segments_are_averaged_and_spread_across_the_frame() {
        // A tone only in the second half of each frame still shows: segments cover the frame.
        let mut analyzer = analyzer(256, RATE, 30);
        let per_frame = (f64::from(RATE) / 30.0).ceil() as usize;
        let mut input = vec![Complex32::default(); per_frame / 2];
        input.extend(tone(200_000.0, f64::from(RATE), 1.0, 0, per_frame / 2 + 2));
        let frame = &frames(&mut analyzer, &input)[0];
        let (at, db) = peak(frame);
        assert_eq!(at, bin(200_000.0, 256, RATE));
        // Half the segments heard it: half the power, 3 dB down.
        assert!((db + 3.0).abs() < 1.0, "{db} dB");
    }

    #[test]
    fn a_frame_shorter_than_the_fft_still_produces_frames() {
        // 65,536 samples at 60 frames a second is longer than a frame of 34,133.
        let mut analyzer = analyzer(65_536, RATE, 60);
        let input = vec![Complex32::default(); 500_000];
        let count = frames(&mut analyzer, &input).len();
        assert!(count >= 5, "{count} frames");
    }

    #[test]
    fn silence_has_a_finite_floor() {
        let mut analyzer = analyzer(256, RATE, 30);
        let frame = &frames(&mut analyzer, &vec![Complex32::default(); 100_000])[0];
        assert!(frame.iter().all(|db| db.is_finite()));
    }

    #[test]
    fn bad_sizes_are_refused() {
        let rate = SampleRate::from_hz(RATE).expect("rate");
        let fps = FrameRate::new(30).expect("fps");
        for size in [0, 63, 100, 2_000, 131_072] {
            assert_eq!(
                SpectrumAnalyzer::new(size, Window::Hann, rate, fps).map(|_| ()),
                Err(SpectrumError::BadFftSize(size))
            );
        }
    }
}
