//! Audio output: plays the demodulator's audio on the sound device.
//!
//! [`Playback`] is what the sound device's callback runs. It only pops samples from the ring the
//! demodulation worker fills, applies the volume and copies them out. It never allocates, locks,
//! logs or waits, and it never panics: if the ring is empty it plays silence and counts an
//! underrun, which another thread reads through [`AudioControl`] and reports. See
//! `docs/AUDIO_PLAN.md` section 8.3.
//!
//! [`Playback`] has no dependency on the sound library, so its rules are tested without a device.
//! The device itself is in [`device`], behind the `audio_output` feature.

#[cfg(feature = "audio_output")]
pub mod device;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use messages::Volume;
use ringbuf::HeapCons;
use ringbuf::traits::{Consumer as _, Observer as _};

/// How much audio must be queued before playing starts, or starts again after running dry, in
/// seconds. The demodulator delivers audio in bursts, and without this cushion any delay in one
/// of them is heard as a gap.
pub const PREBUFFER_S: f32 = 0.06;

/// How long the volume takes to follow a change, in seconds. A step would click.
const GAIN_SMOOTHING_S: f32 = 0.01;

/// Shared between the callback and the threads that control and watch it.
#[derive(Debug, Default)]
struct Shared {
    volume_bits: AtomicU32,
    muted: AtomicBool,
    underruns: AtomicU64,
    frames_played: AtomicU64,
}

/// Changes the volume and mute of a [`Playback`], and reads what it has counted.
#[derive(Debug, Clone)]
pub struct AudioControl {
    shared: Arc<Shared>,
}

impl AudioControl {
    pub fn set_volume(&self, volume: Volume) {
        self.shared
            .volume_bits
            .store(volume.level().to_bits(), Ordering::Relaxed);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    /// Callbacks that found the ring short of audio since playback began. Starting up, before
    /// the first audio arrives, is not counted.
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Frames handed to the sound device, silent or not.
    pub fn frames_played(&self) -> u64 {
        self.shared.frames_played.load(Ordering::Relaxed)
    }
}

/// The sound device's side: turns the ring into frames.
pub struct Playback {
    ring: HeapCons<f32>,
    shared: Arc<Shared>,
    /// The gain now, moving toward the target.
    gain: f32,
    /// How far the gain moves toward the target on each frame.
    smoothing: f32,
    /// Whether any audio has been played yet.
    started: bool,
    /// Queued samples needed before playing.
    prebuffer: usize,
    /// Waiting for `prebuffer` samples: silence is played and not counted as an underrun.
    buffering: bool,
}

impl std::fmt::Debug for Playback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Playback")
            .field("gain", &self.gain)
            .field("started", &self.started)
            .finish_non_exhaustive()
    }
}

impl Playback {
    /// `rate_hz` is the rate of the ring and of the sound device. Playing waits until `prebuffer`
    /// samples are queued (see [`PREBUFFER_S`]).
    pub fn new(
        ring: HeapCons<f32>,
        rate_hz: u32,
        volume: Volume,
        muted: bool,
        prebuffer: usize,
    ) -> (Self, AudioControl) {
        let shared = Arc::new(Shared::default());
        let control = AudioControl {
            shared: Arc::clone(&shared),
        };
        control.set_volume(volume);
        control.set_muted(muted);
        let playback = Self {
            ring,
            gain: target_gain(volume.level(), muted),
            smoothing: 1.0 - (-1.0 / (GAIN_SMOOTHING_S * rate_hz as f32)).exp(),
            shared,
            started: false,
            prebuffer,
            buffering: true,
        };
        (playback, control)
    }

    /// Produce `frames` mono samples, calling `emit` once for each, in order. The device's
    /// callback copies each into every channel of a frame.
    pub fn fill_frames(&mut self, frames: usize, mut emit: impl FnMut(f32)) {
        let target = target_gain(
            f32::from_bits(self.shared.volume_bits.load(Ordering::Relaxed)),
            self.shared.muted.load(Ordering::Relaxed),
        );
        if self.buffering && self.ring.occupied_len() >= self.prebuffer {
            self.buffering = false;
        }
        let mut starved = false;
        for _ in 0..frames {
            let popped = if self.buffering {
                None
            } else {
                self.ring.try_pop()
            };
            let sample = match popped {
                Some(sample) => {
                    self.started = true;
                    sample
                },
                None => {
                    starved = !self.buffering;
                    0.0
                },
            };
            self.gain += (target - self.gain) * self.smoothing;
            // A bad sample must not reach the speakers: NaN or a spike would be a loud pop.
            // Limited after the volume, so audio above full scale (boosted treble) is clean
            // unless it is still too big at this volume.
            let sample = if sample.is_finite() {
                (sample * self.gain).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            emit(sample);
        }
        self.shared
            .frames_played
            .fetch_add(frames as u64, Ordering::Relaxed);
        if starved && self.started {
            self.shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
        if starved {
            // Wait for the cushion to refill rather than play the audio in scraps.
            self.buffering = true;
        }
    }
}

/// The gain for a volume: a square, so the control follows loudness more closely than a straight
/// line does. Muted is silence.
fn target_gain(volume: f32, muted: bool) -> f32 {
    if muted || !volume.is_finite() {
        0.0
    } else {
        volume.clamp(0.0, 1.0).powi(2)
    }
}

#[cfg(test)]
mod tests;
