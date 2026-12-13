use super::*;
use crate::dsp::test_util::{noise, real_component, real_tone};

const RATE: f64 = 48_000.0;

fn rms(samples: &[f32]) -> f64 {
    (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

fn hiss(seconds: f64, amplitude: f32, seed: u64) -> Vec<f32> {
    noise((seconds * RATE) as usize, seed)
        .into_iter()
        .map(|sample| sample * amplitude)
        .collect()
}

/// A tone keyed like syllables: 200 ms on, 200 ms off.
fn syllables(seconds: f64, amplitude: f32) -> Vec<f32> {
    let syllable = (0.2 * RATE) as usize;
    real_tone(700.0, RATE, amplitude, 0, (seconds * RATE) as usize)
        .into_iter()
        .enumerate()
        .map(
            |(n, sample)| {
                if (n / syllable) % 2 == 1 { sample } else { 0.0 }
            },
        )
        .collect()
}

fn reduced(input: &[f32], most_db: f32) -> Vec<f32> {
    let mut audio = input.to_vec();
    NoiseReducer::new(RATE, most_db).process(&mut audio);
    audio
}

#[test]
fn exponential_integral_matches_tables() {
    for (x, expected) in [
        (0.01, 4.037_93),
        (0.5, 0.559_77),
        (1.0, 0.219_38),
        (3.0, 0.013_05),
    ] {
        assert!((exponential_integral(x) - expected).abs() < 2e-5, "E1({x})");
    }
}

#[test]
fn nothing_reduced_gives_the_input_one_frame_late() {
    let input = real_tone(1_000.0, RATE, 0.5, 0, 24_000);
    let mut reducer = NoiseReducer::new(RATE, 0.0);
    let late = reducer.latency();
    let mut output = input.clone();
    reducer.process(&mut output);
    for n in late + 2_000..input.len() {
        assert!((output[n] - input[n - late]).abs() < 1e-4, "sample {n}");
    }
}

#[test]
fn the_size_of_the_blocks_does_not_matter() {
    let input = hiss(1.0, 0.3, 1);
    let whole = reduced(&input, 12.0);
    let mut pieces = input;
    let mut reducer = NoiseReducer::new(RATE, 12.0);
    for piece in pieces.chunks_mut(317) {
        reducer.process(piece);
    }
    assert_eq!(whole, pieces);
}

#[test]
fn steady_noise_is_turned_down_by_about_the_amount_chosen() {
    let input = hiss(4.0, 0.3, 2);
    for most_db in [6.0, 12.0, 24.0] {
        let output = reduced(&input, most_db);
        let by = -db(rms(&output[96_000..]) / rms(&input[96_000..]));
        assert!(
            by > f64::from(most_db) * 0.8 && by < f64::from(most_db) + 1.0,
            "asked {most_db} dB, got {by:.1} dB"
        );
    }
}

#[test]
fn a_keyed_tone_in_noise_keeps_its_level_and_the_gaps_go_quiet() {
    let speech = syllables(4.0, 0.3);
    let input: Vec<f32> = speech
        .iter()
        .zip(hiss(4.0, 0.1, 3))
        .map(|(s, n)| s + n)
        .collect();
    let mut reducer = NoiseReducer::new(RATE, 12.0);
    let late = reducer.latency();
    let mut output = input.clone();
    reducer.process(&mut output);

    // The 10th syllable (on) and the gap after it, clear of their edges.
    let syllable = 9_600;
    let on = 9 * syllable + 2_000..10 * syllable - 2_000;
    let off = 10 * syllable + 4_000..11 * syllable - 2_000;
    let late_on = on.start + late..on.end + late;
    let kept = db(real_component(&output[late_on], 700.0, RATE) / 0.15);
    assert!(kept.abs() < 1.0, "the tone changed by {kept:.1} dB");
    let quieter = -db(rms(&output[off.start + late..off.end + late]) / rms(&input[off]));
    assert!(quieter > 9.0, "the gap went down only {quieter:.1} dB");
}

#[test]
fn clean_audio_is_barely_touched() {
    let speech = syllables(4.0, 0.3);
    let mut reducer = NoiseReducer::new(RATE, 24.0);
    let late = reducer.latency();
    let mut output = speech.clone();
    reducer.process(&mut output);
    let error: Vec<f32> = output[96_000..]
        .iter()
        .zip(&speech[96_000 - late..])
        .map(|(out, clean)| out - clean)
        .collect();
    let below = -db(rms(&error) / rms(&speech[96_000..]));
    assert!(
        below > 25.0,
        "the error is only {below:.1} dB below the audio"
    );
}

#[test]
fn a_rise_in_the_noise_is_followed() {
    let mut input = hiss(2.0, 0.03, 4);
    input.extend(hiss(6.0, 0.3, 5));
    let output = reduced(&input, 12.0);
    let end = input.len() - 48_000;
    let by = -db(rms(&output[end..]) / rms(&input[end..]));
    assert!(
        by > 9.0,
        "after the rise the noise went down only {by:.1} dB"
    );
}

#[test]
fn silence_and_bad_samples_do_no_harm() {
    let mut reducer = NoiseReducer::new(RATE, 12.0);
    let mut audio = vec![0.0; 10_000];
    audio[5_000] = f32::NAN;
    audio[6_000] = f32::INFINITY;
    reducer.process(&mut audio);
    assert!(audio.iter().all(|&s| s == 0.0));
    let mut audio = hiss(1.0, 0.3, 6);
    reducer.process(&mut audio);
    assert!(audio.iter().all(|s| s.is_finite()));
}

#[test]
fn a_fall_in_the_noise_is_followed_at_once() {
    // Loud noise, as FM makes with no carrier, then a quiet tone on a carrier's faint noise.
    let mut reducer = NoiseReducer::new(RATE, 18.0);
    reducer.process(&mut hiss(2.0, 1.0, 7));
    let tone = real_tone(700.0, RATE, 0.05, 0, 9_600);
    let mut audio: Vec<f32> = tone
        .iter()
        .zip(hiss(0.2, 0.001, 8))
        .map(|(t, n)| t + n)
        .collect();
    let late = reducer.latency();
    reducer.process(&mut audio);
    // The first 100 ms of the tone.
    let kept = db(real_component(&audio[late + 500..late + 5_300], 700.0, RATE) / 0.025);
    assert!(kept > -2.0, "the tone started {kept:.1} dB down");
}
