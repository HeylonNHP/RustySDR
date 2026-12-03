//! Squelch: mutes the audio while the channel holds no signal, so an empty channel is silent
//! instead of full-scale noise.
//!
//! The level is the power of the channel-filtered samples, measured a block at a time, in
//! decibels relative to full scale (a complex tone of amplitude 1 is 0 dB). The gate opens above
//! the threshold, and closes again only once the level has been a little below it for a short
//! time, so a signal hovering at the threshold does not chatter. The audio fades in and out over
//! a few milliseconds, so opening and closing do not click.

use messages::Squelch;
use num_complex::Complex32;

/// How far below the threshold the level must fall before the gate starts to close.
const HYSTERESIS_DB: f32 = 2.0;
/// How long the level must stay below that before the gate closes, in seconds.
const HOLD_S: f32 = 0.05;
/// How long the audio takes to fade in or out, in seconds.
const FADE_S: f32 = 0.005;

#[derive(Debug)]
pub struct SquelchGate {
    threshold_db: Option<f32>,
    audio_rate_hz: f32,
    open: bool,
    /// The channel's level at the last block, whether or not the squelch is on.
    level_db: Option<f32>,
    /// Samples the level has been below the closing level.
    below_for: f32,
    /// The gain applied now: 0.0 muted, 1.0 passing.
    gain: f32,
}

impl SquelchGate {
    pub fn new(audio_rate_hz: u32) -> Self {
        Self {
            threshold_db: None,
            audio_rate_hz: audio_rate_hz as f32,
            open: true,
            level_db: None,
            below_for: 0.0,
            gain: 1.0,
        }
    }

    /// Set the threshold, or `None` for off. Off passes everything.
    pub fn set(&mut self, squelch: Option<Squelch>) {
        self.threshold_db = squelch.map(Squelch::db);
        if self.threshold_db.is_none() {
            self.open = true;
            self.gain = 1.0;
        }
    }

    /// Whether the gate is open (passing audio), for display.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The channel's power at the last block with samples, in dB below full scale. It is the
    /// number the threshold is compared with.
    pub fn level_db(&self) -> Option<f32> {
        self.level_db
    }

    /// Update the gate from the channel's samples and apply it to the audio made from them.
    pub fn process(&mut self, channel: &[Complex32], audio: &mut [f32]) {
        // Measured whether or not the squelch is on, so it can be set from what is seen.
        let measured = (!channel.is_empty()).then(|| {
            let power = channel.iter().map(Complex32::norm_sqr).sum::<f32>() / channel.len() as f32;
            10.0 * power.max(1e-12).log10()
        });
        if measured.is_some() {
            self.level_db = measured;
        }
        let Some(threshold_db) = self.threshold_db else {
            return;
        };
        if let Some(level_db) = measured {
            if level_db >= threshold_db {
                self.open = true;
                self.below_for = 0.0;
            } else if level_db < threshold_db - HYSTERESIS_DB {
                self.below_for += audio.len() as f32;
                if self.below_for >= HOLD_S * self.audio_rate_hz {
                    self.open = false;
                }
            }
        }
        let target = if self.open { 1.0 } else { 0.0 };
        let step = 1.0 / (FADE_S * self.audio_rate_hz);
        for sample in audio {
            if self.gain < target {
                self.gain = (self.gain + step).min(target);
            } else if self.gain > target {
                self.gain = (self.gain - step).max(target);
            }
            *sample *= self.gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn is_one(sample: f32) -> bool {
        (sample - 1.0).abs() < 1e-6
    }

    fn level(db: f32) -> Vec<Complex32> {
        vec![Complex32::new(10.0_f32.powf(db / 20.0), 0.0); 1_000]
    }

    fn gate(threshold_db: f32) -> SquelchGate {
        let mut gate = SquelchGate::new(RATE);
        gate.set(Squelch::from_db(threshold_db));
        gate
    }

    /// One block of constant audio through the gate.
    fn run(gate: &mut SquelchGate, channel_db: f32, samples: usize) -> Vec<f32> {
        let mut audio = vec![1.0_f32; samples];
        gate.process(&level(channel_db), &mut audio);
        audio
    }

    #[test]
    fn off_passes_everything() {
        let mut gate = SquelchGate::new(RATE);
        assert!(run(&mut gate, -100.0, 480).iter().all(|s| is_one(*s)));
    }

    #[test]
    fn a_signal_above_the_threshold_passes_and_one_below_is_muted() {
        let mut gate = gate(-50.0);
        assert!(run(&mut gate, -40.0, 4_800).iter().all(|s| is_one(*s)));
        // Below for longer than the hold time: closes, and settles to silence.
        let muted = run(&mut gate, -70.0, 9_600);
        assert!(!gate.is_open());
        assert!(muted[9_000..].iter().all(|s| s.abs() < 1e-6));
    }

    #[test]
    fn it_starts_open_so_the_first_audio_is_not_lost_then_closes_on_an_empty_channel() {
        let mut gate = gate(-50.0);
        assert!(gate.is_open());
        run(&mut gate, -80.0, 9_600);
        assert!(!gate.is_open());
    }

    #[test]
    fn a_short_dip_is_ridden_out_by_the_hold_time() {
        let mut gate = gate(-50.0);
        // 10 ms below, shorter than the 50 ms hold.
        let audio = run(&mut gate, -70.0, 480);
        assert!(gate.is_open());
        assert!(audio.iter().all(|s| is_one(*s)));
    }

    #[test]
    fn a_level_within_the_hysteresis_band_does_not_close_it() {
        let mut gate = gate(-50.0);
        // 1 dB under the threshold, for a long time.
        run(&mut gate, -51.0, 48_000);
        assert!(gate.is_open());
    }

    #[test]
    fn opening_and_closing_fade_over_a_few_milliseconds_not_a_step() {
        let mut gate = gate(-50.0);
        run(&mut gate, -80.0, 9_600);
        let audio = run(&mut gate, -30.0, 480);
        assert!(gate.is_open());
        assert!(audio[0] < 0.1, "starts near silence: {}", audio[0]);
        assert!(audio[241] > 0.99, "fully open after 5 ms: {}", audio[241]);
        // Smooth: no step larger than the fade slope.
        let biggest = audio
            .windows(2)
            .map(|w| w[1] - w[0])
            .fold(0.0_f32, f32::max);
        assert!(biggest < 0.01, "step of {biggest}");
    }

    #[test]
    fn turning_it_off_reopens_at_once() {
        let mut gate = gate(-50.0);
        run(&mut gate, -80.0, 9_600);
        assert!(!gate.is_open());
        gate.set(None);
        assert!(gate.is_open());
    }

    #[test]
    fn the_level_is_measured_with_the_squelch_off_and_kept_over_an_empty_block() {
        let mut gate = SquelchGate::new(RATE);
        assert_eq!(gate.level_db(), None);
        run(&mut gate, -33.0, 480);
        let seen = gate.level_db().expect("a level");
        assert!((seen + 33.0).abs() < 0.01, "{seen}");
        gate.process(&[], &mut []);
        assert_eq!(gate.level_db(), Some(seen));
    }
}
