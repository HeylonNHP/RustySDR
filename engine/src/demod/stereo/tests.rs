use super::*;

const MPX_HZ: u32 = 512_000;
const AUDIO_HZ: u32 = 48_000;

/// Stereo MPX of `seconds`: the left and right channels as functions of time, a pilot of the
/// given amplitude, and white noise of the given size from a fixed generator.
fn mpx(
    left: impl Fn(f64) -> f64,
    right: impl Fn(f64) -> f64,
    pilot: f64,
    noise: f64,
    seconds: f64,
) -> Vec<f32> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1_u64 << 53) as f64 - 0.5
    };
    (0..(seconds * f64::from(MPX_HZ)) as usize)
        .map(|n| {
            let t = n as f64 / f64::from(MPX_HZ);
            let (l, r) = (left(t), right(t));
            let w = TAU * PILOT_HZ * t;
            let value = 0.9 * (f64::midpoint(l, r) + (l - r) / 2.0 * (2.0 * w).sin())
                + pilot * w.sin()
                + noise * uniform() * 3.46;
            value as f32
        })
        .collect()
}

fn tone(hz: f64, amplitude: f64) -> impl Fn(f64) -> f64 {
    move |t| amplitude * (TAU * hz * t).sin()
}

fn decode(decoder: &mut StereoDecoder, mpx: &[f32], piece: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for block in mpx.chunks(piece) {
        decoder.process(block, &mut left, &mut right);
    }
    (left, right)
}

fn rms(audio: &[f32]) -> f64 {
    (audio.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / audio.len() as f64).sqrt()
}

/// The last part, after the loop has locked and the blend has settled.
fn settled(audio: &[f32]) -> &[f32] {
    &audio[audio.len() * 3 / 4..]
}

#[test]
fn a_left_only_signal_comes_out_on_the_left_alone_at_low_and_high_notes() {
    for hz in [300.0, 1_000.0, 10_000.0] {
        let signal = mpx(tone(hz, 0.5), |_| 0.0, 0.1, 0.0, 4.0);
        let mut decoder = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
        decoder.set_forced(true);
        let (left, right) = decode(&mut decoder, &signal, 4_096);
        let (l, r) = (rms(settled(&left)), rms(settled(&right)));
        // 0.9 of the amplitude of 0.5, as an RMS.
        assert!(
            (l - 0.9 * 0.5 / 2.0_f64.sqrt()).abs() < 0.01,
            "{hz} Hz: {l}"
        );
        assert!(r < l * 0.02, "{hz} Hz: right is {r} against left {l}");
    }
}

#[test]
fn a_right_only_signal_comes_out_on_the_right_alone() {
    let signal = mpx(|_| 0.0, tone(2_000.0, 0.5), 0.1, 0.0, 4.0);
    let mut decoder = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
    decoder.set_forced(true);
    let (left, right) = decode(&mut decoder, &signal, 4_096);
    assert!(rms(settled(&left)) < rms(settled(&right)) * 0.03);
}

#[test]
fn without_a_pilot_both_channels_are_exactly_the_same() {
    let signal = mpx(tone(1_000.0, 0.5), tone(1_000.0, 0.5), 0.0, 0.0, 1.0);
    let mut decoder = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
    decoder.set_forced(true);
    let (left, right) = decode(&mut decoder, &signal, 4_096);
    assert!(
        left.iter()
            .zip(&right)
            .all(|(l, r)| l.to_bits() == r.to_bits())
    );
    assert!(rms(settled(&left)) > 0.3);
    assert!(decoder.blend().abs() <= 0.0);
}

#[test]
fn the_pieces_the_signal_comes_in_make_no_difference() {
    let signal = mpx(tone(1_000.0, 0.4), tone(1_700.0, 0.3), 0.1, 0.002, 0.6);
    let mut whole = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
    let reference = decode(&mut whole, &signal, signal.len());
    for piece in [1_000, 4_093, 32_768] {
        let mut decoder = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
        let got = decode(&mut decoder, &signal, piece);
        assert_eq!(got, reference, "pieces of {piece}");
    }
}

#[test]
fn noise_lowers_the_pilot_reading_and_in_auto_takes_the_stereo_away() {
    let mut readings = Vec::new();
    for noise in [0.0005, 0.01, 0.03, 0.25] {
        let signal = mpx(tone(1_000.0, 0.5), |_| 0.0, 0.1, noise, 4.0);
        let mut decoder = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
        decoder.set_threshold(22.0);
        decode(&mut decoder, &signal, 4_096);
        readings.push((decoder.pilot_db(), decoder.blend()));
    }
    assert!(readings.windows(2).all(|w| w[0].0 > w[1].0), "{readings:?}");
    assert!(readings[0].1 > 0.95, "{readings:?}");
    assert!(readings[3].1 < 0.01, "{readings:?}");
}

#[test]
fn forced_stereo_keeps_the_difference_while_the_pilot_is_still_there() {
    let signal = mpx(tone(1_000.0, 0.5), |_| 0.0, 0.1, 0.03, 4.0);
    let mut decoder = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
    decoder.set_forced(true);
    decode(&mut decoder, &signal, 4_096);
    assert!(decoder.blend() > 0.95, "{} dB", decoder.pilot_db());
}

#[test]
fn a_new_station_starts_as_mono() {
    let signal = mpx(tone(1_000.0, 0.5), |_| 0.0, 0.1, 0.0, 4.0);
    let mut decoder = StereoDecoder::new(MPX_HZ, AUDIO_HZ).expect("decoder");
    decoder.set_forced(true);
    decode(&mut decoder, &signal, 4_096);
    assert!(decoder.blend() > 0.95);
    decoder.reset();
    assert!(decoder.blend().abs() <= 0.0);
}

#[test]
fn it_builds_for_the_rates_the_receiver_uses() {
    for mpx_hz in [500_000, 512_000, 600_000, 480_000, 960_000, 1_024_000] {
        for audio_hz in [48_000, 44_100, 96_000] {
            assert!(
                StereoDecoder::new(mpx_hz, audio_hz).is_ok(),
                "{mpx_hz} to {audio_hz}"
            );
        }
    }
    assert!(StereoDecoder::new(100_000, 48_000).is_err());
}

#[test]
fn it_builds_and_runs_where_the_rate_needs_no_decimation() {
    // Rates just under twice the target have no divisor to use: the factor is 1.
    for mpx_hz in [228_000, 230_000, 236_000] {
        let mut decoder = StereoDecoder::new(mpx_hz, 48_000).expect("decoder");
        let (mut left, mut right) = (Vec::new(), Vec::new());
        decoder.process(&vec![0.0; 4_096], &mut left, &mut right);
        assert_eq!(left.len(), right.len(), "{mpx_hz}");
    }
}

#[test]
fn only_wide_channels_carry_the_difference() {
    assert!(width_fits_stereo(200_000) && width_fits_stereo(140_000));
    assert!(!width_fits_stereo(120_000));
}
