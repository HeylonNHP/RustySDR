use super::*;
use crate::dsp::test_util::real_tone;

const RATE: f64 = 48_000.0;

fn db(sections: &[Biquad], hz: f64) -> f64 {
    let w = 2.0 * PI * hz / RATE;
    let gain: f64 = sections.iter().map(|s| s.response(w).norm()).product();
    20.0 * gain.log10()
}

#[test]
fn the_high_pass_removes_every_standard_sub_tone_and_leaves_the_voice() {
    for rate in [8_000.0, 44_100.0, 48_000.0] {
        let sections = high_pass_sections(rate);
        let db = |hz: f64| {
            let w = 2.0 * PI * hz / rate;
            20.0 * sections
                .iter()
                .map(|s| s.response(w).norm())
                .product::<f64>()
                .log10()
        };
        for hz in [30.0, 67.0, 100.0, 150.0, 203.5, 254.1] {
            assert!(db(hz) < -29.5, "{hz} Hz at {rate}: {}", db(hz));
        }
        assert!((db(300.0) + 3.0).abs() < 0.3, "{rate}: {}", db(300.0));
        assert!(db(400.0) > -1.0, "{rate}: {}", db(400.0));
        assert!(db(1_000.0).abs() < 0.1, "{rate}: {}", db(1_000.0));
        assert!(db(3_000.0).abs() < 0.1, "{rate}: {}", db(3_000.0));
    }
}

#[test]
fn the_low_pass_is_3_db_down_at_3_khz_and_cuts_hiss() {
    let sections = low_pass_sections(RATE);
    assert!((db(&sections, 3_000.0) + 3.0).abs() < 0.1);
    assert!(db(&sections, 1_000.0).abs() < 0.1);
    assert!(db(&sections, 6_000.0) < -23.0);
    assert!(db(&sections, 12_000.0) < -45.0);
}

fn run(cut: &mut SpeechCut, audio: &[f32]) -> Vec<f32> {
    let mut out = audio.to_vec();
    for piece in out.chunks_mut(100) {
        cut.process(piece);
    }
    out
}

fn level(audio: &[f32]) -> f64 {
    let tail = &audio[audio.len() / 2..];
    (tail.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / tail.len() as f64).sqrt()
}

#[test]
fn a_tone_comes_out_as_much_as_the_response_says() {
    for (hz, high, low, expect_db) in [
        (254.1, true, false, -30.0),
        (1_000.0, true, true, 0.0),
        (6_000.0, false, true, -24.0),
    ] {
        let mut cut = SpeechCut::new(RATE);
        cut.set(high, low);
        let input = real_tone(hz, RATE, 0.5, 0, 48_000);
        let out = run(&mut cut, &input);
        let got = 20.0 * (level(&out) / level(&input)).log10();
        assert!(
            (got - expect_db).abs() < 1.5 || got < expect_db,
            "{hz} Hz: {got} dB"
        );
    }
}

#[test]
fn off_leaves_the_audio_exactly_as_it_was_even_after_having_been_on() {
    let input = real_tone(500.0, RATE, 0.5, 0, 48_000);
    let mut cut = SpeechCut::new(RATE);
    let out = run(&mut cut, &input);
    assert!(
        out.iter()
            .zip(&input)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    );
    cut.set(true, true);
    run(&mut cut, &input);
    cut.set(false, false);
    run(&mut cut, &input[..4_800]);
    let out = run(&mut cut, &input);
    assert!(
        out.iter()
            .zip(&input)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    );
}

#[test]
fn switching_on_or_off_makes_no_click() {
    let input = real_tone(1_000.0, RATE, 0.5, 0, 48_000);
    let mut cut = SpeechCut::new(RATE);
    cut.process(&mut [0.0; 480]);
    let mut out = input.clone();
    let (first, rest) = out.split_at_mut(12_000);
    cut.process(first);
    cut.set(true, true);
    cut.process(rest);
    // A 1 kHz tone of amplitude 0.5 changes by at most 0.07 a sample.
    let steps = out.windows(2).map(|w| (w[1] - w[0]).abs());
    assert!(steps.fold(0.0, f32::max) < 0.1);
    cut.set(false, false);
    let mut more = input;
    cut.process(&mut more);
    assert!(
        more.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
            < 0.1
    );
}

#[test]
fn the_high_pass_stops_ringing_within_a_short_time() {
    let mut cut = SpeechCut::new(RATE);
    cut.set(true, false);
    let mut audio = real_tone(1_000.0, RATE, 0.5, 0, 24_000);
    audio.extend(vec![0.0; 24_000]);
    let out = run(&mut cut, &audio);
    let peak =
        |range: std::ops::Range<usize>| out[range].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!(
        peak(24_000 + 2_400..48_000) < 0.01 * 0.5,
        "{}",
        peak(26_400..48_000)
    );
}

#[test]
fn the_same_output_whatever_the_block_size() {
    let input = real_tone(700.0, RATE, 0.5, 0, 9_600);
    let whole = {
        let mut cut = SpeechCut::new(RATE);
        cut.set(true, true);
        let mut out = input.clone();
        cut.process(&mut out);
        out
    };
    let mut cut = SpeechCut::new(RATE);
    cut.set(true, true);
    let mut pieces = input;
    for piece in pieces.chunks_mut(37) {
        cut.process(piece);
    }
    assert!(
        whole
            .iter()
            .zip(&pieces)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    );
}
