//! The part of the view model for mode, width, gain, volume and squelch.

use messages::{
    AgcSpeed, AmDetector, AudioCut, ChannelWidth, Command, DeEmphasis, DemodMode, DeviceSettings,
    DirectSampling, FftSize, FrameRate, FrequencyCorrection, NoiseBlanking, NoiseMethod,
    NoiseReduction, Squelch, StereoMode, StereoThreshold, Tone, VfoId, VfoSettings, Volume,
    ZeroTail,
};

use super::ViewModel;

/// The modes, in the order of the list in the window.
const MODES: [(DemodMode, &str); 5] = [
    (DemodMode::FmWide, "Wide FM"),
    (DemodMode::FmNarrow, "Narrow FM"),
    (DemodMode::Am, "AM"),
    (DemodMode::SsbUpper, "USB"),
    (DemodMode::SsbLower, "LSB"),
];
/// SSB's gain speeds, in the order of the list in the window.
const SPEEDS: [AgcSpeed; 3] = [AgcSpeed::Fast, AgcSpeed::Medium, AgcSpeed::Slow];
/// The AM detectors, in the order of the list in the window.
const DETECTORS: [AmDetector; 4] = [
    AmDetector::Envelope,
    AmDetector::Synchronous,
    AmDetector::SynchronousUpper,
    AmDetector::SynchronousLower,
];
/// The direct sampling choices, in the order of the list in the window.
const DIRECT_SAMPLINGS: [DirectSampling; 3] = [
    DirectSampling::Off,
    DirectSampling::IBranch,
    DirectSampling::QBranch,
];
/// The stereo choices, in the order of the list in the window.
const STEREOS: [StereoMode; 3] = [StereoMode::Mono, StereoMode::Stereo, StereoMode::Auto];
/// The de-emphasis choices, in the order of the list in the window.
const DE_EMPHASES: [DeEmphasis; 3] = [DeEmphasis::Off, DeEmphasis::Us50, DeEmphasis::Us75];
/// The widths offered in each mode, in hertz; others are typed.
fn offered_widths(mode: DemodMode) -> Vec<ChannelWidth> {
    let hz: &[u32] = match mode {
        DemodMode::FmWide => &[100_000, 120_000, 150_000, 180_000, 200_000, 250_000],
        DemodMode::FmNarrow => &[12_500, 25_000],
        DemodMode::Am => &[6_000, 8_000, 10_000, 12_000, 16_000, 20_000],
        DemodMode::SsbUpper | DemodMode::SsbLower => &[1_800, 2_400, 2_700, 3_300, 4_000],
    };
    hz.iter()
        .filter_map(|&hz| ChannelWidth::from_hz(hz))
        .collect()
}
/// The zero-tail hold times offered, in milliseconds; others are typed.
const HOLDS_MS: [u16; 5] = [100, 250, 500, 1_000, 2_000];
/// The zero-tail safety margins offered, in milliseconds; others are typed.
const MARGINS_MS: [u8; 6] = [0, 1, 3, 5, 10, 20];
/// The frame rates that can be chosen. The config may hold others, which are kept until changed.
const FRAME_RATES: std::ops::RangeInclusive<u32> = 5..=60;

/// The narrowest width that may be typed. Below it the filter hands over audio in bursts longer
/// than the sound output holds in reserve, so the sound breaks up.
const NARROWEST_HZ: u32 = 3_000;
/// Much narrower than this, a broadcast station is badly distorted.
const NARROWEST_WIDE_HZ: u32 = 80_000;
/// SSB's width is that of its audio, and its filter's bursts do not grow as it narrows.
const NARROWEST_SSB_HZ: u32 = 1_000;
/// Beyond this it is no longer a single sideband, and its sharp filter grows costly.
const WIDEST_SSB_HZ: u32 = 10_000;

fn seconds(ms: u16) -> String {
    format!("{}", f64::from(ms) / 1e3)
}

impl ViewModel {
    fn vfo(&self) -> Option<&VfoSettings> {
        self.state.as_ref()?.active().map(|vfo| &vfo.settings)
    }

    fn device(&self) -> Option<&DeviceSettings> {
        self.state.as_ref().map(|state| &state.device)
    }

    /// A command for the active VFO. What went wrong before no longer applies.
    fn for_vfo(&mut self, command: impl FnOnce(VfoId) -> Command) -> Option<Command> {
        let vfo = self.state.as_ref()?.active_vfo;
        self.error = None;
        Some(command(vfo))
    }

    fn for_device(&mut self, command: Command) -> Command {
        self.error = None;
        command
    }

    pub(crate) fn mode_index(&self) -> i32 {
        index_of(&MODES.map(|(mode, _)| mode), self.vfo().map(|vfo| vfo.mode))
    }

    pub(crate) fn mode_names() -> Vec<String> {
        MODES.iter().map(|(_, name)| (*name).to_owned()).collect()
    }

    fn mode(&self) -> Option<DemodMode> {
        self.vfo().map(|vfo| vfo.mode)
    }

    /// Whether the mode is one de-emphasis belongs to.
    pub(crate) fn fm(&self) -> bool {
        self.mode().is_none_or(DemodMode::is_fm)
    }

    pub(crate) fn am(&self) -> bool {
        self.mode() == Some(DemodMode::Am)
    }

    pub(crate) fn wide_fm(&self) -> bool {
        self.mode() == Some(DemodMode::FmWide)
    }

    pub(crate) fn stereo_index(&self) -> i32 {
        index_of(&STEREOS, self.vfo().map(|vfo| vfo.stereo))
    }

    pub(crate) fn click_suppressor(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.click_suppressor)
    }

    pub(crate) fn set_click_suppressor(&mut self, on: bool) -> Option<Command> {
        self.for_vfo(|vfo| Command::SetClickSuppressor { vfo, on })
    }

    pub(crate) fn stereo_auto(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.stereo == StereoMode::Auto)
    }

    pub(crate) fn choose_stereo(&mut self, index: i32) -> Option<Command> {
        let stereo = *STEREOS.get(usize::try_from(index).ok()?)?;
        self.for_vfo(|vfo| Command::SetStereo { vfo, stereo })
    }

    pub(crate) fn stereo_db(&self) -> f32 {
        self.vfo()
            .map_or(f32::from(StereoThreshold::DEFAULT.db()), |vfo| {
                f32::from(vfo.stereo_threshold.db())
            })
    }

    pub(crate) fn move_stereo_threshold(&mut self, db: f32) -> Option<Command> {
        let db = db.round().clamp(
            f32::from(StereoThreshold::MIN_DB),
            f32::from(StereoThreshold::MAX_DB),
        ) as u8;
        let threshold = StereoThreshold::new(db)?;
        self.for_vfo(|vfo| Command::SetStereoThreshold { vfo, threshold })
    }

    pub(crate) fn ssb(&self) -> bool {
        self.mode().is_some_and(DemodMode::is_ssb)
    }

    pub(crate) fn speed_index(&self) -> i32 {
        index_of(&SPEEDS, self.vfo().map(|vfo| vfo.agc_speed))
    }

    pub(crate) fn choose_speed(&mut self, index: i32) -> Option<Command> {
        let speed = *SPEEDS.get(usize::try_from(index).ok()?)?;
        self.for_vfo(|vfo| Command::SetAgcSpeed { vfo, speed })
    }

    pub(crate) fn detector_index(&self) -> i32 {
        index_of(&DETECTORS, self.vfo().map(|vfo| vfo.am_detector))
    }

    pub(crate) fn choose_detector(&mut self, index: i32) -> Option<Command> {
        let detector = *DETECTORS.get(usize::try_from(index).ok()?)?;
        self.for_vfo(|vfo| Command::SetAmDetector { vfo, detector })
    }

    pub(crate) fn choose_mode(&mut self, index: i32) -> Option<Command> {
        let (mode, _) = *MODES.get(usize::try_from(index).ok()?)?;
        self.for_vfo(|vfo| Command::SetMode { vfo, mode })
    }

    pub(crate) fn de_emphasis_index(&self) -> i32 {
        index_of(&DE_EMPHASES, self.vfo().map(|vfo| vfo.de_emphasis))
    }

    pub(crate) fn choose_de_emphasis(&mut self, index: i32) -> Option<Command> {
        let de_emphasis = *DE_EMPHASES.get(usize::try_from(index).ok()?)?;
        self.for_vfo(|vfo| Command::SetDeEmphasis { vfo, de_emphasis })
    }

    pub(crate) fn width_names(&self) -> Vec<String> {
        offered_widths(self.mode().unwrap_or(DemodMode::FmWide))
            .iter()
            .map(|width| format!("{}", f64::from(width.hz()) / 1e3))
            .collect()
    }

    /// Which offered width is in use, or -1 for another.
    pub(crate) fn width_index(&self) -> i32 {
        let offered = offered_widths(self.mode().unwrap_or(DemodMode::FmWide));
        index_of(&offered, self.vfo().map(|vfo| vfo.channel_width))
    }

    /// The channel width in kilohertz, as shown in its box.
    pub(crate) fn width_text(&self) -> String {
        self.vfo()
            .map(|vfo| format!("{}", f64::from(vfo.channel_width.hz()) / 1e3))
            .unwrap_or_default()
    }

    pub(crate) fn choose_width(&mut self, index: i32) -> Option<Command> {
        let width = *offered_widths(self.mode()?).get(usize::try_from(index).ok()?)?;
        self.for_vfo(|vfo| Command::SetChannelWidth { vfo, width })
    }

    /// A width in kilohertz was typed and Enter pressed.
    pub(crate) fn submit_width(&mut self, text: &str) -> Option<Command> {
        let (narrowest, widest) = match self.mode()? {
            DemodMode::FmWide => (NARROWEST_WIDE_HZ, ChannelWidth::MAX_HZ),
            DemodMode::FmNarrow | DemodMode::Am => (NARROWEST_HZ, ChannelWidth::MAX_HZ),
            DemodMode::SsbUpper | DemodMode::SsbLower => (NARROWEST_SSB_HZ, WIDEST_SSB_HZ),
        };
        let width = text
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|khz| (0.0..=1e6).contains(khz))
            .and_then(|khz| ChannelWidth::from_hz((khz * 1e3).round() as u32))
            .filter(|width| width.hz() >= narrowest)
            .filter(|width| width.hz() <= widest);
        let Some(width) = width else {
            self.error = Some(format!(
                "\u{201c}{text}\u{201d} is not a channel width from {} to {} kHz.",
                narrowest / 1_000,
                widest / 1_000
            ));
            return None;
        };
        self.for_vfo(|vfo| Command::SetChannelWidth { vfo, width })
    }

    pub(crate) fn frame_rate_text(&self) -> String {
        self.frame_rate
            .map(|rate| rate.to_string())
            .unwrap_or_default()
    }

    /// A number of frames a second was typed and Enter pressed.
    pub(crate) fn submit_frame_rate(&mut self, text: &str) -> Option<Command> {
        let Some(rate) = text.trim().parse().ok().filter(|r| FRAME_RATES.contains(r)) else {
            self.error = Some(format!(
                "\u{201c}{text}\u{201d} is not a whole number of frames a second from {} to {}.",
                FRAME_RATES.start(),
                FRAME_RATES.end()
            ));
            return None;
        };
        self.set_frame_rate(rate)
    }

    /// The up or down button, or key, on the frame rate.
    pub(crate) fn step_frame_rate(&mut self, steps: i32) -> Option<Command> {
        let rate = self
            .frame_rate?
            .saturating_add_signed(steps)
            .clamp(*FRAME_RATES.start(), *FRAME_RATES.end());
        if Some(rate) == self.frame_rate {
            return None;
        }
        self.set_frame_rate(rate)
    }

    fn set_frame_rate(&mut self, rate: u32) -> Option<Command> {
        let command = Command::SetFrameRate(FrameRate::new(rate)?);
        self.frame_rate = Some(rate);
        Some(command)
    }

    /// Frames a second now asked for, if known.
    pub(crate) fn frame_rate(&self) -> Option<u32> {
        self.frame_rate
    }

    /// The sizes offered, and the one in use too if it is not among them (a config can ask for
    /// others), smallest first.
    fn fft_sizes(&self) -> Vec<FftSize> {
        let mut sizes: Vec<FftSize> = FftSize::offered().collect();
        if let Some(state) = &self.state
            && !sizes.contains(&state.fft_size)
        {
            sizes.push(state.fft_size);
            sizes.sort_unstable();
        }
        sizes
    }

    pub(crate) fn fft_size_names(&self) -> Vec<String> {
        self.fft_sizes()
            .iter()
            .map(|size| size.bins().to_string())
            .collect()
    }

    /// Where the spectrum's number of bins is in the list, or -1 before the engine has said.
    pub(crate) fn fft_size_index(&self) -> i32 {
        let current = self.state.as_ref().map(|state| state.fft_size);
        self.fft_sizes()
            .iter()
            .position(|size| Some(*size) == current)
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1)
    }

    /// A number of bins was chosen from the list.
    pub(crate) fn choose_fft_size(&mut self, index: i32) -> Option<Command> {
        let size = *self.fft_sizes().get(usize::try_from(index).ok()?)?;
        if self.state.as_ref()?.fft_size == size {
            return None;
        }
        Some(Command::SetFftSize(size))
    }

    pub(crate) fn tuner_agc(&self) -> bool {
        self.device().is_some_and(|device| device.tuner_agc)
    }

    pub(crate) fn set_tuner_agc(&mut self, on: bool) -> Command {
        self.for_device(Command::SetTunerAgc(on))
    }

    pub(crate) fn rtl_agc(&self) -> bool {
        self.device().is_some_and(|device| device.rtl_agc)
    }

    pub(crate) fn set_rtl_agc(&mut self, on: bool) -> Command {
        self.for_device(Command::SetRtlAgc(on))
    }

    pub(crate) fn dc_block(&self) -> bool {
        self.device().is_some_and(|device| device.dc_block)
    }

    pub(crate) fn set_dc_block(&mut self, on: bool) -> Command {
        self.for_device(Command::SetDcBlock(on))
    }

    /// The crystal correction in parts per million, as shown in its box.
    pub(crate) fn ppm_text(&self) -> String {
        self.device()
            .map(|device| device.hardware.correction.ppm().to_string())
            .unwrap_or_default()
    }

    /// A correction was typed and Enter pressed.
    pub(crate) fn submit_ppm(&mut self, text: &str) -> Option<Command> {
        let ppm = text
            .trim()
            .trim_start_matches('+')
            .parse::<i32>()
            .ok()
            .and_then(FrequencyCorrection::from_ppm);
        let Some(ppm) = ppm else {
            self.error = Some(format!(
                "\u{201c}{text}\u{201d} is not a correction from {} to {} ppm.",
                FrequencyCorrection::PPM.start(),
                FrequencyCorrection::PPM.end()
            ));
            return None;
        };
        Some(self.for_device(Command::SetFrequencyCorrection(ppm)))
    }

    pub(crate) fn direct_sampling_index(&self) -> i32 {
        index_of(
            &DIRECT_SAMPLINGS,
            self.device().map(|device| device.hardware.direct_sampling),
        )
    }

    pub(crate) fn choose_direct_sampling(&mut self, index: i32) -> Option<Command> {
        let mode = *DIRECT_SAMPLINGS.get(usize::try_from(index).ok()?)?;
        Some(self.for_device(Command::SetDirectSampling(mode)))
    }

    pub(crate) fn offset_tuning(&self) -> bool {
        self.device()
            .is_some_and(|device| device.hardware.offset_tuning)
    }

    pub(crate) fn set_offset_tuning(&mut self, on: bool) -> Command {
        self.for_device(Command::SetOffsetTuning(on))
    }

    pub(crate) fn bias_tee(&self) -> bool {
        self.device().is_some_and(|device| device.hardware.bias_tee)
    }

    pub(crate) fn set_bias_tee(&mut self, on: bool) -> Command {
        self.for_device(Command::SetBiasTee(on))
    }

    /// Whether the radio has said what its gain steps are.
    pub(crate) fn gain_known(&self) -> bool {
        !self.gain_steps.is_empty()
    }

    /// The last position of the gain slider.
    pub(crate) fn gain_last(&self) -> usize {
        self.gain_steps.len().saturating_sub(1)
    }

    /// The step nearest the gain in use.
    pub(crate) fn gain_index(&self) -> usize {
        let Some(device) = self.device() else {
            return 0;
        };
        let gain = device.gain.unwrap_or_default();
        self.gain_steps
            .iter()
            .enumerate()
            .min_by_key(|(_, step)| step.tenths_db().abs_diff(gain.tenths_db()))
            .map_or(0, |(index, _)| index)
    }

    pub(crate) fn gain_text(&self) -> String {
        if self.tuner_agc() {
            "automatic".to_owned()
        } else {
            self.gain_steps
                .get(self.gain_index())
                .map_or_else(String::new, |gain| format!("{:.1} dB", gain.db()))
        }
    }

    /// The gain slider was moved to a position.
    pub(crate) fn move_gain(&mut self, position: f32) -> Option<Command> {
        // A position past the end gives the last step; a negative one the first.
        let index = (position.round().max(0.0) as usize).min(self.gain_last());
        let gain = *self.gain_steps.get(index)?;
        Some(self.for_device(Command::SetGain(gain)))
    }

    pub(crate) fn volume_percent(&self) -> f32 {
        self.vfo()
            .map_or(0.0, |vfo| (vfo.volume.level() * 100.0).round())
    }

    pub(crate) fn move_volume(&mut self, percent: f32) -> Option<Command> {
        let volume = Volume::new((percent.round() / 100.0).clamp(0.0, 1.0))?;
        self.for_vfo(|vfo| Command::SetVolume { vfo, volume })
    }

    pub(crate) fn muted(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.muted)
    }

    pub(crate) fn set_muted(&mut self, muted: bool) -> Option<Command> {
        self.for_vfo(|vfo| Command::SetMuted { vfo, muted })
    }

    pub(crate) fn high_pass_on(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.cut.high_pass)
    }

    pub(crate) fn low_pass_on(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.cut.low_pass)
    }

    /// One of the audio cuts' boxes changed. Both come from the window, which may be ahead of
    /// the last state received.
    pub(crate) fn set_cut(&mut self, high_pass: bool, low_pass: bool) -> Option<Command> {
        let cut = AudioCut {
            high_pass,
            low_pass,
        };
        self.for_vfo(|vfo| Command::SetCut { vfo, cut })
    }

    pub(crate) fn tone_on(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.tone.on)
    }

    pub(crate) fn tone_db(&self) -> f32 {
        self.vfo().map_or(0.0, |vfo| f32::from(vfo.tone.db()))
    }

    /// The tone control's box or slider changed. Both come from the window, which may be ahead
    /// of the last state received.
    pub(crate) fn set_tone(&mut self, on: bool, db: f32) -> Option<Command> {
        let db = db
            .round()
            .clamp(f32::from(Tone::MIN_DB), f32::from(Tone::MAX_DB)) as i8;
        let tone = Tone::new(on, db)?;
        self.for_vfo(|vfo| Command::SetTone { vfo, tone })
    }

    pub(crate) fn noise_blanking_on(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.noise_blanking.on)
    }

    pub(crate) fn noise_blanking_times(&self) -> f32 {
        f32::from(
            self.vfo()
                .map_or(NoiseBlanking::DEFAULT, |vfo| vfo.noise_blanking)
                .times(),
        )
    }

    /// The blanker's box or slider changed. Both come from the window, which may be ahead of
    /// the last state received.
    pub(crate) fn set_noise_blanking(&mut self, on: bool, times: f32) -> Option<Command> {
        let times = times.round().clamp(
            f32::from(NoiseBlanking::MIN_TIMES),
            f32::from(NoiseBlanking::MAX_TIMES),
        ) as u8;
        let blanking = NoiseBlanking::new(on, times)?;
        self.for_vfo(|vfo| Command::SetNoiseBlanking { vfo, blanking })
    }

    pub(crate) fn noise_reduction_on(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.noise_reduction.on)
    }

    pub(crate) fn noise_reduction_db(&self) -> f32 {
        f32::from(
            self.vfo()
                .map_or(NoiseReduction::DEFAULT, |vfo| vfo.noise_reduction)
                .db(),
        )
    }

    /// The noise reduction's box or slider changed. Both come from the window, which may be
    /// ahead of the last state received.
    pub(crate) fn set_noise_reduction(&mut self, on: bool, db: f32) -> Option<Command> {
        let db = db.round().clamp(
            f32::from(NoiseReduction::MIN_DB),
            f32::from(NoiseReduction::MAX_DB),
        ) as u8;
        let method = self.noise_method();
        let reduction = NoiseReduction::new(on, db)?.with_method(method);
        self.for_vfo(|vfo| Command::SetNoiseReduction { vfo, reduction })
    }

    fn noise_method(&self) -> NoiseMethod {
        self.vfo()
            .map_or(NoiseReduction::DEFAULT, |vfo| vfo.noise_reduction)
            .method()
    }

    pub(crate) fn noise_method_index(&self) -> i32 {
        index_of(&NoiseMethod::ALL, Some(self.noise_method()))
    }

    /// A method was chosen from the list: the box and the amount stay as they are.
    pub(crate) fn choose_noise_method(&mut self, index: i32) -> Option<Command> {
        let method = *NoiseMethod::ALL.get(usize::try_from(index).ok()?)?;
        let reduction = self.vfo()?.noise_reduction.with_method(method);
        self.for_vfo(|vfo| Command::SetNoiseReduction { vfo, reduction })
    }

    pub(crate) fn tail_on(&self) -> bool {
        self.zero_tail().is_some_and(|tail| tail.on)
    }

    pub(crate) fn hold_names() -> Vec<String> {
        HOLDS_MS.iter().map(|&ms| seconds(ms)).collect()
    }

    /// Which offered hold time is in use, or -1 for another.
    pub(crate) fn hold_index(&self) -> i32 {
        index_of(&HOLDS_MS, self.zero_tail().map(ZeroTail::hold_ms))
    }

    /// The hold time in seconds, as shown in its box.
    pub(crate) fn hold_text(&self) -> String {
        self.zero_tail()
            .map(|tail| seconds(tail.hold_ms()))
            .unwrap_or_default()
    }

    pub(crate) fn margin_names() -> Vec<String> {
        MARGINS_MS.iter().map(u8::to_string).collect()
    }

    /// Which offered margin is in use, or -1 for another.
    pub(crate) fn margin_index(&self) -> i32 {
        index_of(&MARGINS_MS, self.zero_tail().map(ZeroTail::margin_ms))
    }

    /// The margin in milliseconds, as shown in its box.
    pub(crate) fn margin_text(&self) -> String {
        self.zero_tail()
            .map(|tail| tail.margin_ms().to_string())
            .unwrap_or_default()
    }

    pub(crate) fn set_tail_on(&mut self, on: bool) -> Option<Command> {
        let tail = self.zero_tail()?;
        self.set_zero_tail(ZeroTail::new(on, tail.hold_ms(), tail.margin_ms())?)
    }

    pub(crate) fn choose_margin(&mut self, index: i32) -> Option<Command> {
        let margin_ms = *MARGINS_MS.get(usize::try_from(index).ok()?)?;
        let tail = self.zero_tail()?;
        self.set_zero_tail(ZeroTail::new(tail.on, tail.hold_ms(), margin_ms)?)
    }

    /// A margin in whole milliseconds was typed and Enter pressed.
    pub(crate) fn submit_margin(&mut self, text: &str) -> Option<Command> {
        let tail = self.zero_tail()?;
        let zero_tail = text
            .trim()
            .parse()
            .ok()
            .and_then(|margin_ms| ZeroTail::new(tail.on, tail.hold_ms(), margin_ms));
        let Some(zero_tail) = zero_tail else {
            self.error = Some(format!(
                "\u{201c}{text}\u{201d} is not a whole number of milliseconds from 0 to {}.",
                ZeroTail::MAX_MARGIN_MS
            ));
            return None;
        };
        self.set_zero_tail(zero_tail)
    }

    pub(crate) fn choose_hold(&mut self, index: i32) -> Option<Command> {
        let hold_ms = *HOLDS_MS.get(usize::try_from(index).ok()?)?;
        let tail = self.zero_tail()?;
        self.set_zero_tail(ZeroTail::new(tail.on, hold_ms, tail.margin_ms())?)
    }

    /// A hold time in seconds was typed and Enter pressed.
    pub(crate) fn submit_hold(&mut self, text: &str) -> Option<Command> {
        let tail = self.zero_tail()?;
        let zero_tail = text
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|seconds| (0.0..=1e3).contains(seconds))
            .and_then(|seconds| {
                ZeroTail::new(
                    tail.on,
                    u16::try_from((seconds * 1e3).round() as u64).ok()?,
                    tail.margin_ms(),
                )
            });
        let Some(zero_tail) = zero_tail else {
            self.error = Some(format!(
                "\u{201c}{text}\u{201d} is not a hold time from {} to {} seconds.",
                seconds(ZeroTail::MIN_HOLD_MS),
                seconds(ZeroTail::MAX_HOLD_MS)
            ));
            return None;
        };
        self.set_zero_tail(zero_tail)
    }

    /// The zero-tail setting as last asked for, or else as the engine reports it.
    fn zero_tail(&self) -> Option<ZeroTail> {
        self.pending_tail
            .or_else(|| self.vfo().map(|vfo| vfo.zero_tail))
    }

    fn set_zero_tail(&mut self, zero_tail: ZeroTail) -> Option<Command> {
        let command = self.for_vfo(|vfo| Command::SetZeroTail { vfo, zero_tail })?;
        self.pending_tail = Some(zero_tail);
        Some(command)
    }

    pub(crate) fn squelch_on(&self) -> bool {
        self.vfo().is_some_and(|vfo| vfo.squelch.is_some())
    }

    /// Where the squelch slider stands, in decibels.
    pub(crate) fn squelch_db(&self) -> f32 {
        self.vfo()
            .map_or(Squelch::MIN_DB, |vfo| vfo.squelch_threshold.db())
    }

    pub(crate) fn set_squelch_on(&mut self, on: bool) -> Option<Command> {
        let threshold = self.vfo()?.squelch_threshold;
        self.for_vfo(|vfo| Command::SetSquelch {
            vfo,
            squelch: on.then_some(threshold),
        })
    }

    pub(crate) fn move_squelch(&mut self, db: f32) -> Option<Command> {
        let squelch = Squelch::from_db(db.round().clamp(Squelch::MIN_DB, Squelch::MAX_DB))?;
        self.for_vfo(|vfo| Command::SetSquelch {
            vfo,
            squelch: Some(squelch),
        })
    }

    /// The channel's level, on the same scale as the squelch. Empty when not receiving.
    pub(crate) fn level_text(&self) -> String {
        let carrier = match self.carrier {
            Some(lock) if lock.locked => format!(", locked {:+.0} Hz", lock.offset_hz),
            Some(_) => ", no lock".to_owned(),
            None => String::new(),
        };
        let stereo = match self.stereo {
            Some(blend) if blend >= 0.995 => ", stereo".to_owned(),
            Some(blend) if blend > 0.005 => format!(", stereo {:.0}%", blend * 100.0),
            Some(_) => ", mono".to_owned(),
            None => String::new(),
        };
        match self.level {
            Some((db, true)) => format!("Signal level {db:.0} dB{carrier}{stereo}"),
            Some((db, false)) => {
                format!("Signal level {db:.0} dB, muted by squelch{carrier}{stereo}")
            },
            None => String::new(),
        }
    }
}

/// Where `value` is in `list`, or -1.
pub(super) fn index_of<T: PartialEq>(list: &[T], value: Option<T>) -> i32 {
    value
        .and_then(|value| list.iter().position(|item| *item == value))
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(-1)
}

#[cfg(test)]
mod tests;
