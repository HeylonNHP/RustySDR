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

/// The power of the channel's samples in dB below full scale, or `None` without any.
pub(super) fn power_db(channel: &[Complex32]) -> Option<f32> {
    (!channel.is_empty()).then(|| {
        let power = channel.iter().map(Complex32::norm_sqr).sum::<f32>() / channel.len() as f32;
        10.0 * power.max(1e-12).log10()
    })
}

/// How far below the threshold the level must fall before the gate starts to close.
const HYSTERESIS_DB: f32 = 2.0;
/// How long the level must stay below that before the gate closes, in seconds.
const HOLD_S: f32 = 0.05;
/// How long the audio takes to fade in or out, in seconds.
const FADE_S: f32 = 0.005;
/// How long the audio stays muted after the gate opens from fully shut. When a carrier appears
/// the demodulator and the filters after it give a loud click for a few milliseconds, which dies
/// away within about 25 ms; the fade-in that follows is the one above.
const ONSET_MUTE_S: f32 = 0.020;

#[derive(Debug, Clone)]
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
    /// Samples still to be muted after opening.
    muted_for: f32,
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
            muted_for: 0.0,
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
        let measured = power_db(channel);
        if measured.is_some() {
            self.level_db = measured;
        }
        let Some(threshold_db) = self.threshold_db else {
            return;
        };
        if let Some(level_db) = measured {
            if level_db >= threshold_db {
                if !self.open && self.gain <= 0.0 {
                    self.muted_for = ONSET_MUTE_S * self.audio_rate_hz;
                }
                self.open = true;
                self.below_for = 0.0;
            } else if level_db < threshold_db - HYSTERESIS_DB {
                self.below_for += audio.len() as f32;
                if self.below_for >= HOLD_S * self.audio_rate_hz {
                    self.open = false;
                }
            } else {
                // Close to the threshold again: the time below it starts over.
                self.below_for = 0.0;
            }
        }
        let target = if self.open { 1.0 } else { 0.0 };
        let step = 1.0 / (FADE_S * self.audio_rate_hz);
        for sample in audio {
            if self.muted_for > 0.0 {
                self.muted_for -= 1.0;
                *sample = 0.0;
                continue;
            }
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
mod tests;
