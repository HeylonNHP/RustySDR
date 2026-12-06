use super::*;
use crate::dsp::design::{STOPBAND_DB, lowpass};
use crate::dsp::test_util::{component, noise, tone};

fn complex_noise(len: usize) -> Vec<Complex32> {
    let re = noise(len, 1);
    let im = noise(len, 2);
    re.into_iter()
        .zip(im)
        .map(|(re, im)| Complex32::new(re, im))
        .collect()
}

/// The same filter by direct convolution, as the reference.
fn direct(taps: &[f32], input: &[Complex32]) -> Vec<Complex32> {
    (0..input.len())
        .map(|n| {
            taps.iter()
                .enumerate()
                .filter(|(k, _)| *k <= n)
                .map(|(k, tap)| input[n - k] * *tap)
                .sum()
        })
        .collect()
}

#[test]
fn it_matches_direct_convolution_on_noise_fed_in_odd_pieces() {
    let taps = lowpass(6_250.0, 3_000.0, 102_400.0, STOPBAND_DB);
    let input = complex_noise(20_000);
    let expected = direct(&taps, &input);

    let mut filter = OverlapAdd::new(&taps);
    let mut out = Vec::new();
    let mut rest = &input[..];
    for size in [1, 3, 500, 1_023, 4_099, 9_000] {
        let (head, tail) = rest.split_at(size.min(rest.len()));
        filter.process(head, &mut out);
        rest = tail;
    }
    filter.process(rest, &mut out);

    assert!(out.len() > 10_000, "only {} samples came out", out.len());
    assert!(out.len() <= input.len());
    for (n, (got, want)) in out.iter().zip(&expected).enumerate() {
        assert!(
            (got - want).norm() < 1e-4,
            "sample {n}: {got} against {want}"
        );
    }
}

#[test]
fn a_tone_in_the_passband_passes_and_one_in_the_stopband_does_not() {
    let rate = 102_400.0;
    let taps = lowpass(6_250.0, 3_000.0, rate, STOPBAND_DB);
    let mut filter = OverlapAdd::new(&taps);
    let mut wanted = Vec::new();
    filter.process(&tone(2_000.0, rate, 1.0, 0, 30_000), &mut wanted);
    assert!((component(&wanted[2_000..], 2_000.0, rate) - 1.0).abs() < 0.01);

    let mut filter = OverlapAdd::new(&taps);
    let mut unwanted = Vec::new();
    filter.process(&tone(12_000.0, rate, 1.0, 0, 30_000), &mut unwanted);
    let level = component(&unwanted[2_000..], 12_000.0, rate);
    assert!(level < 1e-3, "stopband tone was {level}");
}

#[test]
fn nothing_comes_out_until_a_whole_block_has_arrived() {
    let taps = lowpass(6_250.0, 3_000.0, 102_400.0, STOPBAND_DB);
    let mut filter = OverlapAdd::new(&taps);
    let mut out = Vec::new();
    filter.process(&[Complex32::new(1.0, 0.0); 10], &mut out);
    assert_eq!(out.len(), 0);
}
