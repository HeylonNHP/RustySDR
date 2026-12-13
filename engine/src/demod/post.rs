//! What is done to one channel of audio after it is made: de-emphasis, the audio cuts, the
//! squelch, the tone control and the zero-tail gate.
//!
//! A mono receiver has one of these. A stereo one has two, which are given the same settings and
//! the same channel samples to measure, so they open and close together.

use messages::{AudioCut, DeEmphasis, DemodMode, Squelch, Tone, ZeroTail};
use num_complex::Complex32;

use super::squelch::SquelchGate;
use super::tail::ZeroTailGate;
use crate::dsp::deemphasis::Deemphasis;
use crate::dsp::speech_cut::SpeechCut;
use crate::dsp::tone::ToneFilter;

#[derive(Debug, Clone)]
pub(super) struct Post {
    mode: DemodMode,
    output_rate_hz: u32,
    intermediate_hz: f64,
    deemphasis: Deemphasis,
    cut: SpeechCut,
    squelch: SquelchGate,
    /// The squelch's threshold, whichever gate is applying it.
    threshold: Option<Squelch>,
    /// In place of the ordinary gate while there is one and the squelch is on.
    zero_tail: Option<Box<ZeroTailGate>>,
    tone: ToneFilter,
}

impl Post {
    pub(super) fn new(
        mode: DemodMode,
        de_emphasis: DeEmphasis,
        output_rate_hz: u32,
        intermediate_hz: f64,
    ) -> Self {
        Self {
            mode,
            output_rate_hz,
            intermediate_hz,
            deemphasis: Deemphasis::new(fm_only(mode, de_emphasis), f64::from(output_rate_hz)),
            cut: SpeechCut::new(f64::from(output_rate_hz)),
            squelch: SquelchGate::new(output_rate_hz),
            threshold: None,
            zero_tail: None,
            tone: ToneFilter::new(f64::from(output_rate_hz), tone_turn_hz(mode)),
        }
    }

    /// Treat `audio`, made from the `channel` samples.
    pub(super) fn process(&mut self, channel: &[Complex32], audio: &mut [f32]) {
        self.deemphasis.process(audio);
        // Before the squelch, so that nothing is left ringing after it closes.
        self.cut.process(audio);
        self.squelch.process(channel, audio);
        // Last but one, so that switched off the audio is exactly what the receiver made.
        self.tone.process(audio);
        // After the tone, so that closed is exactly silent.
        if let Some(gate) = &mut self.zero_tail {
            gate.process(channel, audio);
        }
    }

    /// The filter starts again from silence. It is FM's alone: in other modes there is none,
    /// whatever is asked.
    pub(super) fn set_de_emphasis(&mut self, de_emphasis: DeEmphasis) {
        self.deemphasis = Deemphasis::new(
            fm_only(self.mode, de_emphasis),
            f64::from(self.output_rate_hz),
        );
    }

    pub(super) fn set_cut(&mut self, cut: AudioCut) {
        self.cut.set(cut.high_pass, cut.low_pass);
    }

    pub(super) fn set_tone(&mut self, tone: Tone) {
        self.tone.set(tone.on, f32::from(tone.db()));
    }

    pub(super) fn set_squelch(&mut self, squelch: Option<Squelch>) {
        self.threshold = squelch;
        match &mut self.zero_tail {
            Some(gate) => {
                gate.set(squelch);
                // The ordinary gate only measures.
                self.squelch.set(None);
            },
            None => self.squelch.set(squelch),
        }
    }

    pub(super) fn set_zero_tail(&mut self, zero_tail: ZeroTail) {
        self.zero_tail = zero_tail.on.then(|| {
            // SSB's narrow channel needs longer to tell signal from noise.
            let window_seconds = match self.mode {
                DemodMode::FmWide => 0.002,
                DemodMode::FmNarrow | DemodMode::Am => 0.004,
                DemodMode::SsbUpper | DemodMode::SsbLower => 0.010,
            };
            Box::new(ZeroTailGate::new(
                self.intermediate_hz,
                self.output_rate_hz,
                f64::from(zero_tail.hold_ms()) / 1e3,
                window_seconds,
                f64::from(zero_tail.margin_ms()) / 1e3,
            ))
        });
        self.set_squelch(self.threshold);
    }

    /// What waits to be played was heard on another channel.
    pub(super) fn flush(&mut self) {
        if let Some(gate) = &mut self.zero_tail {
            gate.flush();
        }
    }

    pub(super) fn zero_tail_delay(&self) -> usize {
        match &self.zero_tail {
            Some(gate) if gate.is_on() => gate.delay(),
            _ => 0,
        }
    }

    pub(super) fn level_db(&self) -> Option<f32> {
        self.squelch.level_db()
    }

    pub(super) fn squelch_threshold_db(&self) -> Option<f32> {
        self.threshold.map(Squelch::db)
    }

    pub(super) fn squelch_open(&self) -> bool {
        match &self.zero_tail {
            Some(gate) if gate.is_on() => gate.is_open(),
            _ => self.squelch.is_open(),
        }
    }
}

fn fm_only(mode: DemodMode, de_emphasis: DeEmphasis) -> DeEmphasis {
    if mode.is_fm() {
        de_emphasis
    } else {
        DeEmphasis::Off
    }
}

/// Where the tone control's shelf is half way up: lower where the audio stops sooner.
fn tone_turn_hz(mode: DemodMode) -> f64 {
    match mode {
        DemodMode::FmWide | DemodMode::Am => 2_500.0,
        DemodMode::FmNarrow | DemodMode::SsbUpper | DemodMode::SsbLower => 1_500.0,
    }
}
