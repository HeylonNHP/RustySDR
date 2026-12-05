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
mod tests {
    use super::*;

    const BLOCK: usize = 1_000;

    fn rate() -> SampleRate {
        // A thousand samples a millisecond, to keep the sums plain.
        SampleRate::from_hz(1_000_000).expect("rate")
    }

    fn delay(ms: u32) -> CaptureDelay {
        CaptureDelay::from_ms(ms).expect("delay")
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A pace and a queue, supplied with a block a millisecond while `supplied`.
    struct Line {
        pace: Pace,
        start: Instant,
        at: u64,
        queued: usize,
        out: usize,
        dry: usize,
    }

    impl Line {
        fn new(delay_ms: u32) -> Self {
            Self {
                pace: Pace::new(rate(), BLOCK, delay(delay_ms)),
                start: Instant::now(),
                at: 0,
                queued: 0,
                out: 0,
                dry: 0,
            }
        }

        fn run(&mut self, milliseconds: u64, supplied: usize) {
            for _ in 0..milliseconds {
                self.at += 1;
                self.queued += supplied;
                let due = self.pace.due(self.start + ms(self.at), self.queued);
                self.queued -= due.blocks * BLOCK;
                self.out += due.blocks * BLOCK;
                self.dry += usize::from(due.ran_dry);
            }
        }
    }

    #[test]
    fn nothing_leaves_until_the_delay_is_full_and_then_at_the_radios_rate() {
        let mut line = Line::new(100);
        line.run(99, BLOCK);
        assert_eq!(line.out, 0);
        line.run(1, BLOCK);
        line.run(10_000, BLOCK);
        // One a millisecond, to within a block.
        assert!(line.out.abs_diff(10_000 * BLOCK) <= BLOCK, "{}", line.out);
        assert!(line.queued.abs_diff(100 * BLOCK) <= 2 * BLOCK);
        assert_eq!(line.dry, 0);
    }

    #[test]
    fn a_gap_shorter_than_the_delay_is_not_felt_and_a_longer_one_refills() {
        let mut line = Line::new(100);
        line.run(500, BLOCK);
        let before = line.out;
        line.run(80, 0);
        assert!(line.out - before >= 79 * BLOCK, "it kept coming out");
        assert_eq!(line.dry, 0);
        // The missing supply arrives, then a gap longer than what is left.
        line.queued += 80 * BLOCK;
        line.run(100, BLOCK);
        line.run(200, 0);
        assert_eq!(line.dry, 1);
        let dry = line.out;
        line.run(90, BLOCK);
        assert_eq!(line.out, dry, "nothing until it is full again");
        line.run(30, BLOCK);
        assert!(line.out > dry);
    }

    #[test]
    fn a_radio_clock_that_runs_fast_or_slow_does_not_move_the_delay_away() {
        // 500 parts in a million, far more than a radio's crystal: a sample more or less
        // every other millisecond.
        for odd in [BLOCK + 1, BLOCK - 1] {
            let mut line = Line::new(100);
            for _ in 0..500_000 {
                line.run(1, odd);
                line.run(1, BLOCK);
            }
            assert_eq!(line.dry, 0);
            assert!(
                line.queued.abs_diff(100 * BLOCK) < 8 * BLOCK,
                "{odd} left {}",
                line.queued
            );
        }
    }

    #[test]
    fn what_a_late_pacer_owes_is_made_up_soon_and_not_all_at_once() {
        let mut line = Line::new(100);
        line.run(200, BLOCK);
        // The pacer sleeps 50 ms while supply goes on.
        line.at += 50;
        line.queued += 50 * BLOCK;
        let due = line.pace.due(line.start + ms(line.at), line.queued);
        assert_eq!(due.blocks, BURST_BLOCKS);
        line.queued -= due.blocks * BLOCK;
        line.out += due.blocks * BLOCK;
        let before = line.out;
        line.run(20, BLOCK);
        assert!(line.out - before <= 30 * BLOCK, "{}", line.out - before);
        line.run(200, BLOCK);
        assert!(
            line.queued.abs_diff(100 * BLOCK) <= 2 * BLOCK,
            "{} still waiting",
            line.queued
        );
        assert_eq!(line.dry, 0);
    }

    #[test]
    fn a_pacer_that_wakes_only_now_and_then_keeps_up() {
        let mut line = Line::new(100);
        line.run(100, BLOCK);
        // Every 2 ms, which with 3 blocks at once is within bounds, for a while.
        for _ in 0..5_000 {
            line.at += 1;
            line.queued += 2 * BLOCK;
            line.at += 1;
            let due = line.pace.due(line.start + ms(line.at), line.queued);
            line.queued -= due.blocks * BLOCK;
            assert!(!due.ran_dry);
        }
        assert!(
            line.queued.abs_diff(100 * BLOCK) <= 4 * BLOCK,
            "{}",
            line.queued
        );
    }

    #[test]
    fn a_flush_throws_away_what_waits_and_a_full_ring_counts_what_it_loses() {
        let (mut fanout, control) = Fanout::create();
        let mut reader = control.add_consumer().expect("consumer");
        fanout.copy_block(&[]);
        let (mut input, mut pacer) = parts(fanout, rate(), delay(100)).expect("delay");
        let block = block_samples(rate());
        let mut out = vec![Complex32::default(); block];
        let old = vec![Complex32::new(1.0, 0.0); block];
        let new = vec![Complex32::new(2.0, 0.0); block];
        let start = Instant::now();
        // 100 ms is 100,000 samples: seven blocks of 16,000.
        for _ in 0..7 {
            input.push(&old);
        }
        pacer.step(start);
        pacer.shared.flush.store(true, Ordering::Relaxed);
        pacer.step(start + ms(20));
        assert_eq!(pacer.ring.occupied_len(), 0);
        assert_eq!(reader.read(&mut out), 0, "nothing old got out");

        for _ in 0..7 {
            input.push(&new);
        }
        pacer.step(start + ms(30));
        pacer.step(start + ms(47));
        assert_eq!(reader.read(&mut out), block);
        assert_eq!(out, new);

        assert_eq!(input.shared.lost.load(Ordering::Relaxed), 0);
        for _ in 0..100 {
            // A million samples a second: far more than the delay and its spare room.
            input.push(&new);
        }
        assert!(input.shared.lost.load(Ordering::Relaxed) > 0);
    }
}
