//! The contract every [`Denoiser`] keeps. A new method adds one test that calls
//! [`keeps_the_contract`] with a way to build it.

use super::*;
use crate::dsp::noise_reduction::NoiseReducer;
use crate::dsp::test_util::noise;

const RATE: f64 = 48_000.0;

/// Checks what the chain relies on, for any method built by `build`.
fn keeps_the_contract(build: impl Fn() -> Box<dyn Denoiser>) {
    let input = noise(RATE as usize, 7);

    // One long call.
    let mut whole = input.clone();
    let mut reducer = build();
    reducer.process(&mut whole);
    assert_eq!(whole.len(), input.len(), "as many samples out as in");

    // The same audio in blocks of awkward sizes gives the same result.
    let mut pieces = input.clone();
    let mut reducer = build();
    let latency = reducer.latency();
    for block in pieces.chunks_mut(997) {
        reducer.process(block);
    }
    assert_eq!(pieces, whole, "block size must not change the audio");
    assert_eq!(reducer.latency(), latency, "latency must not change");

    // A bad sample must not poison what follows.
    let mut bad = input;
    bad[1_000] = f32::NAN;
    bad[2_000] = f32::INFINITY;
    let mut reducer = build();
    reducer.process(&mut bad);
    assert!(bad.iter().all(|s| s.is_finite()), "output stays finite");

    // Changing the amount works while running.
    reducer.set_most_db(6.0);
    reducer.process(&mut [0.0; 256]);
}

#[test]
fn the_spectral_reducer_keeps_the_contract() {
    keeps_the_contract(|| Box::new(NoiseReducer::new(RATE, 12.0)));
}
