//! The zero-tail squelch: the audio is played late, so that it can be cut where the signal was
//! lost, before the burst of noise, and a dropout the signal comes back from is played through
//! (answers DE to DH in `docs/DSP_ARCH_DECISIONS.md`).
//!
//! The channel's power is measured in short windows. Every window at or above the threshold is
//! placed on the audio's own timeline. Windows no further apart than the hold time are one
//! transmission, played from its first window up to a little before its last one. Elsewhere the
//! audio is exactly zero.
//!
//! The filters after the level measurement only ever make the audio later than the samples they
//! came from, so cutting at the time measured cuts no later than the signal was lost.

use std::collections::VecDeque;

use messages::Squelch;
use num_complex::Complex32;

/// How long the audio takes to fade in or out.
const FADE_SECONDS: f64 = 0.002;
/// How long the start of a transmission is left silent, and then how long it takes to fade in.
/// When a carrier appears, the demodulator and the filters after it give a loud click for a few
/// milliseconds, which dies away within about 25 ms.
const ONSET_MUTE_SECONDS: f64 = 0.020;
const ONSET_FADE_SECONDS: f64 = 0.008;
/// Transmissions that can be waiting in the delay at once. They are at least the shortest hold
/// time apart, so far fewer ever do.
const MOST_SEGMENTS: usize = 8;

/// A transmission, in places on the audio's timeline.
#[derive(Debug, Clone, Copy)]
struct Segment {
    /// The start of its first window.
    from: u64,
    /// The start and end of its last window so far.
    last_from: u64,
    last_to: u64,
}

#[derive(Debug, Clone)]
pub(super) struct ZeroTailGate {
    /// The threshold as a mean power, or `None` while the squelch is off.
    threshold: Option<f32>,
    /// Channel samples in a window, and the one being filled.
    window: u32,
    sum: f32,
    filled: u32,
    /// Channel samples measured since the start, and audio samples taken in.
    measured: u64,
    taken: u64,
    /// Audio samples to a channel sample.
    ratio: f64,
    hold: u64,
    margin: u64,
    fade: u64,
    onset_mute: u64,
    onset_fade: u64,
    /// The audio waiting: always `delay` samples between calls.
    line: VecDeque<f32>,
    delay: usize,
    segments: VecDeque<Segment>,
    open: bool,
}

impl ZeroTailGate {
    /// For channel samples at `channel_hz` and the audio made from them at `audio_hz`, both
    /// counted from now. `window_seconds` is how finely the level is measured, and
    /// `margin_seconds` is how much is cut before the window the signal was last in, as well as
    /// that window.
    pub(super) fn new(
        channel_hz: f64,
        audio_hz: u32,
        hold_seconds: f64,
        window_seconds: f64,
        margin_seconds: f64,
    ) -> Self {
        let rate = f64::from(audio_hz);
        let audio = |seconds: f64| (seconds * rate).round() as u64;
        let window = (window_seconds * channel_hz).round().max(1.0) as u32;
        let ratio = rate / channel_hz;
        let window_audio = (f64::from(window) * ratio).ceil() as u64;
        let hold = audio(hold_seconds);
        let margin = audio(margin_seconds);
        let fade = audio(FADE_SECONDS).max(1);
        let onset_mute = audio(ONSET_MUTE_SECONDS);
        let onset_fade = audio(ONSET_FADE_SECONDS).max(1);
        // Long enough that a signal that comes back in time is known of before the cut it
        // undoes is reached.
        let delay = (hold + margin + fade + 2 * window_audio) as usize;
        let mut line = VecDeque::with_capacity(delay + 1);
        line.resize(delay, 0.0);
        Self {
            threshold: None,
            window,
            sum: 0.0,
            filled: 0,
            measured: 0,
            taken: 0,
            ratio,
            hold,
            margin,
            fade,
            onset_mute,
            onset_fade,
            line,
            delay,
            segments: VecDeque::with_capacity(MOST_SEGMENTS),
            open: false,
        }
    }

    /// Set the threshold, or `None` for off. Off passes the audio at once and undelayed; on
    /// again it starts closed.
    pub(super) fn set(&mut self, squelch: Option<Squelch>) {
        let threshold = squelch.map(|squelch| 10.0_f32.powf(squelch.db() / 10.0));
        if self.threshold.is_none() || threshold.is_none() {
            self.flush();
        }
        self.threshold = threshold;
    }

    /// How late the audio is while the squelch is on, in samples.
    pub(super) fn delay(&self) -> usize {
        self.delay
    }

    pub(super) fn is_on(&self) -> bool {
        self.threshold.is_some()
    }

    /// Whether the audio being given out now is let through.
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// Drop what is waiting, which belongs to another channel.
    pub(super) fn flush(&mut self) {
        self.line.iter_mut().for_each(|sample| *sample = 0.0);
        self.segments.clear();
        self.open = false;
    }

    /// Measure the channel's samples, and replace the audio made from them with the audio due
    /// now. As many samples come out as go in.
    pub(super) fn process(&mut self, channel: &[Complex32], audio: &mut [f32]) {
        // All of the levels first: the further ahead of the audio they are, the better.
        for sample in channel {
            self.sum += sample.norm_sqr();
            self.filled += 1;
            self.measured += 1;
            if self.filled == self.window {
                self.judge(self.sum / self.window as f32);
                self.sum = 0.0;
                self.filled = 0;
            }
        }
        if !self.is_on() {
            self.taken += audio.len() as u64;
            return;
        }
        for sample in audio {
            self.line.push_back(*sample);
            let due = self.line.pop_front().unwrap_or(0.0);
            // Where the sample given out sits; before the start there is only silence.
            let place = self.taken.checked_sub(self.delay as u64);
            self.taken += 1;
            let gain = place.map_or(0.0, |place| self.gain(place));
            self.open = gain > 0.0;
            *sample = if self.open { due * gain } else { 0.0 };
        }
    }

    /// Take note of a window that has just ended.
    fn judge(&mut self, power: f32) {
        if self.threshold.is_none_or(|threshold| power < threshold) {
            return;
        }
        let place = |sample: u64| (sample as f64 * self.ratio) as u64;
        let from = place(self.measured - u64::from(self.window));
        let to = place(self.measured);
        match self.segments.back_mut() {
            Some(last) if from.saturating_sub(last.last_to) <= self.hold => {
                last.last_from = from;
                last.last_to = to;
            },
            _ => {
                if self.segments.len() == MOST_SEGMENTS {
                    self.segments.pop_front();
                }
                self.segments.push_back(Segment {
                    from,
                    last_from: from,
                    last_to: to,
                });
            },
        }
    }

    /// How much of the audio at `place` is let through. Places only ever go forward.
    fn gain(&mut self, place: u64) -> f32 {
        let margin = self.margin;
        let cut = |segment: &Segment| segment.last_from.saturating_sub(margin);
        while self.segments.len() > 1 && self.segments.front().is_some_and(|s| place >= cut(s)) {
            self.segments.pop_front();
        }
        let Some(segment) = self.segments.front() else {
            return 0.0;
        };
        let end = cut(segment);
        let start = segment.from + self.onset_mute;
        if place < start || place >= end {
            return 0.0;
        }
        let coming_in = (place - start + 1) as f32 / self.onset_fade as f32;
        let going_out = (end - place) as f32 / self.fade as f32;
        coming_in.min(going_out).min(1.0)
    }
}

#[cfg(test)]
mod tests;
