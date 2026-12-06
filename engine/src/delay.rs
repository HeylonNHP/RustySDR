//! An optional delay between the radio and everything that reads it (answers CU to CX), so that
//! a gap in supply shorter than the delay is not heard or seen.
//!
//! The capture thread puts blocks in a ring and never waits. A pacer thread lets them out into
//! the fan-out at the radio's sample rate by the computer's clock, once the delay has filled.
//! Letting them out as they arrived would leave the ring empty and protect nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use messages::{CaptureDelay, SampleRate};
use num_complex::Complex32;
use ringbuf::traits::{Consumer as _, Observer as _, Producer as _, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use thiserror::Error;

use crate::device::{BLOCK_SAMPLES, block_samples};
use crate::fanout::Fanout;

/// How often the pacer looks at the clock.
const TICK: Duration = Duration::from_millis(4);

/// The radio's clock is not the computer's, so the rate is nudged to hold the fill at the
/// delay: by this share of how far off it is, and never by more than a tenth of a percent,
/// which the sound's own buffer takes up without being heard.
const NUDGE: f64 = 0.01;
const NUDGE_MOST: f64 = 0.001;

/// What a late pacer owes is made up no faster than this many times the radio's rate, and no
/// more than this many blocks at once, so that the demodulator can keep up and the fan-out does
/// not overflow.
const CATCH_UP: f64 = 1.5;
const BURST_BLOCKS: usize = 3;

#[derive(Debug, Error)]
pub enum DelayError {
    #[error("not enough memory for a delay of {samples} samples")]
    Memory { samples: usize },
    #[error("could not start the delay thread")]
    Thread(#[source] std::io::Error),
}

/// When to let blocks out.
#[derive(Debug)]
struct Pace {
    rate_hz: f64,
    block: usize,
    /// The samples that make up the delay.
    target: usize,
    /// `None` while filling.
    playing: Option<Playing>,
}

#[derive(Debug, Clone, Copy)]
struct Playing {
    /// When last looked.
    at: Instant,
    /// Samples the clock says should have left and have not.
    owed: f64,
    /// Samples that may leave now, which limits how fast what is owed is made up.
    allowed: f64,
}

/// What is to be done now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Due {
    blocks: usize,
    /// There was less than was owed: the delay has to fill again.
    ran_dry: bool,
}

impl Pace {
    fn new(rate: SampleRate, block: usize, delay: CaptureDelay) -> Self {
        let delayed = u64::from(rate.hz()) * u64::from(delay.ms()) / 1_000;
        Self {
            rate_hz: f64::from(rate.hz()),
            block,
            target: usize::try_from(delayed)
                .unwrap_or(usize::MAX)
                .max(2 * block),
            playing: None,
        }
    }

    /// Fill the whole delay again before letting anything out.
    fn refill(&mut self) {
        self.playing = None;
    }

    /// `queued` is the samples waiting.
    fn due(&mut self, now: Instant, queued: usize) -> Due {
        let Some(last) = self.playing else {
            if queued >= self.target {
                self.playing = Some(Playing {
                    at: now,
                    owed: 0.0,
                    allowed: 0.0,
                });
            }
            return Due::default();
        };
        let elapsed = now.saturating_duration_since(last.at).as_secs_f64();
        let off = (queued as f64 - self.target as f64) / self.target as f64;
        let rate = self.rate_hz * (1.0 + (off * NUDGE).clamp(-NUDGE_MOST, NUDGE_MOST));
        let owed = (last.owed + rate * elapsed).min(self.target as f64);
        let allowed =
            (last.allowed + CATCH_UP * rate * elapsed).min((BURST_BLOCKS * self.block) as f64);
        let wanted = owed.min(allowed) as usize / self.block;
        let blocks = wanted.min(queued / self.block);
        let ran_dry = blocks < wanted;
        let sent = (blocks * self.block) as f64;
        self.playing = (!ran_dry).then_some(Playing {
            at: now,
            owed: owed - sent,
            allowed: allowed - sent,
        });
        Due { blocks, ran_dry }
    }
}

/// What the three threads share.
#[derive(Debug, Default)]
struct Shared {
    stop: AtomicBool,
    flush: AtomicBool,
    lost: AtomicU64,
    refills: AtomicU64,
}

/// The capture thread's end.
pub struct DelayInput {
    ring: HeapProd<Complex32>,
    shared: Arc<Shared>,
}

impl DelayInput {
    /// Take a block, or lose all of it if there is no room. Never waits or allocates.
    pub fn push(&mut self, block: &[Complex32]) {
        if self.ring.vacant_len() >= block.len() {
            self.ring.push_slice(block);
        } else {
            self.shared
                .lost
                .fetch_add(block.len() as u64, Ordering::Relaxed);
        }
    }
}

impl std::fmt::Debug for DelayInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DelayInput").finish_non_exhaustive()
    }
}

/// The pacer thread's work.
struct Pacer {
    ring: HeapCons<Complex32>,
    pace: Pace,
    /// One block, used again and again.
    block: Vec<Complex32>,
    fanout: Fanout,
    shared: Arc<Shared>,
}

impl Pacer {
    fn step(&mut self, now: Instant) {
        if self.shared.flush.swap(false, Ordering::Relaxed) {
            self.ring.clear();
            self.pace.refill();
        }
        let due = self.pace.due(now, self.ring.occupied_len());
        for _ in 0..due.blocks {
            self.ring.pop_slice(&mut self.block);
            self.fanout.copy_block(&self.block);
        }
        if due.ran_dry {
            let refills = self.shared.refills.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::info!(
                event = "delay_ran_dry",
                refills,
                "the delay emptied; filling it again",
            );
        }
    }
}

/// The running delay. Its thread ends when this is dropped.
#[derive(Debug)]
pub struct Delay {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Delay {
    /// Throw away what is waiting and fill again, because it is no longer wanted: the radio's
    /// centre has moved.
    pub fn flush(&self) {
        self.shared.flush.store(true, Ordering::Relaxed);
    }

    /// Samples there was no room for.
    pub fn samples_lost(&self) -> u64 {
        self.shared.lost.load(Ordering::Relaxed)
    }

    /// Times the delay emptied and had to fill again.
    pub fn refills(&self) -> u64 {
        self.shared.refills.load(Ordering::Relaxed)
    }
}

impl Drop for Delay {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!(event = "delay_thread_panicked", "the delay thread panicked");
        }
    }
}

/// The two ends, with all their memory allocated.
fn parts(
    fanout: Fanout,
    rate: SampleRate,
    delay: CaptureDelay,
) -> Result<(DelayInput, Pacer), DelayError> {
    let block = block_samples(rate);
    let pace = Pace::new(rate, block, delay);
    // Room beyond the delay for supply that comes in bursts, and for what piles up while this
    // computer stalls: a quarter of the delay or half a second, and a few blocks.
    let spare = (pace.target / 4).max(rate.hz() as usize / 2);
    let samples = pace.target + spare + 4 * BLOCK_SAMPLES;
    let (producer, consumer) = HeapRb::try_new(samples)
        .map_err(|_| DelayError::Memory { samples })?
        .split();
    let shared = Arc::new(Shared::default());
    Ok((
        DelayInput {
            ring: producer,
            shared: Arc::clone(&shared),
        },
        Pacer {
            ring: consumer,
            pace,
            block: vec![Complex32::default(); block],
            fanout,
            shared,
        },
    ))
}

/// Delay what goes into `fanout`, which the new thread takes over.
///
/// # Errors
///
/// Returns a [`DelayError`] if there is not the memory, or the thread cannot start.
pub fn start(
    fanout: Fanout,
    rate: SampleRate,
    delay: CaptureDelay,
) -> Result<(DelayInput, Delay), DelayError> {
    let (input, mut pacer) = parts(fanout, rate, delay)?;
    let shared = Arc::clone(&pacer.shared);
    let span = tracing::Span::current();
    let thread = std::thread::Builder::new()
        .name("delay".into())
        .spawn(move || {
            let _entered = span.enter();
            while !pacer.shared.stop.load(Ordering::Relaxed) {
                pacer.step(Instant::now());
                std::thread::sleep(TICK);
            }
        })
        .map_err(DelayError::Thread)?;
    Ok((
        input,
        Delay {
            shared,
            thread: Some(thread),
        },
    ))
}

#[cfg(test)]
mod tests;
