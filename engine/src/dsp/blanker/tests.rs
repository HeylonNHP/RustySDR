use super::*;
use crate::dsp::test_util::{noise, tone};

const RATE: f64 = 2_048_000.0;

/// A steady carrier with a little noise on it, like a quiet channel.
fn channel(len: usize) -> Vec<Complex32> {
    let hiss = noise(len, 3);
    tone(100_000.0, RATE, 1.0, 0, len)
        .into_iter()
        .zip(hiss)
        .map(|(carrier, hiss)| carrier + Complex32::new(hiss, -hiss) * 0.02)
        .collect()
}

fn blanked(input: &[Complex32], times: f32) -> Vec<Complex32> {
    let mut out = input.to_vec();
    NoiseBlanker::new(RATE, times).process(&mut out);
    out
}

/// The largest amplitude in `samples`.
fn peak(samples: &[Complex32]) -> f32 {
    samples.iter().map(|s| s.norm()).fold(0.0, f32::max)
}

#[test]
fn clean_samples_come_out_unchanged_and_late() {
    let input = channel(50_000);
    let blanker = NoiseBlanker::new(RATE, 5.0);
    let late = blanker.latency();
    let out = blanked(&input, 5.0);
    assert_eq!(out.len(), input.len());
    assert!(out[..late].iter().all(|s| *s == Complex32::default()));
    assert_eq!(&out[late..], &input[..input.len() - late]);
}

#[test]
fn a_spike_is_muted_and_the_signal_around_it_is_kept() {
    let mut input = channel(50_000);
    for sample in &mut input[30_000..30_010] {
        *sample = Complex32::new(40.0, -40.0);
    }
    let late = NoiseBlanker::new(RATE, 5.0).latency();
    let out = blanked(&input, 5.0);
    // The spike is at 30_000 in; it comes out `late` later.
    let spike = &out[30_000 + late - 4..30_000 + late + 14];
    assert!(peak(spike) < 0.05, "the spike left {}", peak(spike));
    // Well before and after, the carrier is as it was.
    assert_eq!(&out[20_000..25_000], &input[20_000 - late..25_000 - late]);
    assert_eq!(&out[40_000..45_000], &input[40_000 - late..45_000 - late]);
}

#[test]
fn a_spike_that_hides_nothing_much_leaves_a_short_gap() {
    let mut input = channel(50_000);
    input[30_000] = Complex32::new(40.0, 0.0);
    let out = blanked(&input, 5.0);
    let quiet = out.iter().filter(|s| s.norm() < 0.5).count();
    // The first `latency` samples are silence too; the gap is a few tens of samples.
    let late = NoiseBlanker::new(RATE, 5.0).latency();
    assert!((quiet - late) < 150, "{quiet} samples were muted");
}

#[test]
fn a_carrier_stepping_up_is_let_through_within_milliseconds() {
    // A station starting: 20 dB louder, for good.
    let mut input = channel(100_000);
    for sample in &mut input[50_000..] {
        *sample *= 10.0;
    }
    let out = blanked(&input, 5.0);
    let late = NoiseBlanker::new(RATE, 5.0).latency();
    // After 3 ms (6_144 samples) the louder carrier is passing whole again.
    let settled = 50_000 + late + 6_144;
    assert_eq!(&out[settled..], &input[settled - late..input.len() - late]);
}

#[test]
fn any_block_size_gives_the_same_samples() {
    let mut input = channel(40_000);
    for at in [9_000, 17_000, 17_003, 30_500] {
        input[at] = Complex32::new(30.0, 30.0);
    }
    let whole = blanked(&input, 4.0);
    let mut pieces = input.clone();
    let mut blanker = NoiseBlanker::new(RATE, 4.0);
    for block in pieces.chunks_mut(997) {
        blanker.process(block);
    }
    assert_eq!(pieces, whole);
}

#[test]
fn a_bad_sample_does_not_stop_the_blanker_working() {
    let mut input = channel(60_000);
    input[20_000] = Complex32::new(f32::NAN, 0.0);
    input[20_001] = Complex32::new(f32::INFINITY, 1.0);
    input[40_000] = Complex32::new(50.0, 0.0);
    let out = blanked(&input, 5.0);
    assert!(out.iter().all(|s| s.re.is_finite() && s.im.is_finite()));
    let late = NoiseBlanker::new(RATE, 5.0).latency();
    assert!(peak(&out[40_000 + late - 2..40_000 + late + 6]) < 0.05);
}

#[test]
fn it_blanks_nothing_while_it_is_still_learning_the_level() {
    // A spike in the first samples is taken for the signal, not blanked.
    let mut input = channel(2_000);
    input[100] = Complex32::new(40.0, 0.0);
    let out = blanked(&input, 5.0);
    let late = NoiseBlanker::new(RATE, 5.0).latency();
    assert_eq!(out[100 + late], input[100]);
}

#[test]
fn a_low_rate_still_works() {
    // At 48 kHz one sample is 21 microseconds: the times round up to a few samples.
    let rate = 48_000.0;
    let mut input: Vec<Complex32> = tone(1_000.0, rate, 1.0, 0, 20_000);
    input[10_000] = Complex32::new(60.0, 0.0);
    let mut blanker = NoiseBlanker::new(rate, 5.0);
    let late = blanker.latency();
    let mut out = input.clone();
    blanker.process(&mut out);
    assert!(out[10_000 + late].norm() < 0.5);
    assert_eq!(&out[15_000..], &input[15_000 - late..20_000 - late]);
}
