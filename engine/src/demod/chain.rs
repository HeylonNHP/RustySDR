//! The receive chain every mode shares: shift to the VFO, filter and decimate, detect,
//! resample, then treat the audio.

use messages::{
    AgcSpeed, AmDetector, AudioCut, CarrierLock, ChannelWidth, DeEmphasis, DemodMode,
    NoiseBlanking, NoiseReduction, SampleRate, Squelch, StereoMode, StereoThreshold, Tone,
    ZeroTail,
};
use num_complex::Complex32;

use super::am::AmDemod;
use super::fm::{ClickSuppressor, Discriminator};
use super::post::Post;
use super::reduction::Reduction;
use super::ssb::{self, SsbDemod};
use super::stereo::{StereoDecoder, width_fits_stereo};
use super::{
    AUDIO_RATE_HZ, DemodError, ModelFolder, peak_deviation_hz, plan_rates, usable_width_hz,
};
use crate::dsp::blanker::NoiseBlanker;
use crate::dsp::decimate::Decimator;
use crate::dsp::denoiser::Denoiser;
use crate::dsp::design::{STOPBAND_DB, lowpass};
use crate::dsp::fir::OverlapAdd;
use crate::dsp::mixer::Mixer;
use crate::dsp::resample::Resampler;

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
    fn process(
        &mut self,
        channel: &[Complex32],
        out: &mut Vec<f32>,
        reducer: Option<&mut dyn Denoiser>,
    ) {
        // SSB reduces the noise itself, ahead of its gain; the others' audio is reduced here.
        let start = out.len();
        match self {
            Self::Fm(discriminator) => discriminator.process(channel, out),
            Self::Am(am) => am.process(channel, out),
            Self::Ssb(ssb) => return ssb.process(channel, out, reducer),
        }
        if let Some(reducer) = reducer {
            reducer.process(&mut out[start..]);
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
    /// Where the noise-reduction model is kept.
    models: ModelFolder,
    /// How far from the dial frequency the channel's middle is: nothing except in SSB.
    middle_hz: f64,
    /// Mutes impulse noise in the radio's samples, when it is on.
    blanker: Option<NoiseBlanker>,
    mixer: Mixer,
    decimator: Option<Decimator>,
    channel: OverlapAdd,
    detector: Detector,
    /// Patches the sharp noise clicks of a weak wide-FM signal.
    clicks: Option<ClickSuppressor>,
    /// Noise reduction, when it is on.
    noise: Option<Box<Reduction>>,
    resampler: Resampler,
    /// Treats the audio; the left channel's, or the only one.
    post: Post,
    /// The right channel's, while decoding stereo.
    right_post: Option<Post>,
    stereo: Option<Box<StereoDecoder>>,
    /// The right channel's audio from the last block, while decoding stereo.
    right_audio: Vec<f32>,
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
            blanker: None,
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
            clicks: (mode == DemodMode::FmWide).then(ClickSuppressor::new),
            noise: None,
            models: ModelFolder::none(),
            resampler,
            post: Post::new(mode, de_emphasis, output_rate_hz, intermediate_hz),
            right_post: None,
            stereo: None,
            right_audio: Vec::new(),
            shifted: Vec::new(),
            decimated: Vec::new(),
            filtered: Vec::new(),
            baseband: Vec::new(),
        })
    }

    /// Move to another channel in the same capture. Nothing is rebuilt, and the audio carries on.
    pub fn set_offset(&mut self, offset_hz: i64) -> Result<(), DemodError> {
        check_offset(offset_hz, self.rate_hz, self.width_hz)?;
        self.post.flush();
        if let Some(post) = &mut self.right_post {
            post.flush();
        }
        // A new station starts as mono, until its pilot is found.
        if let Some(stereo) = &mut self.stereo {
            stereo.reset();
        }
        self.mixer.set_offset(offset_hz as f64 + self.middle_hz);
        Ok(())
    }

    /// Change the de-emphasis. The filter starts again from silence.
    pub fn set_de_emphasis(&mut self, de_emphasis: DeEmphasis) {
        self.each_post(|post| post.set_de_emphasis(de_emphasis));
    }

    fn each_post(&mut self, mut change: impl FnMut(&mut Post)) {
        change(&mut self.post);
        if let Some(post) = &mut self.right_post {
            change(post);
        }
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
        self.each_post(|post| post.set_cut(cut));
    }

    /// Set the tone control. It takes effect on the next block, without a click.
    pub fn set_tone(&mut self, tone: Tone) {
        self.each_post(|post| post.set_tone(tone));
    }

    /// Set the impulse noise blanker. Switching it on allocates a few dozen samples; changing
    /// how loud a spike must be does not, and has no gap. It works in every mode.
    pub fn set_noise_blanking(&mut self, blanking: NoiseBlanking) {
        if !blanking.on {
            self.blanker = None;
            return;
        }
        let times = f32::from(blanking.times());
        match &mut self.blanker {
            Some(blanker) => blanker.set_times(times),
            None => self.blanker = Some(NoiseBlanker::new(f64::from(self.rate_hz), times)),
        }
    }

    /// Say where the noise-reduction model is kept; call before [`Self::set_noise_reduction`].
    pub fn set_model_folder(&mut self, models: ModelFolder) {
        self.models = models;
    }

    /// Set the noise reduction; it does nothing in wide FM. Switching it on, or to another
    /// method, allocates, so do that where the demodulator is built; changing the amount does
    /// not, and has no gap.
    ///
    /// # Errors
    ///
    /// Returns why the method cannot be built, leaving the noise reduction as it was.
    pub fn set_noise_reduction(
        &mut self,
        noise_reduction: NoiseReduction,
    ) -> Result<(), DemodError> {
        if !noise_reduction.on || self.mode == DemodMode::FmWide {
            self.noise = None;
            return Ok(());
        }
        match &mut self.noise {
            Some(noise) if noise.method() == noise_reduction.method() => {
                noise.reducer().set_most_db(f32::from(noise_reduction.db()));
            },
            _ => {
                self.noise = Some(Box::new(Reduction::new(
                    self.intermediate_hz,
                    noise_reduction,
                    self.models,
                )?));
            },
        }
        Ok(())
    }

    /// Set the squelch, or `None` for off. It takes effect on the next block, or with the
    /// zero tail once the delayed audio gets there.
    pub fn set_squelch(&mut self, squelch: Option<Squelch>) {
        self.each_post(|post| post.set_squelch(squelch));
    }

    /// Switch the zero-tail squelch, which plays the audio late. This allocates, and places the
    /// gate on the audio's timeline, so do it where the demodulator is built, before any audio.
    pub fn set_zero_tail(&mut self, zero_tail: ZeroTail) {
        self.each_post(|post| post.set_zero_tail(zero_tail));
    }

    /// Choose how wide FM's stereo is decoded; it does nothing in other modes, or in a channel
    /// too narrow to carry the difference signal. This allocates, so do it where the
    /// demodulator is built.
    pub fn set_stereo(&mut self, mode: StereoMode, threshold: StereoThreshold) {
        self.stereo = None;
        self.right_post = None;
        if self.mode != DemodMode::FmWide
            || mode == StereoMode::Mono
            || !width_fits_stereo(self.width_hz)
        {
            return;
        }
        match StereoDecoder::new(self.intermediate_hz as u32, self.output_rate_hz) {
            Ok(mut decoder) => {
                decoder.set_forced(mode == StereoMode::Stereo);
                decoder.set_threshold(f32::from(threshold.db()));
                self.stereo = Some(Box::new(decoder));
                self.right_post = Some(self.post.clone());
            },
            Err(error) => {
                tracing::warn!(event = "stereo_unavailable", %error, "decoding in mono");
            },
        }
    }

    /// Turn the click suppressor on or off; it does nothing outside wide FM.
    pub fn set_click_suppressor(&mut self, on: bool) {
        self.clicks = (on && self.mode == DemodMode::FmWide).then(ClickSuppressor::new);
    }

    /// Move the point where automatic stereo is complete, without a gap.
    pub fn set_stereo_threshold(&mut self, threshold: StereoThreshold) {
        if let Some(stereo) = &mut self.stereo {
            stereo.set_threshold(f32::from(threshold.db()));
        }
    }

    /// How much stereo there is: 0 is mono and 1 full stereo. `None` outside wide FM.
    pub fn stereo_blend(&self) -> Option<f32> {
        (self.mode == DemodMode::FmWide)
            .then(|| self.stereo.as_ref().map_or(0.0, |stereo| stereo.blend()))
    }

    /// How many samples late the audio is made by the zero-tail squelch, as it is set now.
    pub fn zero_tail_delay(&self) -> usize {
        self.post.zero_tail_delay()
    }

    /// The channel's power at the last block, in dB below full scale: the number the squelch
    /// threshold is compared with.
    pub fn channel_level_db(&self) -> Option<f32> {
        match &self.noise {
            Some(noise) => noise.level_db(),
            None => self.post.level_db(),
        }
    }

    /// Whether the channel has a signal the squelch would pass, as of the newest samples. With
    /// noise reduction the audio, and so [`Demodulator::squelch_open`], runs a little behind.
    pub fn signal_passes(&self) -> bool {
        self.squelch_open()
            || self.noise.as_ref().is_some_and(|noise| {
                self.post
                    .squelch_threshold_db()
                    .zip(noise.level_db())
                    .is_some_and(|(threshold, level)| level >= threshold)
            })
    }

    /// Whether the squelch is passing audio now.
    pub fn squelch_open(&self) -> bool {
        self.post.squelch_open()
    }

    /// Demodulate a block and append the audio to `audio`.
    ///
    /// Audio is at the output rate ([`AUDIO_RATE_HZ`] unless built with another), and 1.0 is a swing of the full peak deviation. A little
    /// arrives late: the filters hold back some samples, so a short block can give no audio.
    pub fn process(&mut self, input: &[Complex32], audio: &mut Vec<f32>) {
        self.shifted.clear();
        self.shifted.extend_from_slice(input);
        // Before any filter, which would spread a click; mixing does not change the power.
        if let Some(blanker) = &mut self.blanker {
            blanker.process(&mut self.shifted);
        }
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

        if let Some(noise) = &mut self.noise {
            noise.observe(
                &self.filtered,
                self.post.squelch_threshold_db(),
                self.post.squelch_open(),
            );
        }
        self.baseband.clear();
        self.detector.process(
            &self.filtered,
            &mut self.baseband,
            self.noise.as_mut().map(|noise| noise.reducer()),
        );

        if let Some(clicks) = &mut self.clicks {
            clicks.process(&mut self.baseband);
        }

        let start = audio.len();
        self.right_audio.clear();
        match &mut self.stereo {
            Some(stereo) => {
                stereo.process(&self.baseband, audio, &mut self.right_audio);
                if let Some(right) = &mut self.right_post {
                    right.process(&self.filtered, &mut self.right_audio);
                }
            },
            None => self.resampler.process(&self.baseband, audio),
        }
        // The squelch must judge the channel as it was when this audio was received.
        let channel = match &mut self.noise {
            Some(noise) => noise.delayed(&self.filtered),
            None => &self.filtered,
        };
        self.post.process(channel, &mut audio[start..]);
    }

    /// The right channel's audio for the last block, as long as the left's, while decoding
    /// stereo; empty otherwise, when the right is the same as the left.
    pub fn right(&self) -> &[f32] {
        &self.right_audio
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
