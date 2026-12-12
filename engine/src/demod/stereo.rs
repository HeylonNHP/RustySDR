//! The FM broadcast stereo decoder (answers DM to DP in `docs/DSP_ARCH_DECISIONS.md`).
//!
//! The input is the discriminator's output, the multiplex signal (MPX): the sum of the left and
//! right channels, a 19 kHz pilot, and the difference of the channels on a suppressed 38 kHz
//! subcarrier. In steps:
//!
//! 1. The MPX is brought down to about 128 kHz, rejecting everything above 74 kHz, where the
//!    noise of a weak signal is strongest, so that it does not fold into the difference band.
//! 2. A linear-phase band-pass takes out the pilot, and a narrow second-order phase-locked loop
//!    (20 Hz noise bandwidth) follows it. The MPX is delayed by the band-pass's own delay, so the
//!    38 kHz carrier made from the loop's phase lines up with the signal it demodulates.
//! 3. The sum and difference are each low-passed to 15 kHz and brought to the audio rate by the
//!    same filter, so they stay aligned.
//! 4. How good the pilot is, as a carrier-to-noise ratio, sets how much of the difference is
//!    used. It fades toward mono as the signal weakens, treble first, taking 25 ms both
//!    ways. Without a locked pilot the result is exactly mono.
//!
//! The pilot's own noise is measured from what is left of it once the locked pilot is taken away,
//! so the estimate does not depend on how loud the programme is.

use std::f64::consts::{PI, TAU};

use num_complex::Complex32;

use super::DemodError;
use crate::dsp::decimate::Decimator;
use crate::dsp::design::{STOPBAND_DB, lowpass};
use crate::dsp::resample::Resampler;

/// The pilot's frequency.
const PILOT_HZ: f64 = 19_000.0;
/// The MPX content that matters reaches this high: the difference signal's upper edge.
const MPX_PASS_HZ: f64 = 54_000.0;
/// The lowest rate the MPX can be worked at: the rejected band must start above the passed one.
const LEAST_MPX_RATE_HZ: u32 = 112_000;
/// The rate to aim for.
const TARGET_MPX_RATE_HZ: u32 = 120_000;
/// The pilot band-pass: half its width (the -6 dB points), and its transition.
const PILOT_HALF_BAND_HZ: f64 = 1_000.0;
const PILOT_TRANSITION_HZ: f64 = 2_000.0;
/// The phase-locked loop's noise bandwidth, in hertz, and its damping.
const LOOP_BANDWIDTH_HZ: f64 = 20.0;
const LOOP_DAMPING: f64 = 0.707;
/// How far the loop may move from the pilot's nominal frequency.
const LOOP_RANGE_HZ: f64 = 150.0;
/// The cut-off of the smoothing that removes the loop's 38 kHz ripple.
const DETECTOR_SMOOTHING_HZ: f64 = 400.0;
/// How quickly the pilot's size is followed, and how long its noise is averaged over.
const AMPLITUDE_SECONDS: f64 = 0.02;
const NOISE_SECONDS: f64 = 0.1;
/// Added to the pilot's signal-to-noise ratio, in decibels, to give the carrier-to-noise ratio
/// of the channel (found by `engine/tests/stereo.rs`).
const PILOT_TO_CARRIER_DB: f64 = -9.3;
/// Where the treble is split from the rest of the difference signal, and how much sooner than
/// the rest it goes to mono, in decibels of carrier-to-noise ratio.
const TREBLE_SPLIT_HZ: f64 = 3_000.0;
const TREBLE_HEAD_START_DB: f64 = 3.0;
/// The carrier-to-noise ratio span from mono to full stereo, in decibels.
const BLEND_SPAN_DB: f64 = 6.0;
/// How long the blend takes to go toward mono, and to come back.
const ATTACK_SECONDS: f64 = 0.025;
const RELEASE_SECONDS: f64 = 0.025;
/// Pilot detection: the in-phase share of the pilot needed to say the loop is locked.
const LOCK_ON_PHASE: f64 = 0.9;
const LOCK_OFF_PHASE: f64 = 0.7;
/// And the pilot's signal-to-noise ratio, in decibels.
const LOCK_ON_PNR_DB: f64 = 10.0;
const LOCK_OFF_PNR_DB: f64 = 6.0;

/// Whether a wide-FM channel of this width carries the difference signal at all.
pub(super) fn width_fits_stereo(width_hz: u32) -> bool {
    width_hz >= 140_000
}

#[derive(Debug)]
pub(super) struct StereoDecoder {
    /// `None` when the MPX rate is already the working rate: nothing to remove or alias.
    decimator: Option<Decimator>,
    scratch_in: Vec<Complex32>,
    scratch_out: Vec<Complex32>,
    /// The pilot band-pass, and the MPX waiting to be filtered: its memory, then new samples.
    pilot_taps: Vec<f32>,
    history: Vec<f32>,
    /// Half the band-pass's length: how far the MPX is delayed.
    delay: usize,
    // The phase-locked loop.
    phase: f64,
    frequency: f64,
    nominal: f64,
    kp: f64,
    ki: f64,
    range: f64,
    smoothing: f64,
    in_phase: f64,
    quadrature: f64,
    // What the pilot measures.
    amplitude_gain: f64,
    amplitude: f64,
    noise_gain: f64,
    noise: f64,
    in_phase_share: f64,
    locked: bool,
    /// The correction for the discriminator's response at 38 kHz.
    carrier_gain: f64,
    sum: Resampler,
    difference: Resampler,
    mid: Vec<f32>,
    side: Vec<f32>,
    mixed: Vec<f32>,
    delayed: Vec<f32>,
    // The blend.
    forced: bool,
    threshold_db: f64,
    low_gain: f64,
    high_gain: f64,
    attack: f64,
    release: f64,
    treble_smoothing: f64,
    treble: f64,
}

impl StereoDecoder {
    /// A decoder for MPX at `mpx_hz` (the discriminator's rate) giving audio at `audio_hz`.
    ///
    /// # Errors
    ///
    /// Returns a [`DemodError`] if the rates cannot be connected by the filters here.
    pub(super) fn new(mpx_hz: u32, audio_hz: u32) -> Result<Self, DemodError> {
        let factor = (1..=(mpx_hz / TARGET_MPX_RATE_HZ).max(1))
            .rev()
            .find(|factor| mpx_hz.is_multiple_of(*factor))
            .unwrap_or(1);
        let rate_hz = mpx_hz / factor;
        if rate_hz < LEAST_MPX_RATE_HZ {
            return Err(DemodError::SampleRateTooLow {
                rate_hz: mpx_hz,
                width_hz: 200_000,
                needed_hz: LEAST_MPX_RATE_HZ,
            });
        }
        let fs = f64::from(rate_hz);
        // A filter only has a job when the rate is divided. At factor 1 its transition band
        // would not even fit below half the rate.
        let decimator = (factor > 1).then(|| {
            let stop = fs - MPX_PASS_HZ;
            let taps = lowpass(
                f64::midpoint(MPX_PASS_HZ, stop),
                stop - MPX_PASS_HZ,
                f64::from(mpx_hz),
                STOPBAND_DB,
            );
            Decimator::new(taps, factor as usize)
        });
        // The pilot band-pass is the low-pass moved up to the pilot.
        let prototype = lowpass(PILOT_HALF_BAND_HZ, PILOT_TRANSITION_HZ, fs, STOPBAND_DB);
        let middle = (prototype.len() - 1) / 2;
        let pilot_taps: Vec<f32> = prototype
            .iter()
            .enumerate()
            .map(|(n, tap)| {
                let x = n as f64 - middle as f64;
                (2.0 * f64::from(*tap) * (TAU * PILOT_HZ * x / fs).cos()) as f32
            })
            .collect();
        let omega_n = 2.0 * LOOP_BANDWIDTH_HZ / (LOOP_DAMPING + 1.0 / (4.0 * LOOP_DAMPING));
        let one_pole = |seconds: f64, rate: f64| 1.0 - (-1.0 / (seconds * rate)).exp();
        let x = PI * 38_000.0 / f64::from(mpx_hz);
        Ok(Self {
            decimator,
            scratch_in: Vec::new(),
            scratch_out: Vec::new(),
            history: vec![0.0; pilot_taps.len() - 1],
            delay: middle,
            pilot_taps,
            phase: 0.0,
            frequency: 0.0,
            nominal: TAU * PILOT_HZ / fs,
            kp: 2.0 * LOOP_DAMPING * omega_n / fs,
            ki: (omega_n / fs).powi(2),
            range: TAU * LOOP_RANGE_HZ / fs,
            smoothing: 1.0 - (-TAU * DETECTOR_SMOOTHING_HZ / fs).exp(),
            in_phase: 0.0,
            quadrature: 0.0,
            amplitude_gain: one_pole(AMPLITUDE_SECONDS, fs),
            amplitude: 0.0,
            noise_gain: one_pole(NOISE_SECONDS, fs),
            noise: 1.0,
            in_phase_share: 0.0,
            locked: false,
            carrier_gain: x / x.sin(),
            sum: Resampler::new(
                rate_hz,
                audio_hz,
                15_000.0,
                18_500.0_f64.min(f64::from(audio_hz) * 0.475),
            )?,
            difference: Resampler::new(
                rate_hz,
                audio_hz,
                15_000.0,
                18_500.0_f64.min(f64::from(audio_hz) * 0.475),
            )?,
            mid: Vec::new(),
            side: Vec::new(),
            mixed: Vec::new(),
            delayed: Vec::new(),
            forced: false,
            threshold_db: 22.0,
            low_gain: 0.0,
            high_gain: 0.0,
            attack: one_pole(ATTACK_SECONDS, f64::from(audio_hz)),
            release: one_pole(RELEASE_SECONDS, f64::from(audio_hz)),
            treble_smoothing: one_pole(1.0 / (TAU * TREBLE_SPLIT_HZ), f64::from(audio_hz)),
            treble: 0.0,
        })
    }

    /// Stereo whenever there is a pilot (`true`), or fading to mono as the signal weakens.
    pub(super) fn set_forced(&mut self, forced: bool) {
        self.forced = forced;
    }

    /// The carrier-to-noise ratio, in decibels, at which the stereo is complete.
    pub(super) fn set_threshold(&mut self, db: f32) {
        self.threshold_db = f64::from(db);
    }

    /// How much of the difference signal is in use: 0 is mono, 1 is full stereo.
    pub(super) fn blend(&self) -> f32 {
        self.low_gain as f32
    }

    /// The pilot's signal-to-noise ratio, in decibels.
    pub(super) fn pilot_db(&self) -> f64 {
        let power = 2.0 * self.amplitude * self.amplitude;
        10.0 * (power / self.noise.max(1e-30)).max(1e-30).log10()
    }

    /// Forget the station: a new one starts as mono.
    pub(super) fn reset(&mut self) {
        self.locked = false;
        self.amplitude = 0.0;
        self.noise = 1.0;
        self.in_phase_share = 0.0;
        self.low_gain = 0.0;
        self.high_gain = 0.0;
    }

    /// Decode `mpx`, appending the left and right audio.
    pub(super) fn process(&mut self, mpx: &[f32], left: &mut Vec<f32>, right: &mut Vec<f32>) {
        self.scratch_out.clear();
        if let Some(decimator) = &mut self.decimator {
            self.scratch_in.clear();
            self.scratch_in
                .extend(mpx.iter().map(|&x| Complex32::new(x, 0.0)));
            decimator.process(&self.scratch_in, &mut self.scratch_out);
        } else {
            self.scratch_out
                .extend(mpx.iter().map(|&x| Complex32::new(x, 0.0)));
        }
        let taps = self.pilot_taps.len();
        let first = self.history.len();
        self.history
            .extend(self.scratch_out.iter().map(|sample| sample.re));
        self.mixed.clear();
        self.delayed.clear();
        let count = self.history.len() - (taps - 1);
        for n in 0..count {
            let window = &self.history[n..n + taps];
            let pilot: f32 = self.pilot_taps.iter().zip(window).map(|(t, x)| t * x).sum();
            // The MPX that lines up with the pilot just found.
            let signal = self.history[n + self.delay];
            let carrier = self.track(f64::from(pilot));
            self.delayed.push(signal);
            self.mixed.push((f64::from(signal) * carrier) as f32);
        }
        let keep = self.history.len() - (taps - 1);
        self.history.drain(..keep);
        debug_assert_eq!(first, taps - 1);
        self.mid.clear();
        self.side.clear();
        self.sum.process(&self.delayed, &mut self.mid);
        self.difference.process(&self.mixed, &mut self.side);
        self.matrix(left, right);
    }

    /// One step of the loop on a sample of the pilot band; returns the 38 kHz carrier, scaled
    /// to demodulate the difference signal.
    fn track(&mut self, pilot: f64) -> f64 {
        let (sin, cos) = self.phase.sin_cos();
        self.in_phase += self.smoothing * (pilot * cos - self.in_phase);
        self.quadrature += self.smoothing * (-pilot * sin - self.quadrature);
        let size = self.in_phase.hypot(self.quadrature);
        let error = if size > 1e-12 {
            self.quadrature / size
        } else {
            0.0
        };
        self.frequency = (self.frequency + self.ki * error).clamp(-self.range, self.range);
        self.phase += self.nominal + self.frequency + self.kp * error;
        if self.phase > TAU {
            self.phase -= TAU;
        }
        // How big the pilot is, and how much of what is in the band the loop leaves over.
        self.amplitude += self.amplitude_gain * (size - self.amplitude);
        let residual = pilot - 2.0 * self.amplitude * cos;
        self.noise += self.noise_gain * (residual * residual - self.noise);
        let share = if size > 1e-12 {
            self.in_phase / size
        } else {
            0.0
        };
        self.in_phase_share += self.noise_gain * (share - self.in_phase_share);
        // The difference signal's carrier is twice the phase this pilot sample had (before the
        // loop moved on), a quarter turn on.
        -2.0 * self.carrier_gain * 2.0 * sin * cos
    }

    /// Combine sum and difference into the two channels, with the blend applied.
    fn matrix(&mut self, left: &mut Vec<f32>, right: &mut Vec<f32>) {
        self.update_lock();
        let snr = self.pilot_db() + PILOT_TO_CARRIER_DB;
        let (low_target, high_target) = if !self.locked {
            (0.0, 0.0)
        } else if self.forced {
            (1.0, 1.0)
        } else {
            let edge = self.threshold_db - BLEND_SPAN_DB;
            (
                ((snr - edge) / BLEND_SPAN_DB).clamp(0.0, 1.0),
                ((snr - edge - TREBLE_HEAD_START_DB) / BLEND_SPAN_DB).clamp(0.0, 1.0),
            )
        };
        let count = self.mid.len().min(self.side.len());
        for n in 0..count {
            let (mid, side) = (f64::from(self.mid[n]), f64::from(self.side[n]));
            self.treble += self.treble_smoothing * (side - self.treble);
            let (bass, high) = (self.treble, side - self.treble);
            self.low_gain = follow(self.low_gain, low_target, self.attack, self.release);
            self.high_gain = follow(self.high_gain, high_target, self.attack, self.release);
            let difference = self.low_gain * bass + self.high_gain * high;
            left.push((mid + difference) as f32);
            right.push((mid - difference) as f32);
        }
    }

    fn update_lock(&mut self) {
        let pnr = self.pilot_db();
        if self.locked {
            self.locked = self.in_phase_share > LOCK_OFF_PHASE && pnr > LOCK_OFF_PNR_DB;
        } else {
            self.locked = self.in_phase_share > LOCK_ON_PHASE && pnr > LOCK_ON_PNR_DB;
        }
    }
}

/// Move `value` toward `target`: at the attack rate when going down, the release rate up.
/// Close enough to nothing is nothing, so that mono is exactly mono.
fn follow(value: f64, target: f64, attack: f64, release: f64) -> f64 {
    let rate = if target < value { attack } else { release };
    let next = value + rate * (target - value);
    if next < 1e-6 && target <= 0.0 {
        0.0
    } else {
        next
    }
}

#[cfg(test)]
mod tests;
