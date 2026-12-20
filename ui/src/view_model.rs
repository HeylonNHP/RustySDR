//! What the window shows, worked out from the engine's events. Plain Rust, so it is tested
//! without a window.

use messages::{
    CarrierLock, Command, DemodMode, DeviceId, DeviceInfo, Event, Frequency, Gain, RecordingReport,
    RecordingSettings, StateSnapshot, TunerBandwidth, ZeroTail,
};

mod controls;
mod model;
mod radio;
mod recording;
mod scanner;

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
    /// How much stereo is being decoded, 0 to 1, while receiving wide FM.
    stereo: Option<f32>,
    /// A zero-tail setting sent and not yet answered, so that a second change builds on it.
    /// The state is left as the engine reported it: what is saved is told from its changes.
    pending_tail: Option<ZeroTail>,
    /// The same for the recording settings.
    pending_recording: Option<RecordingSettings>,
    /// How the last or present recording is going.
    report: Option<RecordingReport>,
    /// What the scanner is doing.
    scan: messages::ScanPhase,
    /// What the scanner window holds.
    scanner: scanner::ScannerPanel,
    /// Scrolling not yet amounting to a notch, and over which box.
    scrolled: Option<(Target, f32)>,
    /// What to start once the receiver is first running.
    after_start: AfterStart,
    /// What the window asks about the noise-reduction model file.
    model: model::ModelPrompt,
}

/// What was asked for on the command line and needs a running receiver.
#[derive(Debug, Clone, Copy, Default)]
struct AfterStart {
    scan: bool,
    record: bool,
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
                    self.stereo = None;
                    self.losing = false;
                }
                self.frame_rate = Some(state.frame_rate.per_second());
                // A new recording begins with a clean report.
                if state.recording.active && self.report.as_ref().is_some_and(|r| r.ended) {
                    self.report = None;
                }
                self.state = Some(state);
                self.pending_tail = None;
                self.pending_recording = None;
            },
            Event::GainSteps(steps) => self.gain_steps = steps,
            Event::Level {
                db,
                squelch_open,
                carrier,
                stereo,
            } => {
                self.level = Some((db, squelch_open));
                self.carrier = carrier;
                self.stereo = stereo;
            },
            Event::Recording(report) => self.report = Some(report),
            Event::Scan(report) => {
                self.scan = report.phase;
                self.scanner.message = String::from(match report.reason {
                    Some(messages::ScanEnd::Tuned) => {
                        "The scan stopped because the radio was tuned or its settings changed."
                    },
                    Some(messages::ScanEnd::ReceiverStopped) => {
                        "The scan stopped with the receiver."
                    },
                    Some(messages::ScanEnd::Requested) | None => "",
                });
            },
            Event::Error(message) => {
                // A receiver that would not start takes what was to follow with it: starting it
                // by hand later should not record or scan unasked.
                if !self.running() {
                    self.after_start = AfterStart::default();
                }
                self.error = Some(message);
            },
            Event::TunerFilters(filters) => self.filters = filters,
            Event::Losing(losing) => self.losing = losing,
            // For the meter, which takes them first.
            Event::Counts(_) => {},
            Event::ModelNeeded => self.model.needed(),
            Event::ModelDownload(download) => {
                if let Some(message) = self.model.download(download) {
                    self.error = Some(message);
                }
            },
        }
        true
    }

    /// Scan, record, or both, as soon as the receiver is running.
    pub(crate) fn after_start(&mut self, scan: bool, record: bool) {
        self.after_start = AfterStart { scan, record };
    }

    /// The commands for that, once: none until the receiver runs, and none after.
    pub(crate) fn take_after_start(&mut self) -> Vec<Command> {
        if !self.running() {
            return Vec::new();
        }
        let AfterStart { scan, record } = std::mem::take(&mut self.after_start);
        let mut commands = Vec::new();
        if scan {
            match self.scan_setup() {
                Ok(setup) => commands.push(Command::StartScan(setup)),
                // On the main window: the scanner's is not open.
                Err(reason) => self.error = Some(format!("The scan could not start. {reason}")),
            }
        }
        if record {
            commands.push(Command::StartRecording);
        }
        commands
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
        if state.running && self.scanning() {
            return format!("Scanning. {}", self.scan_status_text());
        }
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
        if self.scanning() {
            return None;
        }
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
        if self.scanning() {
            return None;
        }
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
        if self.scanning() {
            return None;
        }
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
pub(crate) mod tests;
