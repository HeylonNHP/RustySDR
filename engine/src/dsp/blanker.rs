//! Impulse noise blanker: mutes the radio's samples for an instant when a spike goes by.
//!
//! Ignition, power-line and switching-supply noise arrives as clicks, each a few microseconds to
//! a few tens of microseconds long. The channel filter would spread such a click into a thud, so
//! this works on the samples as the radio gave them, before any filter.
//!
//! It keeps a running average of the signal's power. A sample whose power is more than a set
//! number of times the average is a spike. The samples are held back a little, so that the gain
//! can fall to nothing just before the spike arrives, stay there until it is past, and rise
//! again. The gain moves in a straight line, never in a step, because a hard cut is a click of
//! its own. The shape follows WDSP's `nob.c` and CuteSDR's `CNoiseProc`, written afresh.
//!
//! Wherever it does not trigger the output is the input, exactly, [`NoiseBlanker::latency`]
//! samples late. It is for clicks: steady hiss is the noise reducer's work, and a train of
//! clicks a thousand times a second would leave little but gaps.

use num_complex::Complex32;

/// The span the running average follows, in seconds.
const AVERAGE_SECONDS: f64 = 0.005;
/// How long the gain is down before the spike, so that its start is caught whole.
const ADVANCE_SECONDS: f64 = 0.000_005;
/// How long the gain takes to fall, and to rise again.
const FADE_SECONDS: f64 = 0.000_01;
/// How long the gain stays down after the last sample judged a spike.
const HANG_SECONDS: f64 = 0.000_02;
/// Stands for silence, so that a dead-quiet channel does not make every sample a spike.
const LEAST_POWER: f32 = 1e-12;

/// Mutes impulse noise in a stream of complex samples.
///
/// It works in place on blocks of any size. It allocates when built and never after.
#[derive(Debug, Clone)]
pub struct NoiseBlanker {
    /// How many times the average power a sample must have to be a spike.
    power_ratio: f32,
    /// The samples held back, a ring of [`NoiseBlanker::latency`] of them.
    delay: Vec<Complex32>,
    next: usize,
    /// The running average of the power, and the samples it has seen, until it is warm.
    average: f32,
    seen: usize,
    warm_after: usize,
    smoothing: f32,
    /// Samples the gain is still to be held down for.
    down_for: usize,
    /// What a spike keeps the gain down for: the fade, the advance and the hang.
    hold: usize,
    gain: f32,
    step: f32,
}

/// The number of samples in `seconds`, and at least `least`.
fn samples(seconds: f64, rate_hz: f64, least: usize) -> usize {
    ((seconds * rate_hz).round() as usize).max(least)
}

impl NoiseBlanker {
    /// For samples at `rate_hz`, muting those more than `times` times as loud as usual, in
    /// amplitude. A lower number blanks more.
    pub fn new(rate_hz: f64, times: f32) -> Self {
        let advance = samples(ADVANCE_SECONDS, rate_hz, 1);
        let fade = samples(FADE_SECONDS, rate_hz, 2);
        let hang = samples(HANG_SECONDS, rate_hz, 1);
        let delay = advance + fade;
        let warm_after = samples(AVERAGE_SECONDS, rate_hz, 16);
        let mut blanker = Self {
            power_ratio: 1.0,
            delay: vec![Complex32::default(); delay],
            next: 0,
            average: 0.0,
            seen: 0,
            warm_after,
            smoothing: 1.0 / warm_after as f32,
            down_for: 0,
            hold: delay + hang,
            gain: 1.0,
            step: 1.0 / fade as f32,
        };
        blanker.set_times(times);
        blanker
    }

    /// Change how loud a spike must be, without a gap.
    pub fn set_times(&mut self, times: f32) {
        let amplitude = times.max(1.0);
        self.power_ratio = amplitude * amplitude;
    }

    /// How many samples late the samples come out.
    pub fn latency(&self) -> usize {
        self.delay.len()
    }

    /// Mute the spikes in `samples`, in place.
    pub fn process(&mut self, samples: &mut [Complex32]) {
        for sample in samples {
            // One bad sample would otherwise stay in the average for good.
            let new = if sample.re.is_finite() && sample.im.is_finite() {
                *sample
            } else {
                Complex32::default()
            };
            let power = new.norm_sqr();
            if self.seen >= self.warm_after
                && power > self.power_ratio * self.average.max(LEAST_POWER)
            {
                self.down_for = self.hold;
            }
            self.follow(power);

            let old = std::mem::replace(&mut self.delay[self.next], new);
            self.next += 1;
            if self.next == self.delay.len() {
                self.next = 0;
            }
            self.gain = if self.down_for > 0 {
                self.down_for -= 1;
                (self.gain - self.step).max(0.0)
            } else {
                (self.gain + self.step).min(1.0)
            };
            *sample = if self.gain < 1.0 {
                old * self.gain
            } else {
                old
            };
        }
    }

    /// Move the average toward `power`. A spike is counted as no more than the most that would
    /// not have been one, so that it hardly moves the average, while a real rise in level, such
    /// as a station starting, still lifts the average within a millisecond or so.
    fn follow(&mut self, power: f32) {
        if self.seen < self.warm_after {
            // Until the average is warm it is the mean of what has come: a fast start from
            // nothing, with no spike yet judged.
            self.seen += 1;
            self.average += (power - self.average) / self.seen as f32;
        } else {
            let power = power.min(self.power_ratio * self.average.max(LEAST_POWER));
            self.average += self.smoothing * (power - self.average);
        }
    }
}

#[cfg(test)]
mod tests;
