//! Helpers for the tests of the signal blocks.

use std::f64::consts::TAU;

use num_complex::Complex32;

/// A complex tone: `amplitude` at `frequency_hz`, sampled at `rate_hz`, starting at sample `start`.
pub(crate) fn tone(
    frequency_hz: f64,
    rate_hz: f64,
    amplitude: f32,
    start: usize,
    len: usize,
) -> Vec<Complex32> {
    (start..start + len)
        .map(|n| {
            let angle = TAU * frequency_hz * n as f64 / rate_hz;
            Complex32::new(angle.cos() as f32, angle.sin() as f32) * amplitude
        })
        .collect()
}

/// A real tone, like [`tone`].
pub(crate) fn real_tone(
    frequency_hz: f64,
    rate_hz: f64,
    amplitude: f32,
    start: usize,
    len: usize,
) -> Vec<f32> {
    tone(frequency_hz, rate_hz, amplitude, start, len)
        .iter()
        .map(|sample| sample.re)
        .collect()
}

/// The size of a complex signal's component at `frequency_hz`, found by correlating with a tone.
///
/// For a tone of amplitude `a` at that frequency this returns `a`, provided the signal spans
/// whole cycles or enough of them for the error to be small.
pub(crate) fn component(samples: &[Complex32], frequency_hz: f64, rate_hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, sample) in samples.iter().enumerate() {
        let angle = -TAU * frequency_hz * n as f64 / rate_hz;
        let (sin, cos) = angle.sin_cos();
        re += f64::from(sample.re) * cos - f64::from(sample.im) * sin;
        im += f64::from(sample.re) * sin + f64::from(sample.im) * cos;
    }
    re.hypot(im) / samples.len() as f64
}

/// The size of a real signal's component at `frequency_hz`; a real tone of amplitude `a` gives
/// `a / 2` because half of it is at the negative frequency.
pub(crate) fn real_component(samples: &[f32], frequency_hz: f64, rate_hz: f64) -> f64 {
    let complex: Vec<Complex32> = samples.iter().map(|&s| Complex32::new(s, 0.0)).collect();
    component(&complex, frequency_hz, rate_hz)
}

/// Deterministic noise in -1.0..1.0, so the tests need no random-number crate.
pub(crate) fn noise(len: usize, seed: u64) -> Vec<f32> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 40) as f32 / (1_u64 << 23) as f32) - 1.0
        })
        .collect()
}
