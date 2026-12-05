//! What the window shows, worked out from the engine's events. Plain Rust, so it is tested
//! without a window.

use messages::{
    CarrierLock, Command, DemodMode, DeviceId, DeviceInfo, Event, Frequency, Gain, StateSnapshot,
    TunerBandwidth,
};

mod controls;
mod radio;

/// The step sizes offered, in hertz (answer BG).
pub(crate) const STEPS_HZ: [i64; 11] = [
    10, 100, 500, 1_000, 5_000, 10_000, 12_500, 25_000, 50_000, 100_000, 200_000,
];
const NARROW_STEP: usize = 6; // 12.5 kHz
const WIDE_STEP: usize = 9; // 100 kHz
const AM_STEP: usize = 7; // 25 kHz, the airband's channels
const SSB_STEP: usize = 1; // 100 Hz

/// How far the scroll wheel moves for one notch, in the toolkit's logical pixels. A trackpad
/// sends many smaller amounts, which are added up.
const NOTCH: f32 = 60.0;

/// Which of the two frequencies is being changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Station,
    Center,
}

#[derive(Debug, Default)]
pub(crate) struct ViewModel {
    devices: Vec<DeviceInfo>,
    state: Option<StateSnapshot>,
    error: Option<String>,
    /// The step the user chose; until then it suits the mode.
    chosen_step: Option<usize>,
    /// Empty until a radio has been started.
    gain_steps: Vec<Gain>,
    /// The widths of that radio's tuner filter.
    filters: Vec<TunerBandwidth>,
    /// Whether samples are being lost at the moment.
    losing: bool,
    /// The frame rate last asked for or reported, for stepping from.
    frame_rate: Option<u32>,
    /// The channel level and whether the squelch is passing audio, while receiving.
    level: Option<(f32, bool)>,
    /// The synchronous AM detector's carrier, while there is one.
    carrier: Option<CarrierLock>,
    /// Scrolling not yet amounting to a notch, and over which box.
    scrolled: Option<(Target, f32)>,
}

impl ViewModel {
    /// Take an event. Returns whether anything shown may have changed.
    pub(crate) fn apply(&mut self, event: Event) -> bool {
        match event {
            Event::DevicesFound(devices) => self.devices = devices,
            Event::State(state) => {
                if !state.running {
                    self.level = None;
                    self.carrier = None;
                    self.losing = false;
                }
                self.frame_rate = Some(state.frame_rate.per_second());
                self.state = Some(state);
            },
            Event::GainSteps(steps) => self.gain_steps = steps,
            Event::Level {
                db,
                squelch_open,
                carrier,
            } => {
                self.level = Some((db, squelch_open));
                self.carrier = carrier;
            },
            Event::Error(message) => self.error = Some(message),
            Event::TunerFilters(filters) => self.filters = filters,
            Event::Losing(losing) => self.losing = losing,
            // For the meter, which takes them first.
            Event::Counts(_) => {},
        }
        true
    }

    pub(crate) fn device_names(&self) -> Vec<String> {
        self.devices.iter().map(|d| d.name.clone()).collect()
    }

    fn selected(&self) -> Option<&DeviceId> {
        self.state.as_ref()?.selected_device.as_ref()
    }

    /// Where the chosen radio is in the list, or -1 for none.
    pub(crate) fn selected_index(&self) -> i32 {
        self.selected()
            .and_then(|id| self.devices.iter().position(|d| d.id == *id))
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1)
    }

    pub(crate) fn running(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.running)
    }

    pub(crate) fn can_start(&self) -> bool {
        !self.running() && self.selected_index() >= 0
    }

    pub(crate) fn error(&self) -> &str {
        self.error.as_deref().unwrap_or_default()
    }

    pub(crate) fn status(&self) -> String {
        let Some(state) = &self.state else {
            return "Looking for radios…".to_owned();
        };
        if state.running {
            return state.active().map_or_else(
                || "Receiving.".to_owned(),
                |vfo| format!("Receiving on {} MHz.", format_mhz(vfo.settings.frequency)),
            );
        }
        if self.devices.is_empty() {
            "No radio found. Plug one in, then press Look again.".to_owned()
        } else if self.selected_index() < 0 {
            "Choose a radio, then press Start.".to_owned()
        } else {
            "Ready. Press Start to listen.".to_owned()
        }
    }

    /// A frequency in megahertz, as shown in its box. Empty until it is known.
    pub(crate) fn text_of(&self, target: Target) -> String {
        let Some(state) = &self.state else {
            return String::new();
        };
        let frequency = match target {
            Target::Station => state.active().map(|vfo| vfo.settings.frequency),
            Target::Center => Some(state.device.center),
        };
        frequency.map(format_mhz).unwrap_or_default()
    }

    /// Where the station is across the captured band, from 0 at its lowest frequency to 1, and
    /// how much of the band its channel takes.
    pub(crate) fn marker(&self) -> Option<(f32, f32)> {
        let state = self.state.as_ref()?;
        let vfo = &state.active()?.settings;
        let span = f64::from(state.device.sample_rate.hz());
        let offset = vfo.frequency.hz() as f64 - state.device.center.hz() as f64;
        // SSB's width is its audio's, which starts a little way from the dial.
        let reach = match vfo.mode {
            DemodMode::SsbUpper | DemodMode::SsbLower => vfo.channel_width.hz() + 150,
            DemodMode::FmWide | DemodMode::FmNarrow | DemodMode::Am => vfo.channel_width.hz(),
        };
        Some((
            (0.5 + offset / span) as f32,
            (f64::from(reach) / span) as f32,
        ))
    }

    /// Which side of the marker the channel lies: 1 above, -1 below, 0 around it.
    pub(crate) fn marker_side(&self) -> i32 {
        match self.state.as_ref().and_then(StateSnapshot::active) {
            Some(vfo) if vfo.settings.mode == DemodMode::SsbUpper => 1,
            Some(vfo) if vfo.settings.mode == DemodMode::SsbLower => -1,
            _ => 0,
        }
    }

    /// Frequencies in MHz at the ends, quarters and middle of the captured band.
    pub(crate) fn axis_labels(&self) -> Vec<String> {
        let Some(state) = &self.state else {
            return Vec::new();
        };
        let span = f64::from(state.device.sample_rate.hz());
        let low = state.device.center.hz() as f64 - span / 2.0;
        (0..=4_u32)
            .map(|quarter| format!("{:.2}", (low + span * f64::from(quarter) / 4.0) / 1e6))
            .collect()
    }

    pub(crate) fn step_names() -> Vec<String> {
        STEPS_HZ
            .iter()
            .map(|&hz| {
                if hz < 1_000 {
                    format!("{hz} Hz")
                } else {
                    format!("{} kHz", hz as f64 / 1e3)
                }
            })
            .collect()
    }

    pub(crate) fn step_index(&self) -> usize {
        self.chosen_step.unwrap_or_else(|| {
            match self.state.as_ref().and_then(StateSnapshot::active) {
                Some(vfo) => match vfo.settings.mode {
                    DemodMode::FmWide => WIDE_STEP,
                    DemodMode::FmNarrow => NARROW_STEP,
                    DemodMode::Am => AM_STEP,
                    DemodMode::SsbUpper | DemodMode::SsbLower => SSB_STEP,
                },
                None => WIDE_STEP,
            }
        })
    }

    pub(crate) fn choose_step(&mut self, index: i32) {
        if let Ok(index) = usize::try_from(index)
            && index < STEPS_HZ.len()
        {
            self.chosen_step = Some(index);
        }
    }

    /// A frequency was typed and Enter pressed.
    pub(crate) fn submit(&mut self, target: Target, text: &str) -> Option<Command> {
        let Some(frequency) = parse_mhz(text) else {
            self.error = Some(format!("\u{201c}{text}\u{201d} is not a frequency in MHz."));
            return None;
        };
        self.error = None;
        let vfo = self.state.as_ref()?.active_vfo;
        Some(match target {
            Target::Station => Command::SetVfoFrequency { vfo, frequency },
            Target::Center => Command::SetCenterFrequency(frequency),
        })
    }

    /// Step up (positive) or down by that many steps.
    pub(crate) fn step(&mut self, target: Target, steps: i32) -> Option<Command> {
        let by_hz = i64::from(steps) * STEPS_HZ[self.step_index()];
        let vfo = self.state.as_ref()?.active_vfo;
        if by_hz == 0 {
            return None;
        }
        self.error = None;
        Some(match target {
            Target::Station => Command::StepVfoFrequency { vfo, by_hz },
            Target::Center => Command::StepCenterFrequency(by_hz),
        })
    }

    /// The scroll wheel moved over a box; away from the user, which is up, is positive.
    pub(crate) fn scroll(&mut self, target: Target, delta: f32) -> Option<Command> {
        let so_far = match self.scrolled {
            // Turning back starts afresh, so the first notch the other way is not eaten.
            Some((over, amount)) if over == target && amount * delta >= 0.0 => amount,
            _ => 0.0,
        };
        let total = so_far + delta;
        let notches = (total / NOTCH).trunc();
        self.scrolled = Some((target, total - notches * NOTCH));
        // A single event is never more than a few notches.
        self.step(target, notches.clamp(-100.0, 100.0) as i32)
    }

    /// The pictures were clicked, `across` from 0 at their left edge to 1 at their right: tune
    /// to the multiple of the step nearest that frequency (answers BU and BV).
    pub(crate) fn click(&mut self, across: f32) -> Option<Command> {
        let state = self.state.as_ref()?;
        let span = f64::from(state.device.sample_rate.hz());
        let from_centre = (f64::from(across.clamp(0.0, 1.0)) - 0.5) * span;
        let at = state.device.center.hz() as f64 + from_centre;
        let step = STEPS_HZ[self.step_index()] as f64;
        let frequency = Frequency::from_hz(((at / step).round() * step).max(0.0) as u64)?;
        let vfo = state.active_vfo;
        self.error = None;
        Some(Command::SetVfoFrequency { vfo, frequency })
    }

    /// The Start/Stop button was pressed.
    pub(crate) fn start_stop(&mut self) -> Command {
        // A new attempt: what went wrong last time no longer applies.
        self.error = None;
        if self.running() {
            Command::Stop
        } else {
            Command::Start
        }
    }

    /// A radio was picked from the list.
    pub(crate) fn choose(&mut self, index: i32) -> Option<Command> {
        let device = self.devices.get(usize::try_from(index).ok()?)?;
        Some(Command::SelectDevice(device.id.clone()))
    }

    pub(crate) fn rescan(&mut self) -> Command {
        self.error = None;
        Command::FindDevices
    }

    pub(crate) fn dismiss_error(&mut self) {
        self.error = None;
    }
}

/// Megahertz with at least three decimals, and as many as the frequency needs.
fn format_mhz(frequency: Frequency) -> String {
    let mut text = format!("{:.6}", frequency.hz() as f64 / 1e6);
    let shortest = text.find('.').map_or(text.len(), |point| point + 4);
    while text.len() > shortest && text.ends_with('0') {
        text.pop();
    }
    text
}

/// Megahertz as typed; a decimal comma is accepted.
fn parse_mhz(text: &str) -> Option<Frequency> {
    let mhz: f64 = text.trim().replace(',', ".").parse().ok()?;
    // The upper limit only rejects nonsense; the radio says what it can really tune.
    if !(mhz > 0.0 && mhz <= 1_000_000.0) {
        return None;
    }
    Frequency::from_hz((mhz * 1e6).round() as u64)
}

#[cfg(test)]
pub(crate) mod tests {
    use messages::{
        ChannelWidth, DeEmphasis, DemodMode, DeviceSettings, FrameRate, Frequency, SampleRate,
        Squelch, VfoId, VfoSettings, VfoState, Volume,
    };

    use super::*;

    fn radios(count: usize) -> Vec<DeviceInfo> {
        (0..count)
            .map(|n| DeviceInfo {
                id: DeviceId(format!("r{n}")),
                name: format!("Radio {n}"),
            })
            .collect()
    }

    pub(crate) fn state(running: bool, selected: Option<&str>) -> StateSnapshot {
        let frequency = Frequency::from_hz(102_300_000).expect("frequency");
        StateSnapshot {
            running,
            selected_device: selected.map(|id| DeviceId(id.to_owned())),
            device: DeviceSettings {
                tuner_bandwidth: None,
                capture_delay: None,
                center: frequency,
                sample_rate: SampleRate::from_hz(2_048_000).expect("rate"),
                gain: None,
                tuner_agc: true,
                rtl_agc: false,
                dc_block: false,
            },
            vfos: vec![VfoState {
                id: VfoId(0),
                settings: VfoSettings {
                    frequency,
                    mode: DemodMode::FmWide,
                    channel_width: ChannelWidth::WIDE_200_KHZ,
                    am_detector: messages::AmDetector::Envelope,
                    agc_speed: messages::AgcSpeed::Medium,
                    tone: messages::Tone::default(),
                    de_emphasis: DeEmphasis::Us50,
                    squelch: None,
                    squelch_threshold: Squelch::from_db(-60.0).expect("squelch"),
                    volume: Volume::new(0.3).expect("volume"),
                    muted: false,
                },
            }],
            active_vfo: VfoId(0),
            frame_rate: FrameRate::new(30).expect("fps"),
        }
    }

    fn model(count: usize, state: StateSnapshot) -> ViewModel {
        let mut model = ViewModel::default();
        model.apply(Event::DevicesFound(radios(count)));
        model.apply(Event::State(state));
        model
    }

    #[test]
    fn before_anything_arrives_it_says_it_is_looking() {
        let model = ViewModel::default();
        assert!(model.status().contains("Looking"));
        assert!(!model.can_start());
        assert_eq!(model.selected_index(), -1);
    }

    #[test]
    fn the_status_says_what_to_do_next() {
        assert!(model(0, state(false, None)).status().contains("No radio"));
        assert!(model(2, state(false, None)).status().contains("Choose"));
        let ready = model(1, state(false, Some("r0")));
        assert!(ready.status().contains("Ready"));
        assert!(ready.can_start());
        let running = model(1, state(true, Some("r0")));
        assert_eq!(running.status(), "Receiving on 102.300 MHz.");
        assert!(!running.can_start());
    }

    #[test]
    fn the_buttons_send_the_right_commands() {
        let mut model = model(2, state(false, Some("r1")));
        assert_eq!(model.selected_index(), 1);
        assert_eq!(model.start_stop(), Command::Start);
        assert_eq!(
            model.choose(0),
            Some(Command::SelectDevice(DeviceId("r0".into())))
        );
        assert_eq!(model.choose(-1), None);
        assert_eq!(model.choose(9), None);
        assert_eq!(model.rescan(), Command::FindDevices);
        model.apply(Event::State(state(true, Some("r1"))));
        assert_eq!(model.start_stop(), Command::Stop);
    }

    #[test]
    fn an_error_stays_until_dismissed_or_a_new_attempt() {
        let mut model = model(1, state(false, Some("r0")));
        model.apply(Event::Error("The radio is busy.".into()));
        assert_eq!(model.error(), "The radio is busy.");
        // A state update does not hide it.
        model.apply(Event::State(state(false, Some("r0"))));
        assert_eq!(model.error(), "The radio is busy.");
        model.dismiss_error();
        assert_eq!(model.error(), "");
        model.apply(Event::Error("again".into()));
        model.start_stop();
        assert_eq!(model.error(), "");
    }

    fn hz(hz: u64) -> Frequency {
        Frequency::from_hz(hz).expect("frequency")
    }

    #[test]
    fn frequencies_are_shown_and_read_in_megahertz() {
        assert_eq!(format_mhz(hz(102_300_000)), "102.300");
        assert_eq!(format_mhz(hz(102_312_500)), "102.3125");
        assert_eq!(format_mhz(hz(94_000_001)), "94.000001");
        assert_eq!(parse_mhz(" 102.3 "), Some(hz(102_300_000)));
        assert_eq!(parse_mhz("102,3125"), Some(hz(102_312_500)));
        for bad in ["", "loud", "-3", "0", "inf", "1e30"] {
            assert_eq!(parse_mhz(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_boxes_show_the_station_and_the_centre() {
        let mut shown = state(false, None);
        shown.device.center = hz(102_044_000);
        let model = model(1, shown);
        assert_eq!(model.text_of(Target::Station), "102.300");
        assert_eq!(model.text_of(Target::Center), "102.044");
        assert_eq!(ViewModel::default().text_of(Target::Station), "");
    }

    #[test]
    fn the_marker_and_the_axis_follow_the_tuning() {
        let mut shown = state(false, None);
        shown.device.center = hz(102_044_000);
        let model = model(1, shown);
        // 256 kHz above the middle of 2.048 MHz is five eighths of the way across.
        let (at, width) = model.marker().expect("a marker");
        assert!((at - 0.625).abs() < 1e-6, "{at}");
        assert!((width - 200.0 / 2_048.0).abs() < 1e-6, "{width}");
        assert_eq!(
            model.axis_labels(),
            ["101.02", "101.53", "102.04", "102.56", "103.07"]
        );
        assert_eq!(ViewModel::default().marker(), None);
        assert_eq!(ViewModel::default().axis_labels(), Vec::<String>::new());
    }

    #[test]
    fn a_click_tunes_to_the_nearest_step() {
        let mut shown = state(false, None);
        shown.device.center = hz(94_744_000);
        let mut model = model(1, shown);
        let to = |frequency| {
            Some(Command::SetVfoFrequency {
                vfo: VfoId(0),
                frequency: hz(frequency),
            })
        };
        // The middle is 94.744, so with 100 kHz steps 94.7.
        assert_eq!(model.click(0.5), to(94_700_000));
        // A quarter across 2.048 MHz is 512 kHz below the middle: 94.232.
        assert_eq!(model.click(0.25), to(94_200_000));
        model.choose_step(3); // 1 kHz
        assert_eq!(model.click(0.25), to(94_232_000));
        // Off either end counts as the end.
        assert_eq!(model.click(-3.0), to(93_720_000));
        assert_eq!(model.click(7.0), to(95_768_000));
        assert_eq!(ViewModel::default().click(0.5), None);
    }

    #[test]
    fn typing_sends_the_frequency_or_says_it_is_not_one() {
        let mut model = model(1, state(false, Some("r0")));
        assert_eq!(
            model.submit(Target::Station, "94.3"),
            Some(Command::SetVfoFrequency {
                vfo: VfoId(0),
                frequency: hz(94_300_000)
            })
        );
        assert_eq!(
            model.submit(Target::Center, "94"),
            Some(Command::SetCenterFrequency(hz(94_000_000)))
        );
        assert_eq!(model.submit(Target::Station, "abc"), None);
        assert!(model.error().contains("abc"));
        assert!(model.submit(Target::Station, "94.3").is_some());
        assert_eq!(model.error(), "");
    }

    #[test]
    fn the_step_suits_the_mode_until_one_is_chosen() {
        let mut wide = model(1, state(false, None));
        assert_eq!(
            wide.step(Target::Station, 1),
            Some(Command::StepVfoFrequency {
                vfo: VfoId(0),
                by_hz: 100_000
            })
        );
        let mut narrow = state(false, None);
        narrow.vfos[0].settings.mode = DemodMode::FmNarrow;
        let mut narrow = model(1, narrow);
        assert_eq!(
            narrow.step(Target::Center, -1),
            Some(Command::StepCenterFrequency(-12_500))
        );
        narrow.choose_step(3);
        assert_eq!(
            narrow.step(Target::Center, 2),
            Some(Command::StepCenterFrequency(2_000))
        );
        narrow.choose_step(99);
        assert_eq!(narrow.step_index(), 3);
        assert_eq!(
            ViewModel::step_names()[..4],
            ["10 Hz", "100 Hz", "500 Hz", "1 kHz"]
        );
        assert_eq!(ViewModel::step_names()[NARROW_STEP], "12.5 kHz");
        let mut usb = state(false, None);
        usb.vfos[0].settings.mode = DemodMode::SsbUpper;
        assert_eq!(
            model(1, usb).step(Target::Station, 1),
            Some(Command::StepVfoFrequency {
                vfo: VfoId(0),
                by_hz: 100
            })
        );
    }

    #[test]
    fn scrolling_adds_up_to_notches() {
        let mut model = model(1, state(false, None));
        let up = |by_hz| {
            Some(Command::StepVfoFrequency {
                vfo: VfoId(0),
                by_hz,
            })
        };
        assert_eq!(model.scroll(Target::Station, 60.0), up(100_000));
        assert_eq!(model.scroll(Target::Station, 120.0), up(200_000));
        // A trackpad: four small amounts make one notch.
        for _ in 0..3 {
            assert_eq!(model.scroll(Target::Station, 15.0), None);
        }
        assert_eq!(model.scroll(Target::Station, 15.0), up(100_000));
        // Turning back, or moving to the other box, starts afresh.
        assert_eq!(model.scroll(Target::Station, 40.0), None);
        assert_eq!(model.scroll(Target::Station, -60.0), up(-100_000));
        assert_eq!(model.scroll(Target::Station, 40.0), None);
        assert_eq!(model.scroll(Target::Center, 40.0), None);
    }

    #[test]
    fn the_frame_rate_is_typed_or_stepped_within_its_limits() {
        let mut model = ViewModel::default();
        assert_eq!(model.step_frame_rate(1), None, "not known yet");
        model.apply(Event::State(state(false, None)));
        let start = model.frame_rate().expect("rate");
        let set = |rate| Command::SetFrameRate(FrameRate::new(rate).expect("fps"));
        // Quick presses add up before any answer has come.
        assert_eq!(model.step_frame_rate(1), Some(set(start + 1)));
        assert_eq!(model.step_frame_rate(1), Some(set(start + 2)));
        assert_eq!(model.submit_frame_rate(" 60 "), Some(set(60)));
        assert_eq!(model.step_frame_rate(1), None);
        assert_eq!(model.submit_frame_rate("5"), Some(set(5)));
        assert_eq!(model.step_frame_rate(-1), None);
        assert_eq!(model.frame_rate_text(), "5");
        for wrong in ["4", "61", "2.5", "", "fast"] {
            assert_eq!(model.submit_frame_rate(wrong), None, "{wrong}");
        }
        assert_eq!(model.frame_rate_text(), "5");
    }
}
