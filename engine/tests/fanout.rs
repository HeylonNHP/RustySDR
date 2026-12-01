//! Tests of the fan-out of the sample stream.
//!
//! The synthetic source needs no radio, so these run in CI.

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use engine::device::{BLOCK_SAMPLES, synthetic};
use engine::fanout::{Consumer, Fanout, FanoutControl, RING_CAPACITY_SAMPLES};
use messages::{Frequency, SampleRate};
use num_complex::Complex32;

const RATE: u32 = 2_048_000;

/// How long the threaded tests wait for the stream to do something.
const WAIT: Duration = Duration::from_secs(5);

/// How long a consumer must be silent for the test to call it quiet.
///
/// A block is 16 ms of signal at this rate, so this covers several blocks.
const QUIET: Duration = Duration::from_millis(100);

/// The capture side moves to the capture thread and the control side stays
/// where it is, so the capture side has to be `Send` and the control side has
/// to be `Send + Sync` for another thread to drive it.
const fn assert_send<T: Send>() {}
const fn assert_send_sync<T: Send + Sync>() {}

const _: () = assert_send::<Fanout>();
const _: () = assert_send::<Consumer>();
const _: () = assert_send_sync::<FanoutControl>();

fn hz(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("non-zero frequency")
}

fn rate() -> SampleRate {
    SampleRate::from_hz(RATE).expect("non-zero rate")
}

/// A block of samples that is easy to recognise.
fn block() -> Vec<Complex32> {
    vec![Complex32::new(1.0, 2.0); BLOCK_SAMPLES]
}

/// Read samples until some arrive, or give up.
fn read_within(consumer: &mut Consumer, out: &mut [Complex32]) -> usize {
    let deadline = Instant::now() + WAIT;
    loop {
        let read = consumer.read(out);
        if read > 0 {
            return read;
        }
        assert!(
            Instant::now() < deadline,
            "no samples arrived within {WAIT:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Drain everything a consumer has, then wait for it to stay quiet.
///
/// A removed consumer may still get the block the capture thread was copying
/// when the removal was applied, so the test waits for the stream to go quiet
/// rather than assuming it is quiet the moment the removal is sent.
fn drain_until_quiet(consumer: &mut Consumer, out: &mut [Complex32]) {
    let deadline = Instant::now() + WAIT;
    let mut last_data = Instant::now();
    loop {
        while consumer.read(out) > 0 {
            last_data = Instant::now();
        }
        if last_data.elapsed() >= QUIET {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the consumer was still receiving samples after {WAIT:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A consumer that never reads fills its ring and starts losing blocks; the
/// consumer that keeps up is unaffected.
#[test]
fn a_stalled_consumer_does_not_affect_another() {
    let (mut fanout, control) = Fanout::create();
    let mut fast = control.add_consumer().expect("consumer");
    let slow = control.add_consumer().expect("consumer");

    let block = block();
    let mut out = vec![Complex32::default(); BLOCK_SAMPLES];
    let blocks = RING_CAPACITY_SAMPLES / BLOCK_SAMPLES + 2;

    for _ in 0..blocks {
        fanout.copy_block(&block);
        // The fast consumer reads every block, so its ring never fills.
        assert_eq!(fast.read(&mut out), BLOCK_SAMPLES);
        assert_eq!(fast.queued(), 0, "the fast consumer's ring should be empty");
    }

    assert_eq!(fast.samples_lost(), 0, "the fast consumer lost samples");
    assert_eq!(
        slow.samples_lost(),
        2 * BLOCK_SAMPLES as u64,
        "the stalled consumer should have lost the two blocks its ring could not hold"
    );
    assert_eq!(control.total_samples_lost(), slow.samples_lost());
    assert_eq!(
        slow.queued(),
        RING_CAPACITY_SAMPLES,
        "the stalled consumer should still be holding the blocks its ring could hold"
    );
}

/// A consumer added by message starts receiving at the next block, and a
/// consumer removed by message stops receiving at the next block.
#[test]
fn a_consumer_can_be_added_and_removed_between_blocks() {
    let (mut fanout, control) = Fanout::create();
    let mut consumer = control.add_consumer().expect("consumer");
    let block = block();
    let mut out = vec![Complex32::default(); BLOCK_SAMPLES];

    // The capture side applies the add at the start of the next block, so the
    // consumer receives that block in full.
    fanout.copy_block(&block);
    assert_eq!(consumer.read(&mut out), BLOCK_SAMPLES);

    // Empty the ring, then remove the consumer.
    control.remove_consumer(consumer.id()).expect("remove");
    fanout.copy_block(&block);
    assert_eq!(
        consumer.read(&mut out),
        0,
        "a removed consumer received data"
    );
    assert_eq!(consumer.samples_lost(), 0);
}

/// The same add and remove, but while a real stream is flowing on its own
/// thread.
#[test]
fn a_consumer_can_be_added_and_removed_while_samples_flow() {
    let station = synthetic::Station {
        frequency: hz(100_000_000),
        tone_hz: 1_000.0,
        deviation_hz: 75_000.0,
    };
    let open = synthetic::open(station, hz(100_000_000), rate(), true);
    let stop = open.stream.stop_handle();

    let (fanout, control) = Fanout::create();
    let capture = std::thread::spawn(move || {
        let mut open = open;
        let mut fanout = fanout;
        open.stream.run(&mut |block: &[Complex32]| {
            fanout.copy_block(block);
            ControlFlow::Continue(())
        })
    });

    // A consumer added now receives the blocks that follow.
    let mut consumer = control.add_consumer().expect("consumer");
    let mut out = vec![Complex32::default(); BLOCK_SAMPLES];
    assert!(read_within(&mut consumer, &mut out) > 0);

    // A removed consumer stops receiving: its ring drains and stays empty
    // while the stream keeps running.
    control.remove_consumer(consumer.id()).expect("remove");
    drain_until_quiet(&mut consumer, &mut out);
    assert_eq!(
        consumer.read(&mut out),
        0,
        "a removed consumer received data after it was removed"
    );

    stop.stop();
    capture.join().expect("join").expect("stream");
}
