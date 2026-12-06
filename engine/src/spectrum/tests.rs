use super::*;
use crate::dsp::test_util::tone;

const RATE: u32 = 2_048_000;

fn analyzer(size: usize, rate: u32, fps: u32) -> SpectrumAnalyzer {
    SpectrumAnalyzer::new(
        size,
        Window::Hann,
        SampleRate::from_hz(rate).expect("rate"),
        FrameRate::new(fps).expect("fps"),
    )
    .expect("analyzer")
}

fn frames(analyzer: &mut SpectrumAnalyzer, input: &[Complex32]) -> Vec<Vec<f32>> {
    let mut out = Vec::new();
    analyzer.push(input, |frame| out.push(frame.to_vec()));
    out
}

/// The bin that holds `offset_hz` from the centre.
fn bin(offset_hz: f64, size: usize, rate: u32) -> usize {
    let from_start = offset_hz + f64::from(rate) / 2.0;
    (from_start / (f64::from(rate) / size as f64)).round() as usize
}

fn peak(frame: &[f32]) -> (usize, f32) {
    frame
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("bins")
}

#[test]
fn a_tone_lands_in_the_right_bin_at_both_capture_rates() {
    for rate in [2_048_000_u32, 2_400_000] {
        // Whole bins from the centre, on both sides.
        let width = f64::from(rate) / 2_048.0;
        for offset_bins in [-700.0, -1.0, 0.0, 1.0, 256.0, 900.0] {
            let offset = offset_bins * width;
            let mut analyzer = analyzer(2_048, rate, 30);
            let input = tone(offset, f64::from(rate), 1.0, 0, 100_000);
            let frame = &frames(&mut analyzer, &input)[0];
            let (at, db) = peak(frame);
            assert_eq!(at, bin(offset, 2_048, rate), "{rate} Hz, offset {offset}");
            assert!(db.abs() < 0.1, "a full-scale tone reads {db} dB");
        }
    }
}

#[test]
fn half_the_amplitude_reads_six_db_lower_with_any_window() {
    for window in [
        Window::Hann,
        Window::Hamming,
        Window::Blackman,
        Window::Bartlett,
    ] {
        let mut analyzer = SpectrumAnalyzer::new(
            1_024,
            window,
            SampleRate::from_hz(RATE).expect("rate"),
            FrameRate::new(30).expect("fps"),
        )
        .expect("analyzer");
        let input = tone(100_000.0, f64::from(RATE), 0.5, 0, 100_000);
        let (_, db) = peak(&frames(&mut analyzer, &input)[0]);
        assert!((db + 6.02).abs() < 0.1, "{window:?}: {db} dB");
    }
}

#[test]
fn frames_follow_the_sample_count_including_the_fraction() {
    for (rate, fps) in [(2_048_000_u32, 30_u32), (2_400_000, 30), (2_048_000, 7)] {
        let mut analyzer = analyzer(2_048, rate, fps);
        let second = vec![Complex32::default(); rate as usize];
        let count = frames(&mut analyzer, &second).len().cast_signed() as i64;
        assert!(
            (count - i64::from(fps)).abs() <= 1,
            "{count} frames at {rate} Hz and {fps} fps"
        );
        // And it does not drift over many seconds.
        let mut total = count;
        for _ in 0..9 {
            total += frames(&mut analyzer, &second).len().cast_signed() as i64;
        }
        assert!(
            (total - 10 * i64::from(fps)).abs() <= 1,
            "{total} frames in ten seconds"
        );
    }
}

#[test]
fn the_output_does_not_depend_on_how_the_input_is_cut_up() {
    let input = tone(321_000.0, f64::from(RATE), 0.7, 0, 400_000);
    let whole = frames(&mut analyzer(2_048, RATE, 30), &input);
    let mut pieces = analyzer(2_048, RATE, 30);
    let mut chunked = Vec::new();
    let mut rest = &input[..];
    for size in [1_usize, 7, 32_768, 1_000, 5].iter().cycle() {
        if rest.is_empty() {
            break;
        }
        let (head, tail) = rest.split_at((*size).min(rest.len()));
        pieces.push(head, |frame| chunked.push(frame.to_vec()));
        rest = tail;
    }
    assert_eq!(whole, chunked);
}

#[test]
fn at_most_the_capped_number_of_segments_are_averaged_and_spread_across_the_frame() {
    // A tone only in the second half of each frame still shows: segments cover the frame.
    let mut analyzer = analyzer(256, RATE, 30);
    let per_frame = (f64::from(RATE) / 30.0).ceil() as usize;
    let mut input = vec![Complex32::default(); per_frame / 2];
    input.extend(tone(200_000.0, f64::from(RATE), 1.0, 0, per_frame / 2 + 2));
    let frame = &frames(&mut analyzer, &input)[0];
    let (at, db) = peak(frame);
    assert_eq!(at, bin(200_000.0, 256, RATE));
    // Half the segments heard it: half the power, 3 dB down.
    assert!((db + 3.0).abs() < 1.0, "{db} dB");
}

#[test]
fn a_frame_shorter_than_the_fft_still_produces_frames() {
    // 65,536 samples at 60 frames a second is longer than a frame of 34,133.
    let mut analyzer = analyzer(65_536, RATE, 60);
    let input = vec![Complex32::default(); 500_000];
    let count = frames(&mut analyzer, &input).len();
    assert!(count >= 5, "{count} frames");
}

#[test]
fn silence_has_a_finite_floor() {
    let mut analyzer = analyzer(256, RATE, 30);
    let frame = &frames(&mut analyzer, &vec![Complex32::default(); 100_000])[0];
    assert!(frame.iter().all(|db| db.is_finite()));
}

#[test]
fn bad_sizes_are_refused() {
    let rate = SampleRate::from_hz(RATE).expect("rate");
    let fps = FrameRate::new(30).expect("fps");
    for size in [0, 63, 100, 2_000, 131_072] {
        assert_eq!(
            SpectrumAnalyzer::new(size, Window::Hann, rate, fps).map(|_| ()),
            Err(SpectrumError::BadFftSize(size))
        );
    }
}
