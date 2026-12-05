//! AM detection (answer DB): the envelope, or locked to the carrier ("synchronous"), the latter
//! using both sidebands or one.
//!
//! All of them end with a signal that is the carrier with the audio on it, which one stage turns
//! into audio at a steady level whatever the carrier's strength.

use std::f64::consts::TAU;

use messages::{AmDetector, CarrierLock};
use num_complex::Complex32;

use crate::dsp::sideband::SidebandFilter;

/// The synchronous detector's loop: natural frequency in radians a second, and damping.
const LOOP_HZ_RAD: f64 = 200.0;
const LOOP_DAMPING: f64 = 0.65;
/// The furthest from the channel's centre it will follow a carrier.
const PULL_HZ: f64 = 2_000.0;
/// The carrier counts as locked above the first of these, and as lost below the second. The
/// number is the mean cosine of the phase error: 1 when exactly locked, about 0 on noise.
const LOCKED_ABOVE: f32 = 0.7;
const LOST_BELOW: f32 = 0.5;
const LOCK_SECONDS: f64 = 0.1;
/// Losing the lock is noticed much sooner: a loop left running on noise after a transmission
/// ends would pass it as a loud burst.
const LOSE_SECONDS: f64 = 0.01;
/// How long the change between synchronous and envelope takes.
const SWITCH_SECONDS: f64 = 0.01;
/// The transition of the one-sideband filter, and its stopband.
const SIDEBAND_TRANSITION_HZ: f64 = 300.0;
const SIDEBAND_STOP_DB: f64 = 70.0;

/// The carrier's level follows the signal over this long.
const CARRIER_SECONDS: f64 = 0.1;
/// A quicker average, to see a carrier appear or go.
const QUICK_SECONDS: f64 = 0.002;
/// A carrier this long below a quarter of the level held has gone: longer than any trough of
/// the audio.
const GONE_SECONDS: f64 = 0.02;
/// After a carrier appears or goes, the level follows the quick average for this long.
const ACQUIRE_SECONDS: f64 = 0.01;
/// Audio below this is removed, with whatever steady level is left.
const AUDIO_LOW_HZ: f64 = 20.0;
/// Full modulation comes out at this, leaving room above for the tone control.
const FULL: f32 = 0.5;

/// The step of a one-pole average for a time constant.
fn step(seconds: f64, rate_hz: f64) -> f32 {
    (1.0 - (-1.0 / (seconds * rate_hz)).exp()) as f32
}

/// Divides the audio by the carrier it rides on.
///
/// A transmission can start and stop within a sample or two (aircraft radios do), and a level
/// that only followed slowly would make a full-scale thump each time. So a carrier that appears
/// or goes is taken over at once.
#[derive(Debug)]
struct CarrierLevel {
    carrier: f32,
    quick: f32,
    below_for: f32,
    /// Samples left of following the quick average.
    acquiring: f32,
    /// The slow average that the 20 Hz high-pass takes away.
    low: f32,
    carrier_step: f32,
    quick_step: f32,
    low_step: f32,
    gone_after: f32,
    acquire_for: f32,
}

impl CarrierLevel {
    fn new(rate_hz: f64) -> Self {
        Self {
            carrier: 0.0,
            quick: 0.0,
            below_for: 0.0,
            acquiring: 0.0,
            low: 0.0,
            carrier_step: step(CARRIER_SECONDS, rate_hz),
            quick_step: step(QUICK_SECONDS, rate_hz),
            low_step: step(1.0 / (TAU * AUDIO_LOW_HZ), rate_hz),
            gone_after: (GONE_SECONDS * rate_hz) as f32,
            acquire_for: (ACQUIRE_SECONDS * rate_hz) as f32,
        }
    }

    /// `level` is the carrier with the audio on it.
    fn process(&mut self, level: f32) -> f32 {
        self.quick += self.quick_step * (level - self.quick);
        self.below_for = if self.quick < self.carrier / 4.0 {
            self.below_for + 1.0
        } else {
            0.0
        };
        // Full modulation peaks at twice the carrier, so three times is a new carrier.
        if self.quick > 3.0 * self.carrier || self.below_for > self.gone_after {
            self.below_for = 0.0;
            self.acquiring = self.acquire_for;
        }
        if self.acquiring > 0.0 {
            self.acquiring -= 1.0;
            self.carrier = self.quick;
        } else {
            self.carrier += self.carrier_step * (level - self.carrier);
        }
        // Never less than half the sample itself: no sample can then come out above full.
        let by = self.carrier.max(level.abs() / 2.0).max(1e-6);
        let audio = FULL * (level - self.carrier) / by;
        self.low += self.low_step * (audio - self.low);
        (audio - self.low).clamp(-1.0, 1.0)
    }
}

/// A phase-locked loop that turns the signal until its carrier stands still on the real axis.
#[derive(Debug)]
struct CarrierLoop {
    phase: f32,
    /// Radians a sample.
    frequency: f32,
    most: f32,
    phase_gain: f32,
    frequency_gain: f32,
    quality: f32,
    quality_step: f32,
    lose_step: f32,
    locked: bool,
    /// How much of the output is the locked signal, rather than the envelope.
    mix: f32,
    mix_step: f32,
    rate_hz: f64,
}

impl CarrierLoop {
    fn new(rate_hz: f64) -> Self {
        let (omega, zeta) = (LOOP_HZ_RAD, LOOP_DAMPING);
        let decay = (-omega * zeta / rate_hz).exp();
        let phase_gain = 1.0 - decay * decay;
        let frequency_gain = -phase_gain
            + 2.0 * (1.0 - decay * (omega / rate_hz * (1.0 - zeta * zeta).sqrt()).cos());
        Self {
            phase: 0.0,
            frequency: 0.0,
            most: (TAU * PULL_HZ / rate_hz) as f32,
            phase_gain: phase_gain as f32,
            frequency_gain: frequency_gain as f32,
            quality: 0.0,
            quality_step: step(LOCK_SECONDS, rate_hz),
            lose_step: step(LOSE_SECONDS, rate_hz),
            locked: false,
            mix: 0.0,
            mix_step: (1.0 / (SWITCH_SECONDS * rate_hz)) as f32,
            rate_hz,
        }
    }

    /// The turned signal while locked, and the envelope (as a real signal) while not.
    fn process(&mut self, sample: Complex32) -> Complex32 {
        let (sin, cos) = self.phase.sin_cos();
        let turned = sample * Complex32::new(cos, -sin);
        let error = turned.im.atan2(turned.re);
        self.frequency =
            (self.frequency + self.frequency_gain * error).clamp(-self.most, self.most);
        self.phase = (self.phase + self.frequency + self.phase_gain * error)
            .rem_euclid(std::f32::consts::TAU);

        let size = sample.norm();
        let agreement = if size > 0.0 { turned.re / size } else { 0.0 };
        let towards = if agreement < self.quality {
            self.lose_step
        } else {
            self.quality_step
        };
        self.quality += towards * (agreement - self.quality);
        self.locked = if self.locked {
            self.quality > LOST_BELOW
        } else {
            self.quality > LOCKED_ABOVE
        };
        let wanted = if self.locked { 1.0 } else { 0.0 };
        self.mix += (wanted - self.mix).clamp(-self.mix_step, self.mix_step);
        turned * self.mix + Complex32::new(size * (1.0 - self.mix), 0.0)
    }

    fn lock(&self) -> CarrierLock {
        CarrierLock {
            locked: self.locked,
            offset_hz: (f64::from(self.frequency) * self.rate_hz / TAU) as f32,
        }
    }
}

#[derive(Debug)]
enum Kind {
    Envelope,
    Synchronous {
        carrier: CarrierLoop,
        sideband: Option<Box<SidebandFilter>>,
        turned: Vec<Complex32>,
        filtered: Vec<Complex32>,
    },
}

#[derive(Debug)]
pub(super) struct AmDemod {
    kind: Kind,
    level: CarrierLevel,
}

impl AmDemod {
    /// For a channel `width_hz` wide at `rate_hz`. `most_block` bounds how many samples a
    /// filter may hold back.
    pub(super) fn new(
        detector: AmDetector,
        rate_hz: f64,
        width_hz: f64,
        most_block: usize,
    ) -> Self {
        let synchronous = |band: Option<(f64, f64)>| Kind::Synchronous {
            carrier: CarrierLoop::new(rate_hz),
            sideband: band.map(|(low, high)| {
                Box::new(SidebandFilter::new(
                    rate_hz,
                    low,
                    high,
                    SIDEBAND_TRANSITION_HZ,
                    SIDEBAND_STOP_DB,
                    most_block,
                ))
            }),
            turned: Vec::new(),
            filtered: Vec::new(),
        };
        let half = width_hz / 2.0;
        // From the carrier out: it sits at the edge, where the filter lets half through.
        let kind = match detector {
            AmDetector::Envelope => Kind::Envelope,
            AmDetector::Synchronous => synchronous(None),
            AmDetector::SynchronousUpper => synchronous(Some((0.0, half))),
            AmDetector::SynchronousLower => synchronous(Some((-half, 0.0))),
        };
        Self {
            kind,
            level: CarrierLevel::new(rate_hz),
        }
    }

    pub(super) fn process(&mut self, channel: &[Complex32], out: &mut Vec<f32>) {
        let level = &mut self.level;
        match &mut self.kind {
            Kind::Envelope => out.extend(channel.iter().map(|s| level.process(s.norm()))),
            Kind::Synchronous {
                carrier,
                sideband,
                turned,
                filtered,
            } => {
                turned.clear();
                turned.extend(channel.iter().map(|&s| carrier.process(s)));
                match sideband {
                    None => out.extend(turned.iter().map(|s| level.process(s.re))),
                    Some(filter) => {
                        filtered.clear();
                        filter.process(turned, filtered);
                        // One side of a real signal holds half of it, so twice.
                        out.extend(filtered.iter().map(|s| level.process(2.0 * s.re)));
                    },
                }
            },
        }
    }

    /// How the synchronous detector is getting on; `None` for the envelope.
    pub(super) fn carrier(&self) -> Option<CarrierLock> {
        match &self.kind {
            Kind::Envelope => None,
            Kind::Synchronous { carrier, .. } => Some(carrier.lock()),
        }
    }
}
