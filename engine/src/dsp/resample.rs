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
        })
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
mod tests {
    use super::*;
    use crate::dsp::test_util::{noise, real_component, real_tone};

    /// A resampler that cuts only at the new Nyquist frequency, the widest allowed.
    fn to_nyquist(rate_in: u32, rate_out: u32, pass_hz: f64) -> Result<Resampler, DspError> {
        let stop_hz = f64::from(rate_in.min(rate_out)) / 2.0;
        Resampler::new(rate_in, rate_out, pass_hz, stop_hz)
    }

    fn run(resampler: &mut Resampler, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        resampler.process(input, &mut out);
        out
    }

    #[test]
    fn the_output_count_follows_the_ratio_for_both_capture_rates() {
        // 512 kS/s from 2.048 MS/s: ratio 3/32. 600 kS/s from 2.4 MS/s: ratio 2/25.
        for (rate_in, seconds) in [(512_000, 2), (600_000, 2), (102_400, 2)] {
            let mut resampler = to_nyquist(rate_in, 48_000, 12_000.0).expect("resampler");
            let out = run(
                &mut resampler,
                &real_tone(
                    1_000.0,
                    f64::from(rate_in),
                    1.0,
                    0,
                    rate_in as usize * seconds,
                ),
            );
            let expected = 48_000 * seconds;
            assert!(
                out.len().abs_diff(expected) <= 2,
                "{rate_in}: {} against {expected}",
                out.len()
            );
        }
    }

    #[test]
    fn a_tone_in_the_passband_keeps_its_size_and_frequency() {
        let mut resampler = to_nyquist(512_000, 48_000, 15_000.0).expect("resampler");
        let out = run(
            &mut resampler,
            &real_tone(1_000.0, 512_000.0, 1.0, 0, 512_000),
        );
        let settled = &out[200..];
        // A real tone of amplitude 1 has 0.5 at its positive frequency.
        assert!((real_component(settled, 1_000.0, 48_000.0) - 0.5).abs() < 0.01);
        assert!(real_component(settled, 2_000.0, 48_000.0) < 0.005);
    }

    #[test]
    fn a_tone_above_the_new_nyquist_is_removed_not_folded() {
        // 30 kHz would fold to 18 kHz at 48 kHz.
        let mut resampler = to_nyquist(512_000, 48_000, 15_000.0).expect("resampler");
        let out = run(
            &mut resampler,
            &real_tone(30_000.0, 512_000.0, 1.0, 0, 512_000),
        );
        let level = real_component(&out[200..], 18_000.0, 48_000.0);
        assert!(level < 1e-3, "folded tone was {level}");
    }

    #[test]
    fn an_equal_rate_is_a_filtered_copy() {
        let mut resampler = to_nyquist(48_000, 48_000, 10_000.0).expect("resampler");
        let out = run(
            &mut resampler,
            &real_tone(1_000.0, 48_000.0, 1.0, 0, 48_000),
        );
        assert_eq!(out.len(), 48_000);
        assert!((real_component(&out[200..], 1_000.0, 48_000.0) - 0.5).abs() < 0.01);
    }

    #[test]
    fn blocks_of_any_size_give_identical_output() {
        let input = noise(30_011, 5);
        let whole = run(
            &mut to_nyquist(128_000, 48_000, 10_000.0).expect("r"),
            &input,
        );
        let mut chunked = to_nyquist(128_000, 48_000, 10_000.0).expect("r");
        let mut pieces = Vec::new();
        let mut rest = &input[..];
        for size in [1, 2, 3, 127, 128, 1_000, 7_001] {
            let (head, tail) = rest.split_at(size.min(rest.len()));
            chunked.process(head, &mut pieces);
            rest = tail;
        }
        chunked.process(rest, &mut pieces);
        assert_eq!(whole, pieces);
    }

    #[test]
    fn a_ratio_that_would_need_a_huge_filter_is_refused() {
        // 48,000 / gcd(2,400,001, 48,000) leaves an interpolation factor of 48,000.
        let error = to_nyquist(2_400_001, 48_000, 10_000.0).expect_err("refused");
        assert!(matches!(error, DspError::RatioTooComplex { .. }), "{error}");
    }

    #[test]
    fn a_passband_beyond_the_lower_nyquist_is_refused() {
        let error = to_nyquist(512_000, 48_000, 30_000.0).expect_err("refused");
        assert!(matches!(error, DspError::PassbandTooWide { .. }), "{error}");
    }

    #[test]
    fn a_stop_edge_above_the_lower_nyquist_or_below_the_pass_edge_is_refused() {
        for (pass, stop) in [
            (15_000.0, 25_000.0),
            (15_000.0, 15_000.0),
            (15_000.0, 10_000.0),
        ] {
            let error = Resampler::new(512_000, 48_000, pass, stop).expect_err("refused");
            assert!(matches!(error, DspError::PassbandTooWide { .. }), "{error}");
        }
    }

    #[test]
    fn a_tone_just_above_the_stop_edge_is_rejected_and_one_in_the_pass_band_is_not() {
        // Pass to 3.75 kHz, stop from 5 kHz: the cut is sharp, not spread over to 24 kHz.
        let level = |tone_hz: f64| {
            let mut resampler = Resampler::new(51_200, 48_000, 3_750.0, 5_000.0).expect("r");
            let out = run(
                &mut resampler,
                &real_tone(tone_hz, 51_200.0, 1.0, 0, 51_200),
            );
            20.0 * (real_component(&out[300..], tone_hz, 48_000.0) / 0.5).log10()
        };
        assert!(
            level(3_500.0).abs() < 0.1,
            "in the pass band: {} dB",
            level(3_500.0)
        );
        assert!(
            level(5_200.0) < -50.0,
            "just above the stop edge: {} dB",
            level(5_200.0)
        );
        assert!(level(8_000.0) < -55.0, "8 kHz: {} dB", level(8_000.0));
    }
}
