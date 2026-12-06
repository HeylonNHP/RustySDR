//! The controller's part of recording: starting and stopping, and reporting how it is going.

use messages::{Command, Event, RecordingReport};

use super::{Backend, Controller};
use crate::recorder::{self, Recording, RecordingStats};

impl<B: Backend> Controller<B> {
    /// Carry out one of the recording commands.
    pub(super) fn handle_recording(&mut self, command: Command) {
        match command {
            Command::SetRecording(settings) => {
                self.defaults.recording = settings;
                // Only "skip silence" can change under a recording.
                if let Some(recording) = self.running.as_ref().and_then(|r| r.recording.as_ref()) {
                    recording.set_skip_silence(settings.skip_silence);
                }
            },
            Command::SetRecordingFolder(folder) => self.defaults.recording_folder = folder,
            Command::StartRecording => self.start_recording(),
            Command::StopRecording => self.stop_recording(),
            other => unreachable!("not a recording command: {other:?}"),
        }
        self.send_state();
    }

    fn start_recording(&mut self) {
        let frequency = self.defaults.listen.frequency;
        let (settings, folder) = (
            self.defaults.recording,
            self.defaults.recording_folder.clone(),
        );
        let Some(running) = &mut self.running else {
            self.report("Start the receiver before recording.".to_owned());
            return;
        };
        if running.recording.is_some() {
            return;
        }
        match recorder::start(
            &folder,
            settings,
            running.session.output_rate_hz(),
            frequency,
        ) {
            Ok((recording, tap)) => {
                running.session.set_tap(Some(tap));
                running.recording = Some(recording);
            },
            Err(error) => {
                tracing::warn!(event = "recording_not_started", %error);
                self.report(format!("Recording could not start. {error}"));
            },
        }
    }

    /// The user closes the recording.
    fn stop_recording(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(recording) = running.recording.take() else {
            return;
        };
        running.session.set_tap(None);
        self.finish_recording(recording);
    }

    /// Close a recording and send its last report.
    pub(super) fn finish_recording(&self, recording: Recording) {
        let path = recording.path().to_owned();
        let stats = recording.stop();
        self.send(Event::Recording(report(&stats, path, true)));
    }

    /// Report how the recording is going, and end it if the recorder gave up.
    pub(super) fn watch_recording(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(recording) = &running.recording else {
            return;
        };
        let stats = recording.stats();
        if stats.finished {
            // The recorder stopped itself, for example with a full disk.
            let message = stats.error.clone();
            self.stop_recording();
            if let Some(message) = message {
                self.report(format!("The recording stopped. {message}"));
            }
            self.send_state();
            return;
        }
        let path = recording.path().to_owned();
        self.send(Event::Recording(report(&stats, path, false)));
    }
}

fn report(stats: &RecordingStats, path: std::path::PathBuf, ended: bool) -> RecordingReport {
    RecordingReport {
        phase: stats.phase,
        seconds: stats.seconds,
        bytes: stats.bytes,
        dropped_frames: stats.dropped_frames,
        clipped: stats.clipped,
        path,
        ended,
        error: stats.error.clone(),
    }
}
