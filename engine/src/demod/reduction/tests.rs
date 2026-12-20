use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;

/// A reducer that records whether it was told to rest.
#[derive(Debug)]
struct Spy {
    resting: Arc<AtomicBool>,
    changes: Arc<AtomicUsize>,
}

impl Denoiser for Spy {
    fn process(&mut self, _: &mut [f32]) {}

    fn latency(&self) -> usize {
        10
    }

    fn set_most_db(&mut self, _: f32) {}

    fn set_resting(&mut self, resting: bool) {
        self.resting.store(resting, Ordering::Relaxed);
        self.changes.fetch_add(1, Ordering::Relaxed);
    }
}

const RATE: f64 = 48_000.0;

fn spied() -> (Reduction, Arc<AtomicBool>, Arc<AtomicUsize>) {
    let resting = Arc::new(AtomicBool::new(false));
    let changes = Arc::new(AtomicUsize::new(0));
    let mut reduction =
        Reduction::new(RATE, NoiseReduction::DEFAULT, ModelFolder::none()).expect("reduction");
    reduction.reducer = Box::new(Spy {
        resting: Arc::clone(&resting),
        changes: Arc::clone(&changes),
    });
    (reduction, resting, changes)
}

/// A block of a constant level, in decibels.
fn block(level_db: f32, len: usize) -> Vec<Complex32> {
    let amplitude = 10.0_f32.powf(level_db / 20.0);
    vec![Complex32::new(amplitude, 0.0); len]
}

const HALF_SECOND: usize = 24_000;

#[test]
fn it_rests_after_half_a_second_below_the_squelch_and_not_before() {
    let (mut reduction, resting, _) = spied();
    for _ in 0..4 {
        reduction.observe(&block(-60.0, 5_000), Some(-40.0), false);
    }
    assert!(!resting.load(Ordering::Relaxed));
    reduction.observe(&block(-60.0, HALF_SECOND), Some(-40.0), false);
    assert!(resting.load(Ordering::Relaxed));
}

#[test]
fn a_signal_wakes_it_with_the_newest_block_and_tells_the_reducer_once() {
    let (mut reduction, resting, changes) = spied();
    reduction.observe(&block(-60.0, HALF_SECOND), Some(-40.0), false);
    reduction.observe(&block(-60.0, 1_000), Some(-40.0), false);
    assert_eq!(changes.load(Ordering::Relaxed), 1);
    reduction.observe(&block(-30.0, 1_000), Some(-40.0), false);
    assert!(!resting.load(Ordering::Relaxed));
    assert_eq!(changes.load(Ordering::Relaxed), 2);
}

#[test]
fn a_short_gap_does_not_let_it_rest() {
    let (mut reduction, resting, _) = spied();
    for _ in 0..10 {
        reduction.observe(&block(-30.0, 10_000), Some(-40.0), false);
        reduction.observe(&block(-60.0, 10_000), Some(-40.0), false);
    }
    assert!(!resting.load(Ordering::Relaxed));
}

#[test]
fn with_the_squelch_off_or_open_it_never_rests() {
    let (mut reduction, resting, _) = spied();
    reduction.observe(&block(-90.0, HALF_SECOND * 4), None, false);
    assert!(!resting.load(Ordering::Relaxed));
    reduction.observe(&block(-90.0, HALF_SECOND * 4), Some(-40.0), true);
    assert!(!resting.load(Ordering::Relaxed));
}

#[test]
fn turning_the_squelch_off_while_resting_wakes_it() {
    let (mut reduction, resting, _) = spied();
    reduction.observe(&block(-60.0, HALF_SECOND), Some(-40.0), false);
    assert!(resting.load(Ordering::Relaxed));
    reduction.observe(&block(-60.0, 1_000), None, false);
    assert!(!resting.load(Ordering::Relaxed));
}
