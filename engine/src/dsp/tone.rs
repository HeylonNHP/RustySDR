//! The tone control: a shelf that raises or lowers the high notes (answers CZ and DA).
//!
//! It is the high shelf of the "Audio EQ Cookbook" (R. Bristow-Johnson). Moves of the dial are
//! eased in and switching it is cross-faded, so neither clicks. Off, once faded out, it does
//! not touch the audio at all.

use std::f64::consts::TAU;

/// How steeply the shelf turns; 0.5 is gentle.
const SLOPE: f64 = 0.5;
/// How long a move of the dial takes to be mostly there.
const EASE_SECONDS: f64 = 0.02;
/// How long switching on or off takes.
const FADE_SECONDS: f64 = 0.01;
/// How often the filter is worked out again while the dial's value is moving.
const EVERY: usize = 32;

/// Direct form I, which keeps its past inputs and outputs, so the filter can be changed under
/// way without a jump.
#[derive(Debug, Default, Clone, Copy)]
struct Shelf {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Shelf {
    fn design(&mut self, db: f64, turn_hz: f64, rate_hz: f64) {
        let big = 10.0_f64.powf(db / 40.0);
        let w = TAU * turn_hz / rate_hz;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / 2.0 * ((big + 1.0 / big) * (1.0 / SLOPE - 1.0) + 2.0).sqrt();
        let k = 2.0 * big.sqrt() * alpha;
        let a0 = (big + 1.0) - (big - 1.0) * cos + k;
        self.b = [
            big * ((big + 1.0) + (big - 1.0) * cos + k) / a0,
            -2.0 * big * ((big - 1.0) + (big + 1.0) * cos) / a0,
            big * ((big + 1.0) + (big - 1.0) * cos - k) / a0,
        ];
        self.a = [
            2.0 * ((big - 1.0) - (big + 1.0) * cos) / a0,
            ((big + 1.0) - (big - 1.0) * cos - k) / a0,
        ];
    }

    fn process(&mut self, input: f64) -> f64 {
        let out = self.b[0] * input + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        // Tiny leftovers after silence are very slow to work with on some processors.
        let out = if out.abs() < 1e-20 { 0.0 } else { out };
        self.x = [input, self.x[0]];
        self.y = [out, self.y[0]];
        out
    }
}

#[derive(Debug, Clone)]
pub struct ToneFilter {
    rate_hz: f64,
    turn_hz: f64,
    shelf: Shelf,
    /// The boost asked for and the one in use, in decibels.
    target_db: f64,
    db: f64,
    on: bool,
    /// How much of the output is the filtered audio.
    mix: f64,
    /// Whether any audio has passed: before then, settings apply at once.
    started: bool,
}

impl ToneFilter {
    /// A control that is off. `turn_hz` is where the shelf is half way up.
    pub fn new(rate_hz: f64, turn_hz: f64) -> Self {
        Self {
            rate_hz,
            turn_hz,
            shelf: Shelf::default(),
            target_db: 0.0,
            db: 0.0,
            on: false,
            mix: 0.0,
            started: false,
        }
    }

    /// Switch it, and set how much the high notes are raised (or, negative, lowered).
    pub fn set(&mut self, on: bool, db: f32) {
        self.on = on;
        self.target_db = f64::from(db);
        if !self.started {
            self.db = self.target_db;
            self.mix = if on { 1.0 } else { 0.0 };
        } else if self.mix <= 0.0 {
            // Coming on again: from the setting itself, with nothing left from before.
            self.db = self.target_db;
            self.shelf = Shelf::default();
        }
        self.shelf.design(self.db, self.turn_hz, self.rate_hz);
    }

    pub fn process(&mut self, audio: &mut [f32]) {
        self.started |= !audio.is_empty();
        if !self.on && self.mix <= 0.0 {
            return;
        }
        let ease = 1.0 - (-(EVERY as f64) / (EASE_SECONDS * self.rate_hz)).exp();
        let fade = 1.0 / (FADE_SECONDS * self.rate_hz);
        for chunk in audio.chunks_mut(EVERY) {
            if (self.db - self.target_db).abs() > 0.0 {
                self.db += ease * (self.target_db - self.db);
                if (self.db - self.target_db).abs() < 0.01 {
                    self.db = self.target_db;
                }
                self.shelf.design(self.db, self.turn_hz, self.rate_hz);
            }
            for sample in chunk {
                let wanted = if self.on { 1.0 } else { 0.0 };
                self.mix += (wanted - self.mix).clamp(-fade, fade);
                if !self.on && self.mix <= 0.0 {
                    // Faded out: the rest is left as it is.
                    continue;
                }
                let input = f64::from(*sample);
                let filtered = self.shelf.process(input);
                *sample = (input + self.mix * (filtered - input)) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests;
