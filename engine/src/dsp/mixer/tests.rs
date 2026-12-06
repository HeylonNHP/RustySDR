use super::*;
use crate::dsp::test_util::{component, tone};

const RATE: f64 = 2_048_000.0;

#[test]
fn a_tone_at_the_offset_moves_to_zero() {
    let mut samples = tone(200_000.0, RATE, 0.5, 0, 32_768);
    Mixer::new(RATE, 200_000.0).process(&mut samples);
    assert!((component(&samples, 0.0, RATE) - 0.5).abs() < 1e-3);
    assert!(component(&samples, 200_000.0, RATE) < 1e-3);
}

#[test]
fn a_negative_offset_moves_a_tone_up_to_zero() {
    let mut samples = tone(-75_000.0, RATE, 1.0, 0, 32_768);
    Mixer::new(RATE, -75_000.0).process(&mut samples);
    assert!((component(&samples, 0.0, RATE) - 1.0).abs() < 1e-3);
}

#[test]
fn blocks_of_any_size_match_the_exact_result() {
    let input = tone(123_456.0, RATE, 1.0, 0, 100_000);
    let mut pieces = input.clone();
    let mut mixer = Mixer::new(RATE, 100_000.0);
    let mut rest = &mut pieces[..];
    for size in [1, 7, 4_096, 33_333, 50_000] {
        let take = size.min(rest.len());
        let (head, tail) = rest.split_at_mut(take);
        mixer.process(head);
        rest = tail;
    }
    mixer.process(rest);
    // A tone at 123,456 Hz moved down by 100,000 Hz is a tone at 23,456 Hz.
    let exact = tone(23_456.0, RATE, 1.0, 0, 100_000);
    for (n, (got, want)) in pieces.iter().zip(&exact).enumerate() {
        assert!(
            (got - want).norm() < 2e-3,
            "sample {n}: {got} against {want}"
        );
    }
}

#[test]
fn the_phase_does_not_drift_over_many_blocks() {
    // 1,000 blocks of 32,768 samples: 16 seconds of signal.
    let mut mixer = Mixer::new(RATE, 100_000.0);
    let mut last = Complex32::default();
    for block in 0..1_000 {
        let mut samples = tone(100_000.0, RATE, 1.0, block * 32_768, 32_768);
        mixer.process(&mut samples);
        last = samples[32_767];
    }
    assert!(
        (last - Complex32::new(1.0, 0.0)).norm() < 5e-3,
        "ended at {last}"
    );
}

#[test]
fn changing_the_offset_keeps_the_phase_continuous() {
    let mut mixer = Mixer::new(RATE, 50_000.0);
    let mut first = vec![Complex32::new(1.0, 0.0); 1_000];
    mixer.process(&mut first);
    mixer.set_offset(60_000.0);
    let mut second = vec![Complex32::new(1.0, 0.0); 1_000];
    mixer.process(&mut second);
    // The step between the last sample before and the first after is one small rotation.
    let jump = (second[0] * first[999].conj()).arg().abs();
    assert!(jump < 0.2, "phase jumped by {jump} rad");
}
