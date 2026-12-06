use super::*;
use crate::dsp::design::{STOPBAND_DB, lowpass};
use crate::dsp::test_util::{component, tone};

const RATE: f64 = 192_000.0;

fn decimator() -> Decimator {
    // Keeps 0 to 8 kHz; the output rate is 24 kHz, so 16 kHz and up must be rejected.
    Decimator::new(lowpass(12_000.0, 8_000.0, RATE, STOPBAND_DB), 8)
}

fn run(decimator: &mut Decimator, input: &[Complex32]) -> Vec<Complex32> {
    let mut out = Vec::new();
    decimator.process(input, &mut out);
    out
}

#[test]
fn a_tone_in_the_passband_keeps_its_size() {
    let out = run(&mut decimator(), &tone(5_000.0, RATE, 1.0, 0, 48_000));
    // Skip the ramp-up from the empty filter memory.
    let settled = &out[100..];
    assert!((component(settled, 5_000.0, RATE / 8.0) - 1.0).abs() < 0.01);
}

#[test]
fn a_tone_that_would_alias_is_rejected() {
    // 40 kHz folds to 40 - 24 = 16 kHz after decimation to 24 kHz... and is removed first.
    let out = run(&mut decimator(), &tone(40_000.0, RATE, 1.0, 0, 48_000));
    let settled = &out[100..];
    let level = component(settled, 40_000.0 - 24_000.0, RATE / 8.0);
    assert!(level < 1e-3, "aliased tone was {level}");
}

#[test]
fn the_output_count_is_the_input_over_the_factor() {
    let out = run(&mut decimator(), &tone(1_000.0, RATE, 1.0, 0, 48_000));
    assert_eq!(out.len(), 6_000);
}

#[test]
fn blocks_of_any_size_give_identical_output() {
    let input = tone(3_000.0, RATE, 1.0, 0, 20_011);
    let whole = run(&mut decimator(), &input);
    let mut pieces = Vec::new();
    let mut chunked = decimator();
    let mut rest = &input[..];
    for size in [1, 2, 7, 100, 1_001, 5_000] {
        let (head, tail) = rest.split_at(size.min(rest.len()));
        chunked.process(head, &mut pieces);
        rest = tail;
    }
    chunked.process(rest, &mut pieces);
    assert_eq!(whole, pieces);
}

#[test]
fn a_factor_larger_than_the_filter_still_works() {
    let mut decimator = Decimator::new(vec![0.5, 0.5], 5);
    let input = vec![Complex32::new(1.0, 0.0); 20];
    let out = run(&mut decimator, &input);
    assert_eq!(out.len(), 4);
    assert_eq!(out[3], Complex32::new(1.0, 0.0));
}
