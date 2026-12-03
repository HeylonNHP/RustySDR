//! The engine's side of the interface: turns [`Command`]s into actions and reports [`Event`]s.
//!
//! [`spawn`] starts a thread that owns the running [`Session`] and the sound output. The radio and
//! the sound device are opened on that thread, never on the interface's. It reaches the hardware
//! through [`Backend`], so it is tested with a synthetic radio and no sound card.

use std::thread::JoinHandle;
use std::time::Duration;

use flume::{Receiver, RecvTimeoutError, Sender};
use messages::{
    Command, DeviceId, DeviceInfo, DeviceSettings, Event, FrameRate, Frequency, StateSnapshot,
    VfoId, VfoSettings, VfoState, Volume,
};
use ringbuf::HeapCons;

use crate::demod::worker::audio_ring;
use crate::device::{DeviceError, OpenRadio};
use crate::runner::{ListenSettings, RunnerError, Session};
use crate::tuning::{self, Tuning};

/// How often the thread looks at a running session when no command arrives.
const POLL: Duration = Duration::from_millis(100);

/// The hardware the controller drives.
pub trait Backend {
    /// The radios attached now.
    fn devices(&mut self) -> Vec<DeviceInfo>;
    /// Open one of them.
    fn open_radio(&mut self, id: &DeviceId) -> Result<OpenRadio, DeviceError>;
    /// Find the sound output, before anything is played.
    fn open_audio(&mut self) -> Result<Box<dyn AudioSink>, String>;
}

/// Sound that is playing. It stops when dropped.
pub trait Sound {
    /// How many times it has run out of audio.
    fn underruns(&self) -> u64;
}

/// A sound output that has been found but is not playing yet.
pub trait AudioSink {
    /// The rate the audio must be made at.
    fn rate_hz(&self) -> u32;
    /// Start playing the ring.
    fn play(
        self: Box<Self>,
        ring: HeapCons<f32>,
        volume: Volume,
        muted: bool,
    ) -> Result<Box<dyn Sound>, String>;
}

/// What the controller starts from.
#[derive(Debug, Clone)]
pub struct Defaults {
    /// The station and how to receive it. `output_rate_hz` is set from the sound device at
    /// Start.
    pub listen: ListenSettings,
    pub volume: Volume,
    pub muted: bool,
    pub frame_rate: FrameRate,
}

/// Start the controller thread. It runs until it is sent [`Command::Quit`] or the command
/// channel closes, and then stops whatever is running.
///
/// `backend` is built on the new thread, so what it holds need not be `Send`.
///
/// # Errors
///
/// Returns an error if the thread cannot start.
pub fn spawn<B: Backend>(
    backend: impl FnOnce() -> B + Send + 'static,
    defaults: Defaults,
    commands: Receiver<Command>,
    events: Sender<Event>,
) -> std::io::Result<JoinHandle<()>> {
    let mut defaults = defaults;
    let listen = &mut defaults.listen;
    if listen.center.is_none() {
        listen.center = tuning::place(listen.frequency, listen.sample_rate, listen.width)
            .map(|placed| placed.center);
    }
    let span = tracing::Span::current();
    std::thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            let _entered = span.enter();
            Controller {
                backend: backend(),
                defaults,
                events,
                devices: Vec::new(),
                selected: None,
                running: None,
            }
            .run(&commands);
        })
}

/// A session and the sound playing from it. The sound stops first when this is dropped.
struct Running {
    /// Declared first so that it is dropped, and the sound stops, before the session.
    sound: Box<dyn Sound>,
    session: Session,
    /// What has been logged so far, so only news is logged.
    underruns: u64,
    samples_lost: u64,
    underrun_reports: u32,
    loss_reports: u32,
}

struct Controller<B> {
    backend: B,
    defaults: Defaults,
    events: Sender<Event>,
    devices: Vec<DeviceInfo>,
    selected: Option<DeviceId>,
    running: Option<Running>,
}

impl<B: Backend> Controller<B> {
    fn run(mut self, commands: &Receiver<Command>) {
        self.find_devices();
        loop {
            match commands.recv_timeout(POLL) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => self.watch(),
            }
        }
        self.stop();
        tracing::info!(event = "controller_stopped", "finished");
    }

    fn handle(&mut self, command: Command) {
        // A scroll wheel sends many tuning commands, so they are only logged when debugging.
        if matches!(
            command,
            Command::SetVfoFrequency { .. }
                | Command::StepVfoFrequency { .. }
                | Command::SetCenterFrequency(_)
                | Command::StepCenterFrequency(_)
        ) {
            tracing::debug!(event = "command", command = ?command, "received");
        } else {
            tracing::info!(event = "command", command = ?command, "received");
        }
        match command {
            Command::FindDevices => self.find_devices(),
            Command::SelectDevice(id) => self.select(id),
            Command::Start => self.start(),
            Command::Stop => {
                self.stop();
                self.send_state();
            },
            // Handled by the loop.
            Command::Quit => {},
            Command::SetVfoFrequency { vfo, frequency } => {
                if self.known(vfo) {
                    self.tune_station(frequency);
                }
            },
            Command::StepVfoFrequency { vfo, by_hz } => {
                if self.known(vfo) {
                    match stepped(self.defaults.listen.frequency, by_hz) {
                        Some(frequency) => self.tune_station(frequency),
                        None => self.refuse_tuning(),
                    }
                }
            },
            Command::SetCenterFrequency(center) => self.move_center(center),
            Command::StepCenterFrequency(by_hz) => match stepped(self.tuning().center, by_hz) {
                Some(center) => self.move_center(center),
                None => self.refuse_tuning(),
            },
            Command::SetSampleRate(_)
            | Command::SetGain(_)
            | Command::SetTunerAgc(_)
            | Command::SetRtlAgc(_)
            | Command::SetDcBlock(_)
            | Command::SetMode { .. }
            | Command::SetChannelWidth { .. }
            | Command::SetDeEmphasis { .. }
            | Command::SetSquelch { .. }
            | Command::SetVolume { .. }
            | Command::SetMuted { .. }
            | Command::SetFrameRate(_) => {
                tracing::warn!(event = "command_not_available", command = ?command, "ignored");
            },
        }
    }

    /// Where the radio and the station are now, or will be at Start.
    fn tuning(&self) -> Tuning {
        let listen = self.defaults.listen;
        Tuning {
            // Filled in by `spawn`; the station itself stands in if it could not be placed.
            center: listen.center.unwrap_or(listen.frequency),
            station: listen.frequency,
        }
    }

    /// Whether there is such a VFO; says so if not.
    fn known(&self, vfo: VfoId) -> bool {
        let known = vfo == VfoId(0);
        if !known {
            self.report(format!("There is no receiver number {}.", vfo.0));
        }
        known
    }

    fn refuse_tuning(&self) {
        self.report("That frequency is out of range.".to_owned());
        self.send_state();
    }

    fn tune_station(&mut self, station: Frequency) {
        let listen = self.defaults.listen;
        match tuning::tune_station(self.tuning(), station, listen.sample_rate, listen.width) {
            Some(new) => self.retune(new),
            None => self.refuse_tuning(),
        }
    }

    fn move_center(&mut self, center: Frequency) {
        let listen = self.defaults.listen;
        self.retune(tuning::move_center(
            self.tuning(),
            center,
            listen.sample_rate,
            listen.width,
        ));
    }

    /// Apply a new tuning, live if receiving. If the radio refuses, the old one stands.
    fn retune(&mut self, new: Tuning) {
        if let Some(running) = &mut self.running
            && let Err(error) = running.session.retune(new.center, new.station)
        {
            tracing::warn!(event = "retune_failed", center_hz = new.center.hz(), %error);
            self.report(format!(
                "The radio would not tune to {:.3} MHz.",
                new.station.hz() as f64 / 1e6
            ));
        } else {
            self.defaults.listen.center = Some(new.center);
            self.defaults.listen.frequency = new.station;
        }
        self.send_state();
    }

    fn send(&self, event: Event) {
        // A closed channel means the interface has gone; the loop ends with the command channel.
        let _ = self.events.send(event);
    }

    fn report(&self, message: String) {
        tracing::error!(event = "user_error", message = %message, "shown to the user");
        self.send(Event::Error(message));
    }

    /// Look for radios. Exactly one is chosen without asking.
    fn find_devices(&mut self) {
        self.devices = self.backend.devices();
        tracing::info!(
            event = "devices_found",
            count = self.devices.len(),
            "looked for radios"
        );
        let still_there = self
            .selected
            .as_ref()
            .is_some_and(|id| self.devices.iter().any(|d| d.id == *id));
        if !still_there {
            self.selected = match self.devices.as_slice() {
                [only] => Some(only.id.clone()),
                _ => None,
            };
        }
        self.send(Event::DevicesFound(self.devices.clone()));
        self.send_state();
    }

    fn select(&mut self, id: DeviceId) {
        if self.running.is_some() {
            self.report("Stop the receiver before choosing another radio.".to_owned());
        } else if self.devices.iter().any(|d| d.id == id) {
            self.selected = Some(id);
        } else {
            self.report("That radio is no longer there. Look for radios again.".to_owned());
        }
        self.send_state();
    }

    fn start(&mut self) {
        if self.running.is_some() {
            return;
        }
        match self.try_start() {
            Ok(running) => self.running = Some(running),
            Err(message) => self.report(message),
        }
        self.send_state();
    }

    fn try_start(&mut self) -> Result<Running, String> {
        let Some(id) = self.selected.clone() else {
            return Err(if self.devices.is_empty() {
                "No radio found. Plug one in, then look for radios again.".to_owned()
            } else {
                "Choose a radio first.".to_owned()
            });
        };
        // The sound output first: it decides the audio rate, and failing early leaves the radio
        // untouched.
        let sink = self.backend.open_audio()?;
        let open = self
            .backend
            .open_radio(&id)
            .map_err(|error| device_message(&error))?;
        let settings = ListenSettings {
            output_rate_hz: sink.rate_hz(),
            ..self.defaults.listen
        };
        let (producer, consumer) = audio_ring(sink.rate_hz() as usize / 2)
            .map_err(|error| format!("Could not set up the audio: {error}."))?;
        let session = Session::start(open, settings, producer).map_err(|error| match error {
            RunnerError::Device(device) => device_message(&device),
            other => format!("The receiver could not start: {other}."),
        })?;
        let sound = sink.play(consumer, self.defaults.volume, self.defaults.muted)?;
        Ok(Running {
            sound,
            session,
            underruns: 0,
            samples_lost: 0,
            underrun_reports: 0,
            loss_reports: 0,
        })
    }

    /// Stop whatever is running. Returns whether a fault was reported while doing so.
    fn stop(&mut self) -> bool {
        let Some(Running { sound, session, .. }) = self.running.take() else {
            return false;
        };
        drop(sound);
        if let Err(error) = session.stop() {
            self.report(match error {
                RunnerError::Device(device) => device_message(&device),
                other => format!("The receiver stopped with a fault: {other}."),
            });
            return true;
        }
        false
    }

    /// Log new losses, and notice a radio that has stopped sending, for example because it was
    /// unplugged.
    fn watch(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        let status = running.session.status();
        let underruns = running.sound.underruns();
        // A few are warnings; after that it is a steady fault, so say less (CLAUDE.md 4.3).
        if underruns > running.underruns {
            match news(&mut running.underrun_reports, underruns, running.underruns) {
                Some(News::Warn) => {
                    tracing::warn!(
                        event = "audio_underrun",
                        underruns,
                        "the sound ran out of audio"
                    );
                },
                Some(News::Info) => {
                    tracing::info!(
                        event = "audio_underrun",
                        underruns,
                        "still running out of audio"
                    );
                },
                None => {},
            }
            running.underruns = underruns;
        }
        let samples_lost = status.samples_lost;
        if samples_lost > running.samples_lost {
            // Counted in samples, so a "step" is about a second of them.
            let step = u64::from(self.defaults.listen.sample_rate.hz());
            match news(
                &mut running.loss_reports,
                samples_lost / step * NEWS_EVERY,
                running.samples_lost / step * NEWS_EVERY,
            ) {
                Some(News::Warn) => tracing::warn!(
                    event = "samples_lost",
                    samples_lost,
                    "the demodulator is not keeping up with the radio",
                ),
                Some(News::Info) => tracing::info!(
                    event = "samples_lost",
                    samples_lost,
                    "the demodulator is still not keeping up",
                ),
                None => {},
            }
            running.samples_lost = samples_lost;
        }
        if !status.capture_running {
            if !self.stop() {
                self.report("The radio stopped sending samples.".to_owned());
            }
            self.find_devices();
        }
    }

    fn send_state(&self) {
        let listen = self.defaults.listen;
        self.send(Event::State(StateSnapshot {
            running: self.running.is_some(),
            selected_device: self.selected.clone(),
            device: DeviceSettings {
                center: self.tuning().center,
                sample_rate: listen.sample_rate,
                gain: listen.gain.unwrap_or_default(),
                tuner_agc: listen.gain.is_none(),
                rtl_agc: false,
                dc_block: listen.dc_block,
            },
            vfos: vec![VfoState {
                id: VfoId(0),
                settings: VfoSettings {
                    frequency: listen.frequency,
                    mode: listen.mode,
                    channel_width: listen.width,
                    de_emphasis: listen.de_emphasis,
                    squelch: listen.squelch,
                    volume: self.defaults.volume,
                    muted: self.defaults.muted,
                },
            }],
            active_vfo: VfoId(0),
            frame_rate: self.defaults.frame_rate,
        }));
    }
}

/// How many new faults are logged as warnings before they count as a steady state.
const NEWS_WARNINGS: u32 = 5;
/// After that, one line each time the count passes a multiple of this.
const NEWS_EVERY: u64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    Warn,
    Info,
}

/// Whether a count that has just risen from `before` to `now` is worth a log line.
fn news(reports: &mut u32, now: u64, before: u64) -> Option<News> {
    if *reports < NEWS_WARNINGS {
        *reports += 1;
        Some(News::Warn)
    } else if now / NEWS_EVERY > before / NEWS_EVERY {
        Some(News::Info)
    } else {
        None
    }
}

/// `from` moved by `by_hz`, if that is still a frequency.
fn stepped(from: Frequency, by_hz: i64) -> Option<Frequency> {
    from.hz()
        .checked_add_signed(by_hz)
        .and_then(Frequency::from_hz)
}

/// A radio error in plain words, with what to do about it.
fn device_message(error: &DeviceError) -> String {
    match error {
        DeviceError::NotFound { .. } => {
            "The radio is no longer there. Plug it in and look for radios again.".to_owned()
        },
        DeviceError::Busy { .. } => {
            "Another program is using the radio. Close it, then press Start again.".to_owned()
        },
        DeviceError::AccessDenied { .. } => {
            "No permission to use the radio. On Linux, install the RTL-SDR udev rules and plug \
             the radio in again."
                .to_owned()
        },
        DeviceError::Disconnected { .. } => {
            "The radio stopped responding. Check that it is still plugged in.".to_owned()
        },
        DeviceError::Open { .. }
        | DeviceError::Control { .. }
        | DeviceError::Unsupported(_)
        | DeviceError::Io(_) => format!("The radio reported a problem: {error}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steady_fault_is_logged_less_and_less() {
        let mut reports = 0;
        let lines: Vec<_> = (1..=500_u64)
            .filter_map(|count| news(&mut reports, count, count - 1))
            .collect();
        assert_eq!(lines.iter().filter(|n| **n == News::Warn).count(), 5);
        assert_eq!(lines.iter().filter(|n| **n == News::Info).count(), 10);
    }
}
