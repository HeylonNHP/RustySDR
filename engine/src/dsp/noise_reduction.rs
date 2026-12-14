//! Spectral noise reduction for speech: NFM, AM and SSB (see
//! `docs/NOISE_REDUCTION_RESEARCH.md`).
//!
//! The audio is cut into overlapping frames. In each, the noise in every frequency bin is
//! estimated, and the bin is turned down by how little it stands above that noise. The parts are
//! the usual ones, chosen as WDSP's "NR2" chooses them:
//!
//! - the noise: T. Gerkmann and R. Hendriks, "Unbiased MMSE-based noise power estimation with low
//!   complexity and low tracking delay", 2012;
//! - the signal-to-noise ratio: the decision-directed estimate of Y. Ephraim and D. Malah, 1984;
//! - the gain: their minimum mean-square error log-spectral amplitude, 1985;
//! - against "musical noise", a widening average of the gains where much is being removed, taken
//!   from `emnr.c` of WDSP, copyright (C) 2015, 2025 Warren Pratt, NR0V, GNU GPL version 2 or
//!   later.
//!
//! The audio comes out one frame late, about 21 to 43 ms. It is not for music, CW or data: a
//! steady tone is in time taken to be noise.

use std::f32::consts::{EULER_GAMMA, TAU};
use std::sync::Arc;

use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// The shortest frame, in seconds; the next power of two above it is used.
const FRAME_SECONDS: f64 = 0.02;
/// Frames overlapping at any moment.
const OVERLAP: usize = 4;
/// The hop the published smoothing factors are for, in seconds: each is turned into a time
/// constant with it, so they mean the same at any frame length.
const REFERENCE_HOP_SECONDS: f64 = 0.016;
/// Smoothing of the signal-to-noise estimate, of the noise estimate and of the presence
/// probability, each per reference hop.
const PRIORI_SMOOTHING: f64 = 0.98;
const NOISE_SMOOTHING: f64 = 0.8;
const PRESENCE_SMOOTHING: f64 = 0.9;
/// The signal-to-noise ratio assumed where there is speech, when judging whether there is: 15 dB.
const PRESENT_SNR: f32 = 31.62;
/// A bin judged to hold speech for longer than this is allowed to update the noise a little, so
/// that a rise in the noise is followed.
const STUCK: f32 = 0.99;
/// The least signal-to-noise ratio believed, -25 dB.
const LEAST_PRIORI: f32 = 0.0032;
const MOST_POSTERIORI: f32 = 1_000.0;
/// Stands for silence, so that nothing is divided by zero.
const LEAST_NOISE: f32 = 1e-12;
/// A frame with less than this share of the noise's power shows that the noise has dropped.
const FALLEN: f32 = 0.25;
/// Full frames averaged to begin the noise estimate.
const LEARNING_FRAMES: u32 = 8;
/// Gains are averaged across bins when less than this share of the power is kept, over at most
/// this many hertz to each side.
const SMOOTH_BELOW: f32 = 0.75;
const SMOOTH_HZ: f64 = 230.0;

/// Reduces the noise in one channel of speech audio.
///
/// It is fed in blocks of any size, in place, and gives back as many samples as it was given,
/// [`NoiseReducer::latency`] late. It allocates when built and never after.
#[derive(Clone)]
pub struct NoiseReducer {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    /// The square root of a Hann window, used going in and coming out.
    window: Vec<f32>,
    /// The last frame's worth of input.
    frame: Vec<f32>,
    /// New samples waiting for a whole hop, and the finished ones going out meanwhile.
    incoming: Vec<f32>,
    outgoing: Vec<f32>,
    filled: usize,
    /// Where the overlapping frames are added up.
    sum: Vec<f32>,
    work: Vec<Complex32>,
    scratch: Vec<Complex32>,
    // For each bin from zero to half the sample rate.
    power: Vec<f32>,
    noise: Vec<f32>,
    presence: Vec<f32>,
    /// The last frame's kept power over its noise.
    kept: Vec<f32>,
    gain: Vec<f32>,
    /// Running totals of the gains, for averaging them.
    totals: Vec<f32>,
    priori_smoothing: f32,
    noise_smoothing: f32,
    presence_smoothing: f32,
    /// The least any bin is turned down to.
    floor: f32,
    /// The most bins averaged to each side.
    most_reach: f32,
    frames: u32,
}

impl std::fmt::Debug for NoiseReducer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoiseReducer")
            .field("frame", &self.frame.len())
            .field("floor", &self.floor)
            .finish_non_exhaustive()
    }
}

/// A smoothing factor given per reference hop, for a hop of `hop_seconds`.
fn per_hop(factor: f64, hop_seconds: f64) -> f32 {
    (factor.ln() * hop_seconds / REFERENCE_HOP_SECONDS).exp() as f32
}

/// The exponential integral E1, by the fits 5.1.53 and 5.1.56 of Abramowitz and Stegun.
fn exponential_integral(x: f32) -> f32 {
    if x < 1.0 {
        -x.ln() - EULER_GAMMA
            + x * (0.999_991_93
                + x * (-0.249_910_55 + x * (0.055_199_68 + x * (-0.009_760_04 + x * 0.001_078_57))))
    } else {
        let top = 0.267_773_73 + x * (8.634_761 + x * (18.059_017 + x * (8.573_329 + x)));
        let bottom = 3.958_497 + x * (21.099_653 + x * (25.632_956 + x * (9.573_322 + x)));
        (-x).exp() / x * top / bottom
    }
}

impl NoiseReducer {
    /// For audio at `rate_hz`, turning noise down by at most `most_db`.
    pub fn new(rate_hz: f64, most_db: f32) -> Self {
        let len = ((rate_hz * FRAME_SECONDS) as usize)
            .next_power_of_two()
            .max(4 * OVERLAP);
        let hop = len / OVERLAP;
        let bins = len / 2 + 1;
        let hop_seconds = hop as f64 / rate_hz;
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(len);
        let inverse = planner.plan_fft_inverse(len);
        let scratch_len = forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len());
        let mut reducer = Self {
            forward,
            inverse,
            window: (0..len)
                .map(|n| (0.5 - 0.5 * (TAU * n as f32 / len as f32).cos()).sqrt())
                .collect(),
            frame: vec![0.0; len],
            incoming: vec![0.0; hop],
            outgoing: vec![0.0; hop],
            filled: 0,
            sum: vec![0.0; len],
            work: vec![Complex32::default(); len],
            scratch: vec![Complex32::default(); scratch_len],
            power: vec![0.0; bins],
            noise: vec![0.0; bins],
            presence: vec![0.0; bins],
            kept: vec![1.0; bins],
            gain: vec![1.0; bins],
            totals: vec![0.0; bins + 1],
            priori_smoothing: per_hop(PRIORI_SMOOTHING, hop_seconds),
            noise_smoothing: per_hop(NOISE_SMOOTHING, hop_seconds),
            presence_smoothing: per_hop(PRESENCE_SMOOTHING, hop_seconds),
            floor: 1.0,
            most_reach: (SMOOTH_HZ * len as f64 / rate_hz) as f32,
            frames: 0,
        };
        reducer.set_most_db(most_db);
        reducer
    }

    /// Change how far noise is turned down, without a gap.
    pub fn set_most_db(&mut self, most_db: f32) {
        self.floor = 10.0_f32.powf(-most_db.max(0.0) / 20.0);
    }

    /// How many samples late the audio comes out.
    pub fn latency(&self) -> usize {
        self.frame.len()
    }

    /// Reduce the noise in `audio`, in place.
    pub fn process(&mut self, audio: &mut [f32]) {
        for sample in audio {
            // One bad sample would otherwise stay in the noise estimate for good.
            self.incoming[self.filled] = if sample.is_finite() { *sample } else { 0.0 };
            *sample = self.outgoing[self.filled];
            self.filled += 1;
            if self.filled == self.incoming.len() {
                self.filled = 0;
                self.turn();
            }
        }
    }

    /// Take in a hop of new samples and finish a hop of old ones.
    fn turn(&mut self) {
        let len = self.frame.len();
        let hop = self.incoming.len();
        self.frame.copy_within(hop.., 0);
        self.frame[len - hop..].copy_from_slice(&self.incoming);
        for ((bin, sample), window) in self.work.iter_mut().zip(&self.frame).zip(&self.window) {
            *bin = Complex32::new(sample * window, 0.0);
        }
        self.forward
            .process_with_scratch(&mut self.work, &mut self.scratch);
        for (power, bin) in self.power.iter_mut().zip(&self.work) {
            *power = bin.norm_sqr();
        }
        // Until the frame has filled, the silence in it would be learned as the noise.
        self.frames = self.frames.saturating_add(1);
        let full = self.frames.saturating_sub(OVERLAP as u32 - 1);
        if full > 0 {
            if full <= LEARNING_FRAMES {
                self.learn_noise(full);
            } else {
                self.follow_a_fall();
                self.track_noise();
            }
            self.weigh();
            self.even_out();
            self.apply();
        }
        self.inverse
            .process_with_scratch(&mut self.work, &mut self.scratch);
        // The inverse is `len` times too big, and the overlapping windows add to half the
        // number of them.
        let scale = 2.0 / (len * OVERLAP) as f32;
        for ((sum, bin), window) in self.sum.iter_mut().zip(&self.work).zip(&self.window) {
            *sum += bin.re * window * scale;
        }
        self.outgoing.copy_from_slice(&self.sum[..hop]);
        self.sum.copy_within(hop.., 0);
        self.sum[len - hop..].fill(0.0);
    }

    /// The first estimate: the average of the `count` full frames so far.
    fn learn_noise(&mut self, count: u32) {
        for (noise, &power) in self.noise.iter_mut().zip(&self.power) {
            *noise += (power.max(LEAST_NOISE) - *noise) / count as f32;
        }
    }

    /// Where a whole frame is far quieter than the noise is thought to be, the noise has
    /// dropped, as FM's does when a carrier appears: bring the estimate down with it at once.
    /// Left to itself it would take a second, turning down the start of what is said.
    fn follow_a_fall(&mut self) {
        let heard: f32 = self.power.iter().sum();
        let thought: f32 = self.noise.iter().sum();
        if heard < FALLEN * thought {
            let by = heard / thought;
            for noise in &mut self.noise {
                *noise = (*noise * by).max(LEAST_NOISE);
            }
        }
    }

    /// Update the noise from each bin, as far as it is unlikely to hold speech.
    fn track_noise(&mut self) {
        let odds = PRESENT_SNR / (1.0 + PRESENT_SNR);
        for ((noise, presence), &power) in self
            .noise
            .iter_mut()
            .zip(&mut self.presence)
            .zip(&self.power)
        {
            let mut speech = 1.0
                / (1.0
                    + (1.0 + PRESENT_SNR) * (-(power / *noise).min(MOST_POSTERIORI) * odds).exp());
            *presence += (1.0 - self.presence_smoothing) * (speech - *presence);
            if *presence > STUCK {
                speech = speech.min(STUCK);
            }
            let heard = (1.0 - speech) * power + speech * *noise;
            *noise = (*noise + (1.0 - self.noise_smoothing) * (heard - *noise)).max(LEAST_NOISE);
        }
    }

    /// Work out each bin's gain.
    fn weigh(&mut self) {
        for ((gain, kept), (&power, &noise)) in self
            .gain
            .iter_mut()
            .zip(&mut self.kept)
            .zip(self.power.iter().zip(&self.noise))
        {
            let posteriori = (power / noise).min(MOST_POSTERIORI);
            let priori = (self.priori_smoothing * *kept
                + (1.0 - self.priori_smoothing) * (posteriori - 1.0).max(0.0))
            .max(LEAST_PRIORI);
            let share = priori / (1.0 + priori);
            let v = (share * posteriori).max(1e-6);
            *gain = (share * (0.5 * exponential_integral(v)).exp()).min(1.0);
            *kept = *gain * *gain * posteriori;
        }
    }

    /// Where much is being removed, average each gain with its neighbours, so that lone bins do
    /// not flicker on and off.
    fn even_out(&mut self) {
        let (mut before, mut after) = (0.0, 0.0);
        for (&gain, &power) in self.gain.iter().zip(&self.power) {
            before += power;
            after += gain * gain * power;
        }
        if before <= 0.0 || after >= SMOOTH_BELOW * before {
            return;
        }
        let reach = (self.most_reach * (1.0 - after / before / SMOOTH_BELOW)).round() as usize;
        if reach == 0 {
            return;
        }
        let mut total = 0.0;
        for (slot, &gain) in self.totals[1..].iter_mut().zip(&self.gain) {
            total += gain;
            *slot = total;
        }
        let bins = self.gain.len();
        for (n, gain) in self.gain.iter_mut().enumerate() {
            // Narrower at the two ends, so that it stays centred.
            let reach = reach.min(n).min(bins - 1 - n);
            *gain = (self.totals[n + reach + 1] - self.totals[n - reach]) / (2 * reach + 1) as f32;
        }
    }

    /// Turn the spectrum down by the gains, both halves alike.
    fn apply(&mut self) {
        let len = self.work.len();
        for (n, &gain) in self.gain.iter().enumerate() {
            let gain = gain.max(self.floor);
            self.work[n] *= gain;
            if n > 0 && n < len - n {
                self.work[len - n] *= gain;
            }
        }
    }
}

#[cfg(test)]
mod tests;
