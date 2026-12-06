use super::*;

/// The gain of a filter at a frequency, in decibels.
fn gain_db(taps: &[f32], frequency_hz: f64, rate_hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, tap) in taps.iter().enumerate() {
        let angle = -2.0 * PI * frequency_hz * n as f64 / rate_hz;
        re += f64::from(*tap) * angle.cos();
        im += f64::from(*tap) * angle.sin();
    }
    20.0 * re.hypot(im).log10()
}

#[test]
fn the_filter_passes_dc_at_unity_and_is_symmetric() {
    let taps = lowpass(10_000.0, 4_000.0, 192_000.0, STOPBAND_DB);
    assert_eq!(taps.len() % 2, 1);
    assert!((taps.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    for (a, b) in taps.iter().zip(taps.iter().rev()) {
        assert!((a - b).abs() < 1e-7);
    }
}

#[test]
fn the_filter_meets_its_passband_and_stopband() {
    let rate = 192_000.0;
    let taps = lowpass(10_000.0, 4_000.0, rate, STOPBAND_DB);
    // The passband edge is the cutoff minus half the transition.
    assert!(gain_db(&taps, 8_000.0, rate).abs() < 0.1);
    assert!(gain_db(&taps, 5_000.0, rate).abs() < 0.1);
    // The stopband edge is the cutoff plus half the transition.
    for frequency in [12_500.0, 20_000.0, 50_000.0, 90_000.0] {
        let gain = gain_db(&taps, frequency, rate);
        assert!(gain < -58.0, "{frequency} Hz was {gain} dB");
    }
    // The cutoff is the -6 dB point.
    assert!((gain_db(&taps, 10_000.0, rate) + 6.0).abs() < 1.0);
}

#[test]
fn bessel_i0_matches_known_values() {
    assert!((bessel_i0(0.0) - 1.0).abs() < 1e-15);
    assert!((bessel_i0(1.0) - 1.266_065_877_752_008_4).abs() < 1e-12);
    assert!((bessel_i0(5.0) - 27.239_871_823_604_44).abs() < 1e-9);
}

#[test]
#[should_panic(expected = "does not fit")]
fn a_band_above_half_the_rate_is_refused() {
    let _ = lowpass(95_000.0, 10_000.0, 192_000.0, STOPBAND_DB);
}
