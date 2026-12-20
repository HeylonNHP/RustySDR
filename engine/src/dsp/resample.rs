//! A polyphase rational resampler for real signals: `rate_in * up / down = rate_out`.
//!
//! Capture rates do not divide into 48 kHz (2.048 MS/s is 128/3 of it), so the last step to the
//! audio rate is a ratio of two integers, not a decimation. See `docs/DSP_ARCH_DECISIONS.md`,
//! answer AR.

use super::DspError;
use super::design::{STOPBAND_DB, lowpass};

/// The largest interpolation factor accepted: the filter's memory grows with it.
const MAX_UP: usize = 1_024;

/// Resamples a real stream by a fixed ratio, filtering out everything the new rate cannot hold.
#[derive(Debug)]
pub struct Resampler {
    up: usize,
    down: usize,
    /// The filter, split by phase: `phases[p][k]` is tap `p + k * up`. Scaled by `up`.
    phases: Vec<Vec<f32>>,
    /// Taps per phase.
    span: usize,
    /// The filter's memory followed by new input.
    buffer: Vec<f32>,
    /// Where the next output sits, counted in `buffer` indices times `up`; its newest input is
    /// `position / up`.
    position: usize,
    /// How long the filter holds a signal back, in seconds.
    delay_seconds: f64,
}

impl Resampler {
    /// Resample from `rate_in` to `rate_out`.
    ///
    /// The filter passes up to `pass_hz` and rejects everything from `stop_hz` upward (60 dB
    /// down). Its half-way point is midway between the two, so a narrow gap makes a sharp cut.
    /// `stop_hz` must be at most half of the lower rate, so that nothing folds back, and above
    /// `pass_hz`.
    pub fn new(rate_in: u32, rate_out: u32, pass_hz: f64, stop_hz: f64) -> Result<Self, DspError> {
        let divisor = gcd(rate_in, rate_out);
        let up = (rate_out / divisor) as usize;
        let down = (rate_in / divisor) as usize;
        if up > MAX_UP {
            return Err(DspError::RatioTooComplex {
                rate_in,
                rate_out,
                up,
            });
        }
        let nyquist_hz = f64::from(rate_in.min(rate_out)) / 2.0;
        if pass_hz <= 0.0 || pass_hz >= stop_hz || stop_hz > nyquist_hz {
            return Err(DspError::PassbandTooWide { pass_hz, stop_hz });
        }
        // The filter runs at the interpolated rate: the input rate times `up`.
        let taps = lowpass(
            f64::midpoint(pass_hz, stop_hz),
            stop_hz - pass_hz,
            f64::from(rate_in) * up as f64,
            STOPBAND_DB,
        );
        let delay_seconds = (taps.len() - 1) as f64 / 2.0 / (f64::from(rate_in) * up as f64);
        let span = taps.len().div_ceil(up);
        let mut phases = vec![vec![0.0_f32; span]; up];
        for (n, tap) in taps.iter().enumerate() {
            // Inserting zeros divides the signal's size by `up`, so scale the filter back up.
            phases[n % up][n / up] = tap * up as f32;
        }
        Ok(Self {
            up,
            down,
            phases,
            span,
            buffer: vec![0.0; span - 1],
            // The first output looks at the first real input, behind a memory of silence.
            position: (span - 1) * up,
            delay_seconds,
        })
    }

    /// How long the filter holds a signal back, in seconds: the middle of its response.
    pub fn delay_seconds(&self) -> f64 {
        self.delay_seconds
    }

    /// Resample `input` and append the result to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.buffer.extend_from_slice(input);
        loop {
            let newest = self.position / self.up;
            if newest >= self.buffer.len() {
                break;
            }
            let phase = &self.phases[self.position % self.up];
            // The output is the sum of the `span` newest inputs, each weighted by its tap.
            let window = &self.buffer[newest + 1 - self.span..=newest];
            out.push(
                phase
                    .iter()
                    .zip(window.iter().rev())
                    .map(|(t, x)| t * x)
                    .sum(),
            );
            self.position += self.down;
        }
        // Keep the `span - 1` inputs before the next output's newest one.
        let keep_from = (self.position / self.up + 1).saturating_sub(self.span);
        self.buffer.drain(..keep_from);
        self.position -= keep_from * self.up;
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests;
