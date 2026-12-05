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
mod tests {
    use ringbuf::traits::{Producer as _, Split};
    use ringbuf::{HeapProd, HeapRb};

    use super::*;

    const RATE: u32 = 48_000;

    fn volume(level: f32) -> Volume {
        Volume::new(level).expect("volume")
    }

    fn playback(level: f32, muted: bool) -> (HeapProd<f32>, Playback, AudioControl) {
        let (producer, consumer) = HeapRb::<f32>::new(10_000).split();
        let (playback, control) = Playback::new(consumer, RATE, volume(level), muted, 0);
        (producer, playback, control)
    }

    fn pull(playback: &mut Playback, frames: usize) -> Vec<f32> {
        let mut out = Vec::new();
        playback.fill_frames(frames, |sample| out.push(sample));
        out
    }

    #[test]
    fn samples_come_out_in_order_at_full_volume() {
        let (mut producer, mut playback, control) = playback(1.0, false);
        producer.push_slice(&[0.1, 0.2, 0.3, 0.4]);
        let out = pull(&mut playback, 4);
        for (got, want) in out.iter().zip([0.1, 0.2, 0.3, 0.4]) {
            assert!((got - want).abs() < 1e-6, "{out:?}");
        }
        assert_eq!(control.frames_played(), 4);
        assert_eq!(control.underruns(), 0);
    }

    #[test]
    fn an_empty_ring_plays_silence_and_counts_one_underrun_per_callback() {
        let (mut producer, mut playback, control) = playback(1.0, false);
        // Before the first audio arrives, silence is not an underrun.
        assert_eq!(pull(&mut playback, 100), vec![0.0; 100]);
        assert_eq!(control.underruns(), 0);

        producer.push_slice(&[0.5; 10]);
        let out = pull(&mut playback, 50);
        assert_eq!(out.len(), 50);
        assert!(out[..10].iter().all(|s| *s > 0.4));
        assert!(out[10..].iter().all(|s| s.abs() < 1e-6));
        assert_eq!(control.underruns(), 1);
        pull(&mut playback, 50);
        assert_eq!(control.underruns(), 2);
        // A callback that is fully served adds none.
        producer.push_slice(&[0.5; 50]);
        pull(&mut playback, 50);
        assert_eq!(control.underruns(), 2);
    }

    #[test]
    fn volume_is_a_square_and_follows_without_a_step() {
        let (mut producer, mut playback, control) = playback(1.0, false);
        producer.push_slice(&vec![1.0; 5_000]);
        pull(&mut playback, 100);
        control.set_volume(volume(0.5));
        let out = pull(&mut playback, 4_000);
        // Settles at 0.5 squared.
        assert!((out[3_999] - 0.25).abs() < 0.001, "{}", out[3_999]);
        // Smoothly: no step bigger than a small fraction of the change.
        let biggest = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(biggest < 0.005, "step of {biggest}");
    }

    #[test]
    fn the_limit_is_after_the_volume() {
        let (mut producer, mut playback, _control) = playback(0.5, false);
        producer.push_slice(&[2.0, -2.0, 7.0, -7.0]);
        // 0.5 squared is a quarter.
        assert_eq!(pull(&mut playback, 4), [0.5, -0.5, 1.0, -1.0]);
    }

    #[test]
    fn mute_fades_to_silence_and_back() {
        let (mut producer, mut playback, control) = playback(1.0, false);
        producer.push_slice(&vec![1.0; 9_000]);
        control.set_muted(true);
        let out = pull(&mut playback, 4_000);
        assert!(
            out[0] > 0.9,
            "the first sample is still near full: {}",
            out[0]
        );
        assert!(out[3_999].abs() < 0.001, "muted: {}", out[3_999]);
        control.set_muted(false);
        let out = pull(&mut playback, 4_000);
        assert!(out[3_999] > 0.99, "unmuted: {}", out[3_999]);
        assert_eq!(control.underruns(), 0);
    }

    #[test]
    fn starting_muted_or_at_a_volume_does_not_fade_in_from_nothing() {
        let (mut producer, mut playback, _control) = playback(0.5, false);
        producer.push_slice(&[1.0; 10]);
        let out = pull(&mut playback, 10);
        assert!((out[0] - 0.25).abs() < 1e-3, "{}", out[0]);
        let (mut producer, mut playback, _control) = self::playback(1.0, true);
        producer.push_slice(&[1.0; 10]);
        assert!(pull(&mut playback, 10).iter().all(|s| s.abs() < 1e-6));
    }

    #[test]
    fn bad_samples_are_silenced_or_limited() {
        let (mut producer, mut playback, _control) = playback(1.0, false);
        producer.push_slice(&[f32::NAN, f32::INFINITY, 7.0, -7.0, 0.5]);
        let out = pull(&mut playback, 5);
        assert!(out[0].abs() < 1e-6 && out[1].abs() < 1e-6);
        assert!((out[2] - 1.0).abs() < 1e-6 && (out[3] + 1.0).abs() < 1e-6);
        assert!((out[4] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn it_waits_for_the_cushion_to_fill_and_again_after_running_dry() {
        let (mut producer, consumer) = HeapRb::<f32>::new(10_000).split();
        let (mut playback, control) = Playback::new(consumer, RATE, volume(1.0), false, 1_000);
        // Not enough queued yet: silence, and not an underrun.
        producer.push_slice(&vec![0.5; 600]);
        assert!(pull(&mut playback, 300).iter().all(|s| s.abs() < 1e-6));
        assert_eq!(control.underruns(), 0);
        // Enough: it plays, from the start of the queue.
        producer.push_slice(&vec![0.5; 600]);
        let out = pull(&mut playback, 100);
        assert!(out.iter().all(|s| *s > 0.4));
        // Run dry: one underrun, then silence while the cushion refills, with no more counted.
        pull(&mut playback, 2_000);
        assert_eq!(control.underruns(), 1);
        producer.push_slice(&vec![0.5; 500]);
        assert!(pull(&mut playback, 100).iter().all(|s| s.abs() < 1e-6));
        assert_eq!(control.underruns(), 1);
        producer.push_slice(&vec![0.5; 600]);
        assert!(pull(&mut playback, 100).iter().all(|s| *s > 0.4));
    }
}
