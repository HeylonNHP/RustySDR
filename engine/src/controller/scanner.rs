//! The controller's part of scanning: starting and ending a scan, and carrying out what the
//! [`Scanner`] decides. The decisions themselves are in `crate::scanner`.

use std::time::{Duration, Instant};

use flume::Receiver;
use messages::{
    Command, Event, ScanEnd, ScanMode, ScanPhase, ScanReport, ScanSetup, SpectrumFrame,
};

use super::{Backend, Controller, capture_of};
use crate::scanner::{Action, Inputs, Scanner};
use crate::tuning::{self, Tuning};

/// How often a scan looks at what has arrived. Much shorter than the usual poll, which would
/// make scanning slow.
pub(super) const SCAN_INTERVAL: Duration = Duration::from_millis(25);

/// A scan in progress.
pub(super) struct ScanRun {
    scanner: Scanner,
    frames: Receiver<SpectrumFrame>,
}

/// Whether a command moves the radio or the VFO by hand, or changes what the scanner depends on,
/// so a scan cannot go on.
pub(super) fn ends_scan(command: &Command) -> Option<ScanEnd> {
    match command {
        Command::Stop => Some(ScanEnd::ReceiverStopped),
        Command::SetVfoFrequency { .. }
        | Command::StepVfoFrequency { .. }
        | Command::SetCenterFrequency(_)
        | Command::StepCenterFrequency(_)
        | Command::SetSampleRate(_)
        | Command::SetTunerBandwidth(_)
        | Command::SetCaptureDelay(_)
        | Command::SetMode { .. }
        | Command::SetChannelWidth { .. }
        | Command::SetSquelch { squelch: None, .. } => Some(ScanEnd::Tuned),
        _ => None,
    }
}

impl<B: Backend> Controller<B> {
    pub(super) fn handle_scan(&mut self, command: Command) {
        match command {
            Command::StartScan(setup) => self.start_scan(&setup),
            Command::StopScan => self.end_scan(ScanEnd::Requested),
            other => unreachable!("not a scan command: {other:?}"),
        }
        self.send_state();
    }

    /// Why a scan cannot start now, in plain words.
    fn scan_refusal(&self, setup: &ScanSetup) -> Option<&'static str> {
        let listen = &self.defaults.listen;
        if self.running.is_none() {
            Some("Start the receiver before scanning.")
        } else if setup.steps().is_none() {
            Some(match setup.mode {
                ScanMode::Range { .. } => {
                    "That range cannot be scanned. Check that it runs upwards and has fewer than a million steps."
                },
                ScanMode::Channels(_) => "Add some channels to scan first.",
            })
        } else if listen.squelch.is_none() {
            Some(
                "Turn the squelch on before scanning: it decides which signals are worth stopping for.",
            )
        } else if self.defaults.frames.is_none() || listen.spectrum.is_none() {
            Some("The scanner needs the spectrum, which is not being made.")
        } else if listen.delay.is_some() {
            Some("Turn the capture delay off before scanning.")
        } else {
            None
        }
    }

    fn start_scan(&mut self, setup: &ScanSetup) {
        // A scan already going is replaced.
        if self.scan.is_some() {
            self.end_scan(ScanEnd::Requested);
        }
        if let Some(reason) = self.scan_refusal(setup) {
            self.report(reason.to_owned());
            return;
        }
        let Some(queue) = &self.defaults.frames else {
            return;
        };
        let frames = queue.scan_frames();
        // Whatever is queued was made before the scan.
        frames.try_iter().for_each(drop);
        let listen = self.defaults.listen;
        let mut actions = Vec::new();
        let Some(scanner) = Scanner::new(
            setup,
            tuning::reach_hz(capture_of(&listen), listen.width),
            listen.width.hz(),
            self.tuning().center,
            Instant::now(),
            &mut actions,
        ) else {
            self.report("That cannot be scanned.".to_owned());
            return;
        };
        tracing::info!(
            event = "scan_started",
            steps = setup.steps(),
            "scan started"
        );
        self.scan = Some(ScanRun { scanner, frames });
        self.carry_out(&actions);
    }

    /// End the scan, if there is one. The VFO stays where it is, and the sound is as the user
    /// left it.
    pub(super) fn end_scan(&mut self, reason: ScanEnd) {
        if self.scan.take().is_none() {
            return;
        }
        tracing::info!(event = "scan_ended", reason = ?reason, "scan ended");
        self.silence_for_scan(false);
        self.send(Event::Scan(ScanReport {
            phase: ScanPhase::Stopped,
            reason: Some(reason),
        }));
        self.send_state();
    }

    /// Look at what has come in and let the scanner decide.
    pub(super) fn tick_scan(&mut self) {
        let Some(run) = &mut self.scan else { return };
        let Some(running) = &self.running else {
            return;
        };
        let frame = run.frames.try_iter().last();
        let status = running.session.status();
        let Some(squelch) = self.defaults.listen.squelch else {
            // Switched off by a command, which has ended the scan; this is for safety.
            return;
        };
        let mut actions = Vec::new();
        run.scanner.tick(
            Inputs {
                now: Instant::now(),
                frame: frame.as_ref(),
                level_db: status.level_db,
                squelch_open: status.squelch_open,
                squelch_db: squelch.db(),
            },
            &mut actions,
        );
        self.carry_out(&actions);
    }

    fn carry_out(&mut self, actions: &[Action]) {
        for action in actions {
            match *action {
                Action::Silence(silent) => self.silence_for_scan(silent),
                Action::Phase(phase) => {
                    self.send(Event::Scan(ScanReport {
                        phase,
                        reason: None,
                    }));
                    // The window shows the frequency the scanner has stopped on.
                    if matches!(phase, ScanPhase::Holding(_)) {
                        self.send_state();
                    }
                },
                Action::Station(station) => {
                    let listen = self.defaults.listen;
                    match tuning::tune_station(
                        self.tuning(),
                        station,
                        capture_of(&listen),
                        listen.width,
                    ) {
                        Some(new) => self.move_for_scan(new),
                        None => self.scan_failed(),
                    }
                },
                Action::Hop { center, station } => self.move_for_scan(Tuning { center, station }),
            }
            if self.scan.is_none() {
                return;
            }
        }
    }

    fn move_for_scan(&mut self, new: Tuning) {
        if !self.apply_tuning(new) {
            self.end_scan(ScanEnd::Tuned);
        }
    }

    fn scan_failed(&mut self) {
        self.report("The scanner could not reach a frequency, so it has stopped.".to_owned());
        self.end_scan(ScanEnd::Tuned);
    }

    /// Silence the sound while the scan is between signals; otherwise it is the user's.
    fn silence_for_scan(&mut self, silent: bool) {
        self.scan_silenced = silent;
        if let Some(running) = &self.running {
            running.sound.set_muted(silent || self.defaults.muted);
        }
    }
}
