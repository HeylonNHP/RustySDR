//! The worker's side of a recording: audio goes into a ring that the recorder thread reads.
//!
//! It runs on the demodulation thread, so it never blocks, allocates or touches a file. What does
//! not fit in the ring is dropped and counted. With "skip silence" it also decides which audio is
//! worth keeping: nothing while the squelch is shut, except a short lead-in before it opened and a
//! tail after it closed.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use ringbuf::HeapProd;
use ringbuf::traits::{Observer as _, Producer as _};

use super::Shared;

/// How much audio from before the squelch opened is kept, in milliseconds, so the first syllable
/// is not clipped. The squelch is only read once for each block.
const LEAD_IN_MS: u32 = 100;
/// How long after the squelch shuts the recording goes on, in milliseconds, on top of the zero
/// tail's delay, so that the end of a word is not cut.
const TAIL_MS: u32 = 300;

/// Feeds the recorder. Made by [`super::start`].
pub struct Tap {
    ring: HeapProd<f32>,
    shared: Arc<Shared>,
    rate_hz: u32,
    /// The last audio heard while the squelch was shut, as frames of left and right.
    lead_in: Vec<f32>,
    /// Where the next frame goes in `lead_in`, and whether it has gone round.
    lead_in_next: usize,
    lead_in_full: bool,
    /// Frames still to be kept after the squelch shut.
    tail_left: usize,
    /// Whether the audio is being kept.
    keeping: bool,
    /// A scratch for interleaving, to avoid allocating.
    frames: Vec<f32>,
}

impl std::fmt::Debug for Tap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tap")
            .field("rate_hz", &self.rate_hz)
            .field("keeping", &self.keeping)
            .finish_non_exhaustive()
    }
}

impl Tap {
    pub(super) fn new(ring: HeapProd<f32>, shared: Arc<Shared>, rate_hz: u32) -> Self {
        let lead_in_frames = (rate_hz * LEAD_IN_MS / 1_000) as usize;
        Self {
            ring,
            shared,
            rate_hz,
            lead_in: vec![0.0; lead_in_frames * 2],
            lead_in_next: 0,
            lead_in_full: false,
            tail_left: 0,
            keeping: true,
            // Room for a block of either worker size; it grows only if one is ever larger.
            frames: Vec::with_capacity(32_768),
        }
    }

    /// The audio rate this tap was made for.
    pub fn rate_hz(&self) -> u32 {
        self.rate_hz
    }

    /// Offer a block of audio. `right` is empty for a mono block, or as long as `left`.
    /// `squelch_open` is the squelch's state at the end of the block, and `delay` how many
    /// frames late the zero tail makes the audio.
    pub fn push(&mut self, left: &[f32], right: &[f32], squelch_open: bool, delay: usize) {
        if left.is_empty() {
            return;
        }
        let skip = self.shared.skip_silence.load(Ordering::Relaxed);
        if !skip || squelch_open {
            if !self.keeping {
                self.flush_lead_in();
            }
            self.keeping = true;
            self.tail_left = delay + (self.rate_hz * TAIL_MS / 1_000) as usize;
            self.send(left, right);
        } else if self.tail_left > 0 {
            let kept = self.tail_left.min(left.len());
            self.tail_left -= kept;
            self.send(&left[..kept], right.get(..kept).unwrap_or(&[]));
            if kept < left.len() {
                self.keeping = false;
                self.remember(&left[kept..], right.get(kept..).unwrap_or(&[]));
            }
        } else {
            self.keeping = false;
            self.remember(left, right);
        }
        self.shared
            .paused
            .store(skip && !self.keeping, Ordering::Relaxed);
    }

    fn send(&mut self, left: &[f32], right: &[f32]) {
        self.interleave(left, right);
        let fit = self.ring.vacant_len() / 2 * 2;
        let wanted = self.frames.len();
        let sent = fit.min(wanted);
        self.ring.push_slice(&self.frames[..sent]);
        if sent < wanted {
            self.shared
                .dropped_frames
                .fetch_add(((wanted - sent) / 2) as u64, Ordering::Relaxed);
        }
    }

    fn interleave(&mut self, left: &[f32], right: &[f32]) {
        self.frames.clear();
        self.frames.extend(
            left.iter()
                .enumerate()
                .flat_map(|(n, &l)| [l, right.get(n).copied().unwrap_or(l)]),
        );
    }

    /// Keep the newest frames of a block heard while the squelch was shut.
    fn remember(&mut self, left: &[f32], right: &[f32]) {
        let capacity = self.lead_in.len() / 2;
        if capacity == 0 {
            return;
        }
        for (n, &l) in left.iter().enumerate() {
            let r = right.get(n).copied().unwrap_or(l);
            self.lead_in[self.lead_in_next * 2] = l;
            self.lead_in[self.lead_in_next * 2 + 1] = r;
            self.lead_in_next += 1;
            if self.lead_in_next == capacity {
                self.lead_in_next = 0;
                self.lead_in_full = true;
            }
        }
    }

    /// Send what was remembered, oldest first.
    fn flush_lead_in(&mut self) {
        let (older, newer) = if self.lead_in_full {
            let split = self.lead_in_next * 2;
            (&self.lead_in[split..], &self.lead_in[..split])
        } else {
            (&self.lead_in[..self.lead_in_next * 2], &self.lead_in[..0])
        };
        for part in [older, newer] {
            let fit = self.ring.vacant_len() / 2 * 2;
            let sent = fit.min(part.len());
            self.ring.push_slice(&part[..sent]);
            if sent < part.len() {
                self.shared
                    .dropped_frames
                    .fetch_add(((part.len() - sent) / 2) as u64, Ordering::Relaxed);
            }
        }
        self.lead_in_next = 0;
        self.lead_in_full = false;
    }
}
