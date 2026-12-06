//! The two audio cuts (answers DI to DL): a high-pass that removes the sub-tones sent with FM,
//! and a low-pass that takes off treble hiss.
//!
//! The high-pass is a 7th-order Chebyshev type II filter. It is at least 30 dB down at and
//! below 254.1 Hz, the highest standard sub-tone, 3 dB down at 300 Hz and flat from about
//! 350 Hz. A smoother filter that is as far down at 254 Hz is not possible without
//! being much further from flat above. The low-pass is a 4th-order Butterworth, 3 dB down at
//! 3 kHz and 24 dB down at 6 kHz.
//!
//! Switching either on or off is cross-faded, so neither clicks. Off, once faded out, a cut
//! does not touch the audio at all.

use std::f64::consts::PI;

use num_complex::Complex64;

/// Where the high-pass is 3 dB down, and the lowest frequency it is fully effective up to.
pub const HIGH_PASS_HZ: f64 = 300.0;
/// The highest standard sub-tone, which the high-pass cuts by at least `HIGH_PASS_STOP_DB`.
pub const HIGH_PASS_STOP_HZ: f64 = 254.1;
/// How far down the high-pass is at and below `HIGH_PASS_STOP_HZ`.
pub const HIGH_PASS_STOP_DB: f64 = 30.0;
const HIGH_PASS_ORDER: u32 = 7;
/// Where the low-pass is 3 dB down.
pub const LOW_PASS_HZ: f64 = 3_000.0;
/// How long switching on or off takes.
const FADE_SECONDS: f64 = 0.01;

/// One second-order section, or a first-order one with `b2` and `a2` zero.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    /// Transposed direct form II.
    s: [f64; 2],
}

impl Biquad {
    fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, s: [0.0; 2] }
    }

    fn process(&mut self, input: f64) -> f64 {
        let out = self.b[0] * input + self.s[0];
        self.s[0] = self.b[1] * input - self.a[0] * out + self.s[1];
        self.s[1] = self.b[2] * input - self.a[1] * out;
        // Tiny leftovers after silence are very slow to work with on some processors.
        if out.abs() < 1e-20 {
            self.s = [0.0; 2];
            return 0.0;
        }
        out
    }

    fn reset(&mut self) {
        self.s = [0.0; 2];
    }

    /// The response at angular frequency `w` (radians a sample).
    #[cfg(test)]
    fn response(self, w: f64) -> Complex64 {
        let z1 = Complex64::from_polar(1.0, -w);
        let z2 = z1 * z1;
        (self.b[0] + self.b[1] * z1 + self.b[2] * z2) / (1.0 + self.a[0] * z1 + self.a[1] * z2)
    }
}

/// The sections of the high-pass at `rate_hz`.
fn high_pass_sections(rate_hz: f64) -> Vec<Biquad> {
    let n = f64::from(HIGH_PASS_ORDER);
    let epsilon = 1.0 / (10.0_f64.powf(HIGH_PASS_STOP_DB / 10.0) - 1.0).sqrt();
    let v0 = (1.0 / epsilon).asinh() / n;
    // The stopband edge, with the frequency warping of the bilinear transform allowed for.
    let edge = 2.0 * rate_hz * (PI * HIGH_PASS_STOP_HZ / rate_hz).tan();
    // A low-pass prototype with its stopband edge at 1 rad/s, turned into a high-pass by
    // s -> edge / s, then into a digital filter.
    let digital = |s: Complex64| (1.0 + s / (2.0 * rate_hz)) / (1.0 - s / (2.0 * rate_hz));
    let mut sections = Vec::new();
    for k in 1..=HIGH_PASS_ORDER / 2 {
        let theta = f64::from(2 * k - 1) * PI / (2.0 * n);
        let pole = 1.0 / Complex64::new(-v0.sinh() * theta.sin(), v0.cosh() * theta.cos());
        let zero = Complex64::new(0.0, 1.0 / theta.cos());
        let pole = digital(edge / pole);
        let zero = digital(edge / zero);
        sections.push(Biquad::new(
            [1.0, -2.0 * zero.re, zero.norm_sqr()],
            [-2.0 * pole.re, pole.norm_sqr()],
        ));
    }
    // The odd order's real pole, and the zero at DC that goes with it.
    let pole = digital(Complex64::new(-edge * v0.sinh(), 0.0)).re;
    sections.push(Biquad::new([1.0, -1.0, 0.0], [-pole, 0.0]));
    // Each section is made 1 at the highest frequency, so that the whole is flat there.
    for section in &mut sections {
        let gain = section.response_at_nyquist();
        section.b.iter_mut().for_each(|b| *b /= gain);
    }
    sections
}

impl Biquad {
    fn response_at_nyquist(self) -> f64 {
        (self.b[0] - self.b[1] + self.b[2]).abs() / (1.0 - self.a[0] + self.a[1]).abs()
    }
}

/// The sections of the low-pass at `rate_hz`.
fn low_pass_sections(rate_hz: f64) -> Vec<Biquad> {
    let w = 2.0 * PI * LOW_PASS_HZ / rate_hz;
    let (sin, cos) = w.sin_cos();
    // The two Q values of a 4th-order Butterworth.
    [
        1.0 / (2.0 * (PI / 8.0).cos()),
        1.0 / (2.0 * (3.0 * PI / 8.0).cos()),
    ]
    .into_iter()
    .map(|q| {
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Biquad::new(
            [
                (1.0 - cos) / 2.0 / a0,
                (1.0 - cos) / a0,
                (1.0 - cos) / 2.0 / a0,
            ],
            [-2.0 * cos / a0, (1.0 - alpha) / a0],
        )
    })
    .collect()
}

/// One cut: its sections and how far it is faded in.
#[derive(Debug, Clone)]
struct Cut {
    sections: Vec<Biquad>,
    on: bool,
    /// How much of the output is the filtered audio.
    mix: f64,
}

impl Cut {
    fn new(sections: Vec<Biquad>) -> Self {
        Self {
            sections,
            on: false,
            mix: 0.0,
        }
    }

    fn set(&mut self, on: bool, started: bool) {
        if !started {
            self.mix = if on { 1.0 } else { 0.0 };
        } else if on && !self.on && self.mix <= 0.0 {
            // Coming on again from fully off: with nothing left from before.
            self.sections.iter_mut().for_each(Biquad::reset);
        }
        self.on = on;
    }

    fn process(&mut self, audio: &mut [f32], fade: f64) {
        if !self.on && self.mix <= 0.0 {
            return;
        }
        for sample in audio {
            let wanted = if self.on { 1.0 } else { 0.0 };
            self.mix += (wanted - self.mix).clamp(-fade, fade);
            let input = f64::from(*sample);
            let filtered = self
                .sections
                .iter_mut()
                .fold(input, |signal, section| section.process(signal));
            *sample = (input + self.mix * (filtered - input)) as f32;
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpeechCut {
    high_pass: Cut,
    low_pass: Cut,
    fade: f64,
    /// Whether any audio has passed: before then, settings apply at once.
    started: bool,
}

impl SpeechCut {
    /// Both cuts off, for audio at `rate_hz`.
    pub fn new(rate_hz: f64) -> Self {
        Self {
            high_pass: Cut::new(high_pass_sections(rate_hz)),
            low_pass: Cut::new(low_pass_sections(rate_hz)),
            fade: 1.0 / (FADE_SECONDS * rate_hz),
            started: false,
        }
    }

    /// Switch the two cuts.
    pub fn set(&mut self, high_pass: bool, low_pass: bool) {
        self.high_pass.set(high_pass, self.started);
        self.low_pass.set(low_pass, self.started);
    }

    pub fn process(&mut self, audio: &mut [f32]) {
        self.started |= !audio.is_empty();
        self.high_pass.process(audio, self.fade);
        self.low_pass.process(audio, self.fade);
    }
}

#[cfg(test)]
mod tests;
