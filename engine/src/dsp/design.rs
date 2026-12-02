//! Filter design: low-pass FIRs by the windowed-sinc method with a Kaiser window.

use std::f64::consts::PI;

/// A stopband attenuation that is plenty for audio and channel selection, in decibels.
pub const STOPBAND_DB: f64 = 60.0;

/// A linear-phase low-pass filter.
///
/// - `cutoff_hz` is the centre of the transition band (the -6 dB point).
/// - `transition_hz` is the width of the transition band, from the passband to the stopband.
/// - `rate_hz` is the sample rate the filter runs at.
/// - `attenuation_db` is the stopband attenuation wanted.
///
/// The number of taps is odd, so the group delay is a whole number of samples, `(len - 1) / 2`.
/// The taps sum to 1, so a constant input comes out unchanged.
///
/// # Panics
///
/// Panics if the cutoff, transition or rate is not positive, or if the band does not fit below
/// half the rate. Callers check the configuration first.
pub fn lowpass(cutoff_hz: f64, transition_hz: f64, rate_hz: f64, attenuation_db: f64) -> Vec<f32> {
    assert!(
        cutoff_hz > 0.0 && transition_hz > 0.0 && rate_hz > 0.0,
        "filter design needs positive frequencies: {cutoff_hz}, {transition_hz}, {rate_hz}"
    );
    assert!(
        cutoff_hz + transition_hz / 2.0 <= rate_hz / 2.0,
        "a {cutoff_hz} Hz filter with a {transition_hz} Hz transition does not fit below half of {rate_hz} Hz"
    );
    // Kaiser's estimate of the length, from the transition width in radians per sample.
    let width = 2.0 * PI * transition_hz / rate_hz;
    let estimate = ((attenuation_db - 8.0) / (2.285 * width)).ceil();
    let mut len = estimate as usize + 1;
    if len.is_multiple_of(2) {
        len += 1;
    }
    let beta = kaiser_beta(attenuation_db);
    let omega = 2.0 * PI * cutoff_hz / rate_hz;
    let middle = (len - 1) as f64 / 2.0;
    let denominator = bessel_i0(beta);
    let mut taps: Vec<f64> = (0..len)
        .map(|n| {
            let x = n as f64 - middle;
            let sinc = if x == 0.0 {
                omega / PI
            } else {
                (omega * x).sin() / (PI * x)
            };
            let ratio = x / middle;
            let window = bessel_i0(beta * (1.0 - ratio * ratio).max(0.0).sqrt()) / denominator;
            sinc * window
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    for tap in &mut taps {
        *tap /= sum;
    }
    taps.into_iter().map(|tap| tap as f32).collect()
}

/// The Kaiser window shape that gives a stopband attenuation.
fn kaiser_beta(attenuation_db: f64) -> f64 {
    if attenuation_db > 50.0 {
        0.1102 * (attenuation_db - 8.7)
    } else if attenuation_db >= 21.0 {
        0.5842 * (attenuation_db - 21.0).powf(0.4) + 0.078_86 * (attenuation_db - 21.0)
    } else {
        0.0
    }
}

/// The zeroth-order modified Bessel function of the first kind, by its power series.
fn bessel_i0(x: f64) -> f64 {
    let quarter = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..200 {
        term *= quarter / f64::from(k * k);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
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
}
