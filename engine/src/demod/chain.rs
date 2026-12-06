//! The receive chain every mode shares: shift to the VFO, filter and decimate, detect,
//! resample, then treat the audio.

use messages::{
    AgcSpeed, AmDetector, AudioCut, CarrierLock, ChannelWidth, DeEmphasis, DemodMode, SampleRate,
    Squelch, Tone, ZeroTail,
};
use num_complex::Complex32;

use super::am::AmDemod;
use super::fm::Discriminator;
use super::squelch::SquelchGate;
use super::ssb::{self, SsbDemod};
use super::tail::ZeroTailGate;
use super::{AUDIO_RATE_HZ, DemodError, peak_deviation_hz, plan_rates, usable_width_hz};
use crate::dsp::decimate::Decimator;
use crate::dsp::deemphasis::Deemphasis;
use crate::dsp::design::{STOPBAND_DB, lowpass};
use crate::dsp::fir::OverlapAdd;
use crate::dsp::mixer::Mixer;
use crate::dsp::resample::Resampler;
use crate::dsp::speech_cut::SpeechCut;
use crate::dsp::tone::ToneFilter;

/// Audio bandwidth of broadcast FM, in hertz.
const WIDE_AUDIO_HZ: f64 = 15_000.0;
/// Narrow-FM audio is kept to this fraction of the channel width.
const NARROW_AUDIO_FRACTION: f64 = 0.3;
/// The audio filter is 60 dB down from here at most, so the 19 kHz stereo pilot of a broadcast
/// station is removed. Wide FM stops here; narrow FM stops a little above its own pass edge.
const AUDIO_STOP_HZ: f64 = 18_500.0;
/// How far above its pass edge the narrow audio filter stops.
const NARROW_STOP_RATIO: f64 = 1.3;
/// The channel filter's transition band, as a fraction of the channel width. Narrower costs more
/// taps but rejects a neighbouring channel better: at 0.25 a 12.5 kHz receiver was captured by a
/// neighbour 20 dB stronger, at 0.15 it holds to about 26 dB (25 kHz holds to about 36 dB).
const CHANNEL_TRANSITION: f64 = 0.15;

/// The most a filter after decimation may hold back, in seconds.
const MOST_BLOCK_SECONDS: f64 = 0.03;

/// What turns the channel's samples into audio, one variant to a kind of modulation.
#[derive(Debug)]
enum Detector {
    Fm(Discriminator),
    Am(Box<AmDemod>),
    Ssb(Box<SsbDemod>),
}

impl Detector {
    fn process(&mut self, channel: &[Complex32], out: &mut Vec<f32>) {
        match self {
            Self::Fm(discriminator) => discriminator.process(channel, out),
            Self::Am(am) => am.process(channel, out),
            Self::Ssb(ssb) => ssb.process(channel, out),
        }
    }
}

/// Recovers audio from one channel in a stream of complex samples.
///
/// Changing the mode, channel width or sample rate means building a new one. The VFO offset and
/// the de-emphasis can change while it runs.
#[derive(Debug)]
pub struct Demodulator {
    rate_hz: u32,
    width_hz: u32,
    output_rate_hz: u32,
    mode: DemodMode,
    intermediate_hz: f64,
    /// How far from the dial frequency the channel's middle is: nothing except in SSB.
    middle_hz: f64,
    mixer: Mixer,
    decimator: Option<Decimator>,
    channel: OverlapAdd,
    detector: Detector,
    resampler: Resampler,
    deemphasis: Deemphasis,
    squelch: SquelchGate,
    /// The squelch's threshold, whichever gate is applying it.
    threshold: Option<Squelch>,
    /// In place of the ordinary gate while there is one and the squelch is on.
    zero_tail: Option<Box<ZeroTailGate>>,
    tone: ToneFilter,
    cut: SpeechCut,
    shifted: Vec<Complex32>,
    decimated: Vec<Complex32>,
    filtered: Vec<Complex32>,
    baseband: Vec<f32>,
}

impl Demodulator {
    /// Build the chain for one channel, with audio at [`AUDIO_RATE_HZ`].
    ///
    /// `offset_hz` is how far the channel sits above the radio's centre frequency.
    pub fn new(
        sample_rate: SampleRate,
        mode: DemodMode,
        width: ChannelWidth,
        de_emphasis: DeEmphasis,
        offset_hz: i64,
    ) -> Result<Self, DemodError> {
        Self::with_output_rate(
            sample_rate,
            mode,
            width,
            de_emphasis,
            offset_hz,
            AUDIO_RATE_HZ,
        )
    }

    /// Build the chain with audio at `output_rate_hz`, the rate of the sound device, so no later
    /// stage has to resample. The audio filter is held below the output's Nyquist frequency.
    pub fn with_output_rate(
        sample_rate: SampleRate,
        mode: DemodMode,
        width: ChannelWidth,
        de_emphasis: DeEmphasis,
        offset_hz: i64,
        output_rate_hz: u32,
    ) -> Result<Self, DemodError> {
        let rate_hz = sample_rate.hz();
        let width_hz = f64::from(usable_width_hz(rate_hz, width.hz()));
        let rates = plan_rates(sample_rate, width)?;
        let intermediate_hz = f64::from(rates.intermediate_hz);
        check_offset(offset_hz, rate_hz, width.hz())?;

        // Before decimating, reject what would fold into the channel: everything from the
        // intermediate rate less half the channel upward.
        let decimator = (rates.decimation > 1).then(|| {
            let pass = width_hz / 2.0;
            let stop = intermediate_hz - pass;
            let taps = lowpass(
                f64::midpoint(pass, stop),
                stop - pass,
                f64::from(rate_hz),
                STOPBAND_DB,
            );
            Decimator::new(taps, rates.decimation as usize)
        });
        // The channel filter passes the whole channel and is down 60 dB a little beyond it:
        // sooner still if the intermediate rate ends first.
        let (transition, stop_db) = if mode.is_ssb() {
            (ssb::TRANSITION_HZ, ssb::STOP_DB)
        } else {
            (width_hz * CHANNEL_TRANSITION, STOPBAND_DB)
        };
        let transition = transition.min((intermediate_hz - width_hz) / 2.0);
        let middle_hz = ssb::middle_hz(mode, width_hz);
        let most_block = (intermediate_hz * MOST_BLOCK_SECONDS) as usize;
        let channel = OverlapAdd::with_block_limit(
            &lowpass(
                width_hz / 2.0 + transition / 2.0,
                transition,
                intermediate_hz,
                stop_db,
            ),
            most_block,
        );
        let nyquist_hz = f64::from(output_rate_hz) / 2.0;
        let (audio_hz, audio_stop_hz) = match mode {
            DemodMode::FmWide => (WIDE_AUDIO_HZ, AUDIO_STOP_HZ),
            DemodMode::FmNarrow => {
                let pass = (width_hz * NARROW_AUDIO_FRACTION).min(WIDE_AUDIO_HZ);
                (pass, (pass * NARROW_STOP_RATIO).min(AUDIO_STOP_HZ))
            },
            // AM audio reaches half the channel's width.
            DemodMode::Am => {
                let pass = (width_hz / 2.0).min(WIDE_AUDIO_HZ);
                (pass, (pass * NARROW_STOP_RATIO).min(AUDIO_STOP_HZ))
            },
            // SSB audio reaches the far edge of the sideband.
            DemodMode::SsbUpper | DemodMode::SsbLower => {
                let pass = (ssb::LOW_EDGE_HZ + width_hz).min(WIDE_AUDIO_HZ);
                (pass, (pass * NARROW_STOP_RATIO).min(AUDIO_STOP_HZ))
            },
        };
        // A low output rate cannot hold the full audio band: keep a margin below its Nyquist.
        let audio_stop_hz = audio_stop_hz.min(nyquist_hz * 0.95);
        let audio_hz = audio_hz.min(audio_stop_hz * 0.8);
        let resampler = Resampler::new(
            rates.intermediate_hz,
            output_rate_hz,
            audio_hz,
            audio_stop_hz,
        )?;
        Ok(Self {
            rate_hz,
            width_hz: width.hz(),
            output_rate_hz,
            mode,
            intermediate_hz,
            middle_hz,
            mixer: Mixer::new(f64::from(rate_hz), offset_hz as f64 + middle_hz),
            decimator,
            channel,
            detector: match peak_deviation_hz(mode, width) {
                Some(deviation_hz) => {
                    Detector::Fm(Discriminator::new(intermediate_hz, deviation_hz))
                },
                None if mode.is_ssb() => Detector::Ssb(Box::new(SsbDemod::new(
                    AgcSpeed::default(),
                    intermediate_hz,
                    middle_hz,
                ))),
                None => Detector::Am(Box::new(AmDemod::new(
                    AmDetector::default(),
                    intermediate_hz,
                    width_hz,
                    most_block,
                ))),
            },
            resampler,
            deemphasis: Deemphasis::new(fm_only(mode, de_emphasis), f64::from(output_rate_hz)),
            squelch: SquelchGate::new(output_rate_hz),
            threshold: None,
            zero_tail: None,
            tone: ToneFilter::new(f64::from(output_rate_hz), tone_turn_hz(mode)),
            cut: SpeechCut::new(f64::from(output_rate_hz)),
            shifted: Vec::new(),
            decimated: Vec::new(),
            filtered: Vec::new(),
            baseband: Vec::new(),
        })
    }

    /// Move to another channel in the same capture. Nothing is rebuilt, and the audio carries on.
    pub fn set_offset(&mut self, offset_hz: i64) -> Result<(), DemodError> {
        check_offset(offset_hz, self.rate_hz, self.width_hz)?;
        // What waits to be played was heard on the old channel.
        if let Some(gate) = &mut self.zero_tail {
            gate.flush();
        }
        self.mixer.set_offset(offset_hz as f64 + self.middle_hz);
        Ok(())
    }

    /// Change the de-emphasis. The filter starts again from silence. It is FM's alone: in other
    /// modes there is none, whatever is asked.
    pub fn set_de_emphasis(&mut self, de_emphasis: DeEmphasis) {
        let de_emphasis = fm_only(self.mode, de_emphasis);
        self.deemphasis = Deemphasis::new(de_emphasis, f64::from(self.output_rate_hz));
    }

    /// Choose how AM is detected; it does nothing in other modes. This allocates, so do it
    /// where the demodulator is built.
    pub fn set_am_detector(&mut self, detector: AmDetector) {
        if self.mode == DemodMode::Am {
            let width_hz = f64::from(usable_width_hz(self.rate_hz, self.width_hz));
            let most_block = (self.intermediate_hz * MOST_BLOCK_SECONDS) as usize;
            self.detector = Detector::Am(Box::new(AmDemod::new(
                detector,
                self.intermediate_hz,
                width_hz,
                most_block,
            )));
        }
    }

    /// Choose how fast SSB's automatic gain recovers; it does nothing in other modes. This
    /// allocates, so do it where the demodulator is built.
    pub fn set_agc_speed(&mut self, speed: AgcSpeed) {
        if self.mode.is_ssb() {
            self.detector = Detector::Ssb(Box::new(SsbDemod::new(
                speed,
                self.intermediate_hz,
                self.middle_hz,
            )));
        }
    }

    /// How a synchronous AM detector is getting on, if there is one.
    pub fn carrier_lock(&self) -> Option<CarrierLock> {
        match &self.detector {
            Detector::Am(am) => am.carrier(),
            Detector::Fm(_) | Detector::Ssb(_) => None,
        }
    }

    /// Set the audio cuts. They take effect on the next block, without a click.
    pub fn set_cut(&mut self, cut: AudioCut) {
        self.cut.set(cut.high_pass, cut.low_pass);
    }

    /// Set the tone control. It takes effect on the next block, without a click.
    pub fn set_tone(&mut self, tone: Tone) {
        self.tone.set(tone.on, f32::from(tone.db()));
    }

    /// Set the squelch, or `None` for off. It takes effect on the next block, or with the
    /// zero tail once the delayed audio gets there.
    pub fn set_squelch(&mut self, squelch: Option<Squelch>) {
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

    /// Switch the zero-tail squelch, which plays the audio late. This allocates, and places the
    /// gate on the audio's timeline, so do it where the demodulator is built, before any audio.
    pub fn set_zero_tail(&mut self, zero_tail: ZeroTail) {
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

    /// How many samples late the audio is made by the zero-tail squelch, as it is set now.
    pub fn zero_tail_delay(&self) -> usize {
        match &self.zero_tail {
            Some(gate) if gate.is_on() => gate.delay(),
            _ => 0,
        }
    }

    /// The channel's power at the last block, in dB below full scale: the number the squelch
    /// threshold is compared with.
    pub fn channel_level_db(&self) -> Option<f32> {
        self.squelch.level_db()
    }

    /// Whether the squelch is passing audio now.
    pub fn squelch_open(&self) -> bool {
        match &self.zero_tail {
            Some(gate) if gate.is_on() => gate.is_open(),
            _ => self.squelch.is_open(),
        }
    }

    /// Demodulate a block and append the audio to `audio`.
    ///
    /// Audio is at the output rate ([`AUDIO_RATE_HZ`] unless built with another), and 1.0 is a swing of the full peak deviation. A little
    /// arrives late: the filters hold back some samples, so a short block can give no audio.
    pub fn process(&mut self, input: &[Complex32], audio: &mut Vec<f32>) {
        self.shifted.clear();
        self.shifted.extend_from_slice(input);
        self.mixer.process(&mut self.shifted);

        self.decimated.clear();
        let channel_input = match &mut self.decimator {
            Some(decimator) => {
                decimator.process(&self.shifted, &mut self.decimated);
                &self.decimated
            },
            None => &self.shifted,
        };
        self.filtered.clear();
        self.channel.process(channel_input, &mut self.filtered);

        self.baseband.clear();
        self.detector.process(&self.filtered, &mut self.baseband);

        let start = audio.len();
        self.resampler.process(&self.baseband, audio);
        self.deemphasis.process(&mut audio[start..]);
        // Before the squelch, so that nothing is left ringing after it closes.
        self.cut.process(&mut audio[start..]);
        self.squelch.process(&self.filtered, &mut audio[start..]);
        // Last, so that switched off the audio is exactly what the receiver made.
        self.tone.process(&mut audio[start..]);
        // After the tone, so that closed is exactly silent.
        if let Some(gate) = &mut self.zero_tail {
            gate.process(&self.filtered, &mut audio[start..]);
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

/// Check that a channel `width_hz` wide, `offset_hz` above the centre, lies inside the band the
/// radio captures at `rate_hz`.
pub fn check_offset(offset_hz: i64, rate_hz: u32, width_hz: u32) -> Result<(), DemodError> {
    // The whole channel has to sit inside the captured band.
    let reach = offset_hz.unsigned_abs() + u64::from(usable_width_hz(rate_hz, width_hz)) / 2;
    if reach > u64::from(rate_hz) / 2 {
        return Err(DemodError::OffsetOutOfBand {
            offset_hz,
            width_hz,
            rate_hz,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
