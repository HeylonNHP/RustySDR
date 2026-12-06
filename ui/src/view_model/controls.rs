//! The part of the view model for mode, width, gain, volume and squelch.

use messages::{
    AgcSpeed, AmDetector, ChannelWidth, Command, DeEmphasis, DemodMode, DeviceSettings, FrameRate,
    Squelch, Tone, VfoId, VfoSettings, Volume,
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
        match self.level {
            Some((db, true)) => format!("Signal level {db:.0} dB{carrier}"),
            Some((db, false)) => format!("Signal level {db:.0} dB, muted by squelch{carrier}"),
            None => String::new(),
        }
    }
}

/// Where `value` is in `list`, or -1.
fn index_of<T: PartialEq>(list: &[T], value: Option<T>) -> i32 {
    value
        .and_then(|value| list.iter().position(|item| *item == value))
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use messages::{Event, Gain};

    use super::super::tests::state;
    use messages::CarrierLock;

    use super::*;

    fn model(change: impl FnOnce(&mut messages::StateSnapshot)) -> ViewModel {
        let mut shown = state(false, None);
        change(&mut shown);
        let mut model = ViewModel::default();
        model.apply(Event::State(shown));
        model
    }

    const V0: VfoId = VfoId(0);

    #[test]
    fn mode_width_and_de_emphasis_are_shown_and_chosen() {
        let mut wide = model(|_| {});
        assert_eq!((wide.mode_index(), wide.de_emphasis_index()), (0, 1));
        assert_eq!((wide.width_index(), wide.width_text().as_str()), (4, "200"));
        assert_eq!(
            wide.width_names(),
            ["100", "120", "150", "180", "200", "250"]
        );
        assert!(wide.submit_width("90").is_some());
        assert!(wide.submit_width("50").is_none());
        assert_eq!(
            wide.choose_mode(1),
            Some(Command::SetMode {
                vfo: V0,
                mode: DemodMode::FmNarrow
            })
        );
        assert_eq!(
            wide.choose_de_emphasis(2),
            Some(Command::SetDeEmphasis {
                vfo: V0,
                de_emphasis: DeEmphasis::Us75
            })
        );
        assert_eq!(wide.choose_mode(-1), None);

        let mut narrow = model(|state| {
            state.vfos[0].settings.mode = DemodMode::FmNarrow;
            state.vfos[0].settings.channel_width = ChannelWidth::NARROW_12_5_KHZ;
        });
        assert_eq!(
            (narrow.width_index(), narrow.width_text().as_str()),
            (0, "12.5")
        );
        let width = |hz| {
            Some(Command::SetChannelWidth {
                vfo: V0,
                width: ChannelWidth::from_hz(hz).expect("width"),
            })
        };
        assert_eq!(narrow.choose_width(1), width(25_000));
        assert_eq!(narrow.submit_width(" 8,33 "), width(8_330));
        for bad in ["", "wide", "0", "0.5", "2.9", "501", "-8", "inf"] {
            assert_eq!(narrow.submit_width(bad), None, "{bad}");
            assert!(narrow.error().contains("channel width"), "{bad}");
        }
        let other = model(|state| {
            state.vfos[0].settings.channel_width = ChannelWidth::from_hz(8_000).expect("width");
        });
        assert_eq!(other.width_index(), -1);
    }

    #[test]
    fn the_gain_slider_waits_for_the_steps() {
        let mut model = model(|state| {
            state.device.tuner_agc = false;
            state.device.gain = Some(Gain::from_tenths_db(100));
        });
        assert!(!model.gain_known());
        assert_eq!(model.move_gain(1.0), None);
        assert_eq!(model.gain_text(), "");

        let steps = [0, 90, 496].map(Gain::from_tenths_db).to_vec();
        assert!(model.apply(Event::GainSteps(steps)));
        assert!(model.gain_known());
        assert_eq!((model.gain_last(), model.gain_index()), (2, 1));
        assert_eq!(model.gain_text(), "9.0 dB");
        let set = |tenths| Some(Command::SetGain(Gain::from_tenths_db(tenths)));
        assert_eq!(model.move_gain(1.6), set(496));
        assert_eq!(model.move_gain(99.0), set(496));
        assert_eq!(model.move_gain(-1.0), set(0));

        let mut automatic = state(false, None);
        automatic.device.tuner_agc = true;
        model.apply(Event::State(automatic));
        assert_eq!(model.gain_text(), "automatic");
    }

    #[test]
    fn volume_squelch_and_switches_send_their_commands() {
        let mut model = model(|_| {});
        assert_eq!(model.volume_percent(), 30.0);
        assert_eq!(
            model.move_volume(55.2),
            Some(Command::SetVolume {
                vfo: V0,
                volume: Volume::new(0.55).expect("volume")
            })
        );
        assert_eq!(
            model.set_muted(true),
            Some(Command::SetMuted {
                vfo: V0,
                muted: true
            })
        );
        assert_eq!(model.set_tuner_agc(false), Command::SetTunerAgc(false));
        assert_eq!(model.set_rtl_agc(true), Command::SetRtlAgc(true));
        assert_eq!(model.set_dc_block(true), Command::SetDcBlock(true));

        let squelch = |db: Option<f32>| {
            Some(Command::SetSquelch {
                vfo: V0,
                squelch: db.and_then(Squelch::from_db),
            })
        };
        assert!(!model.squelch_on());
        assert_eq!(model.squelch_db(), -60.0);
        assert_eq!(model.set_squelch_on(true), squelch(Some(-60.0)));
        assert_eq!(model.set_squelch_on(false), squelch(None));
        assert_eq!(model.move_squelch(-42.4), squelch(Some(-42.0)));
        assert_eq!(model.move_squelch(5.0), squelch(Some(0.0)));
    }

    #[test]
    fn am_has_its_own_widths_and_a_detector_and_no_de_emphasis() {
        let mut am = model(|state| {
            state.vfos[0].settings.mode = DemodMode::Am;
            state.vfos[0].settings.channel_width = ChannelWidth::AM_10_KHZ;
        });
        assert!(am.am() && !am.fm());
        assert_eq!(ViewModel::mode_names()[2], "AM");
        assert_eq!(am.mode_index(), 2);
        assert_eq!(am.width_names(), ["6", "8", "10", "12", "16", "20"]);
        assert_eq!(am.width_index(), 2);
        assert_eq!(am.detector_index(), 0);
        assert_eq!(
            am.choose_detector(2),
            Some(Command::SetAmDetector {
                vfo: VfoId(0),
                detector: AmDetector::SynchronousUpper
            })
        );
        assert_eq!(
            am.choose_width(0),
            Some(Command::SetChannelWidth {
                vfo: VfoId(0),
                width: ChannelWidth::from_hz(6_000).expect("width")
            })
        );
    }

    #[test]
    fn ssb_has_narrow_widths_and_a_gain_speed() {
        let mut usb = model(|state| {
            state.vfos[0].settings.mode = DemodMode::SsbUpper;
            state.vfos[0].settings.channel_width = ChannelWidth::SSB_2_7_KHZ;
        });
        assert!(usb.ssb() && !usb.am() && !usb.fm());
        assert_eq!(ViewModel::mode_names()[3..], ["USB", "LSB"]);
        assert_eq!(usb.width_names(), ["1.8", "2.4", "2.7", "3.3", "4"]);
        assert_eq!((usb.width_index(), usb.speed_index()), (2, 1));
        assert_eq!(
            usb.choose_speed(2),
            Some(Command::SetAgcSpeed {
                vfo: VfoId(0),
                speed: AgcSpeed::Slow
            })
        );
        assert!(usb.submit_width("1.5").is_some());
        assert!(usb.submit_width("0.5").is_none());
        assert!(usb.submit_width("12").is_none());
    }

    #[test]
    fn the_tone_control_switches_and_turns() {
        let mut model = model(|_| {});
        assert_eq!((model.tone_on(), model.tone_db()), (false, 0.0));
        let set = |on, db| {
            Tone::new(on, db).map(|tone| Command::SetTone {
                vfo: VfoId(0),
                tone,
            })
        };
        assert_eq!(model.set_tone(true, 0.0), set(true, 0));
        assert_eq!(model.set_tone(true, 6.4), set(true, 6));
        // No answer yet: going back is still sent.
        assert_eq!(model.set_tone(true, 0.0), set(true, 0));
        assert_eq!(model.set_tone(false, -99.0), set(false, -12));
    }

    #[test]
    fn the_level_is_shown_only_while_receiving() {
        let mut model = model(|state| state.running = true);
        assert_eq!(model.level_text(), "");
        let level = |db, squelch_open| Event::Level {
            db,
            squelch_open,
            carrier: None,
        };
        model.apply(level(-35.4, true));
        assert_eq!(model.level_text(), "Signal level -35 dB");
        model.apply(Event::Level {
            db: -35.0,
            squelch_open: true,
            carrier: Some(CarrierLock {
                locked: true,
                offset_hz: -120.4,
            }),
        });
        assert_eq!(model.level_text(), "Signal level -35 dB, locked -120 Hz");
        model.apply(level(-80.0, false));
        assert!(model.level_text().contains("muted by squelch"));
        model.apply(Event::State(state(false, None)));
        assert_eq!(model.level_text(), "");
    }
}
