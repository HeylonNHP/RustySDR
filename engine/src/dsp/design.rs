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
mod tests;
