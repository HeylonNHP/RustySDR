//! What the window shows, worked out from the engine's events. Plain Rust, so it is tested
//! without a window.

use messages::{Command, DeviceId, DeviceInfo, Event, StateSnapshot};

#[derive(Debug, Default)]
pub(crate) struct ViewModel {
    devices: Vec<DeviceInfo>,
    state: Option<StateSnapshot>,
    error: Option<String>,
}

impl ViewModel {
    /// Take an event. Returns whether anything shown may have changed.
    pub(crate) fn apply(&mut self, event: Event) -> bool {
        match event {
            Event::DevicesFound(devices) => self.devices = devices,
            Event::State(state) => self.state = Some(state),
            Event::Error(message) => self.error = Some(message),
            // Shown from step 7c and 7d.
            Event::GainSteps(_) | Event::Spectrum(_) | Event::Losses { .. } => return false,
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
                |vfo| {
                    format!(
                        "Receiving on {:.3} MHz.",
                        vfo.settings.frequency.hz() as f64 / 1e6
                    )
                },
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

#[cfg(test)]
mod tests {
    use messages::{
        ChannelWidth, DeEmphasis, DemodMode, DeviceSettings, FrameRate, Frequency, Gain,
        SampleRate, VfoId, VfoSettings, VfoState, Volume,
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

    fn state(running: bool, selected: Option<&str>) -> StateSnapshot {
        let frequency = Frequency::from_hz(102_300_000).expect("frequency");
        StateSnapshot {
            running,
            selected_device: selected.map(|id| DeviceId(id.to_owned())),
            device: DeviceSettings {
                center: frequency,
                sample_rate: SampleRate::from_hz(2_048_000).expect("rate"),
                gain: Gain::default(),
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
                    de_emphasis: DeEmphasis::Us50,
                    squelch: None,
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
}
