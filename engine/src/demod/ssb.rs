//! SSB: one sideband of a signal whose carrier is not sent.
//!
//! The receiver tunes to the middle of the wanted sideband, so that the channel filter, which is
//! centred on zero, passes it and nothing of the other. What is left is moved back to where its
//! tones belong. Having no carrier to go by, the level is held by an automatic gain that sees a
//! little ahead (answer DD).

use std::collections::VecDeque;

use messages::{AgcSpeed, DemodMode};
use num_complex::Complex32;

use crate::dsp::mixer::Mixer;
use crate::dsp::noise_reduction::NoiseReducer;

/// The passband starts this far from the dial frequency, in hertz.
pub(super) const LOW_EDGE_HZ: f64 = 150.0;
/// The channel filter's transition and stopband: enough to remove the other sideband.
pub(super) const TRANSITION_HZ: f64 = 300.0;
pub(super) const STOP_DB: f64 = 80.0;

/// How far ahead the gain sees, and how fast it comes down, in seconds.
const AHEAD_SECONDS: f64 = 0.008;
const ATTACK_SECONDS: f64 = 0.002;
/// The level the strongest part of the audio is held at.
const TARGET: f32 = 0.5;
/// The most it amplifies: 80 dB.
const MOST_GAIN: f32 = 10_000.0;

/// How far the middle of a sideband `width_hz` wide is from the dial frequency: above it for
/// upper sideband, below (negative) for lower, and nothing for other modes.
pub(super) fn middle_hz(mode: DemodMode, width_hz: f64) -> f64 {
    let middle = LOW_EDGE_HZ + width_hz / 2.0;
    match mode {
        DemodMode::SsbUpper => middle,
        DemodMode::SsbLower => -middle,
        DemodMode::FmWide | DemodMode::FmNarrow | DemodMode::Am => 0.0,
    }
}

/// How long the gain waits before rising again, and how fast it then rises, in seconds.
fn hang_and_decay(speed: AgcSpeed) -> (f64, f64) {
    match speed {
        AgcSpeed::Fast => (0.0, 0.05),
        AgcSpeed::Medium => (0.0, 0.25),
        AgcSpeed::Slow => (1.0, 0.5),
    }
}

#[derive(Debug)]
struct Agc {
    /// The size the gain is set by.
    level: f32,
    attack: f32,
    decay: f32,
    hang: u32,
    hanging: u32,
    /// The samples seen and not yet given out.
    ahead: VecDeque<Complex32>,
    ahead_len: usize,
}

impl Agc {
    fn new(speed: AgcSpeed, rate_hz: f64) -> Self {
        let step = |seconds: f64| (1.0 - (-1.0 / (seconds * rate_hz)).exp()) as f32;
        let (hang, decay) = hang_and_decay(speed);
        let ahead_len = (AHEAD_SECONDS * rate_hz) as usize;
        Self {
            level: 0.0,
            attack: step(ATTACK_SECONDS),
            decay: step(decay),
            hang: (hang * rate_hz) as u32,
            hanging: 0,
            ahead: VecDeque::with_capacity(ahead_len + 1),
            ahead_len,
        }
    }

    /// Takes a sample in and gives an earlier one out, with the gain that holds it at the level,
    /// once there is one.
    fn process(&mut self, sample: Complex32) -> Option<(Complex32, f32)> {
        let size = sample.norm();
        if size > self.level {
            self.level += self.attack * (size - self.level);
            self.hanging = self.hang;
        } else if self.hanging > 0 {
            self.hanging -= 1;
        } else {
            self.level += self.decay * (size - self.level);
        }
        self.ahead.push_back(sample);
        if self.ahead.len() <= self.ahead_len {
            return None;
        }
        let gain = (TARGET / self.level.max(TARGET / MOST_GAIN)).min(MOST_GAIN);
        self.ahead.pop_front().map(|old| (old, gain))
    }
}

#[derive(Debug)]
pub(super) struct SsbDemod {
    agc: Agc,
    /// Moves the sideband back from around zero.
    back: Mixer,
    levelled: Vec<Complex32>,
    /// The gain for each sample of `levelled`, and those waiting for the noise reducer's audio.
    gains: VecDeque<f32>,
}

impl SsbDemod {
    pub(super) fn new(speed: AgcSpeed, rate_hz: f64, middle_hz: f64) -> Self {
        Self {
            agc: Agc::new(speed, rate_hz),
            // The mixer moves signals down by what it is given.
            back: Mixer::new(rate_hz, -middle_hz),
            levelled: Vec::new(),
            gains: VecDeque::new(),
        }
    }

    /// Demodulate, and reduce the noise if there is a `reducer`: before the gain, so that the
    /// noise it measures does not rise and fall with it.
    pub(super) fn process(
        &mut self,
        channel: &[Complex32],
        out: &mut Vec<f32>,
        reducer: Option<&mut NoiseReducer>,
    ) {
        self.levelled.clear();
        // The reducer gives its audio this much later, and each gain waits for its sample.
        let late = reducer.as_ref().map_or(0, |reducer| reducer.latency());
        while self.gains.len() < late {
            self.gains.push_front(0.0);
        }
        self.gains.truncate(late);
        for &sample in channel {
            if let Some((old, gain)) = self.agc.process(sample) {
                self.levelled.push(old);
                self.gains.push_back(gain);
            }
        }
        self.back.process(&mut self.levelled);
        let start = out.len();
        out.extend(self.levelled.iter().map(|s| s.re));
        if let Some(reducer) = reducer {
            reducer.process(&mut out[start..]);
        }
        for (sample, gain) in out[start..]
            .iter_mut()
            .zip(self.gains.drain(..self.levelled.len()))
        {
            *sample = (*sample * gain).clamp(-1.0, 1.0);
        }
    }
}
