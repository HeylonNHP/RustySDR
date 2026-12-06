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
