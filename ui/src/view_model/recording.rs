//! The recording panel: what its controls show and what they send.

use std::path::PathBuf;

use messages::{
    Command, FlacLevel, RecordingFormat, RecordingPhase, RecordingRate, RecordingSettings,
};

use super::ViewModel;
use super::controls::index_of;

/// The formats, in the order of the list in the window.
const FORMATS: [RecordingFormat; 2] = [RecordingFormat::Flac, RecordingFormat::Wav];

impl ViewModel {
    /// How recordings are made, as last asked for or else as the engine reports.
    fn recording_settings(&self) -> RecordingSettings {
        self.pending_recording
            .or_else(|| self.state.as_ref().map(|state| state.recording.settings))
            .unwrap_or_default()
    }

    pub(crate) fn recording_active(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.recording.active)
    }

    /// The button works while receiving, and while recording, to end it.
    pub(crate) fn recording_can_toggle(&self) -> bool {
        self.running() || self.recording_active()
    }

    pub(crate) fn recording_button_text(&self) -> &'static str {
        if self.recording_active() {
            "Stop recording"
        } else {
            "Record"
        }
    }

    pub(crate) fn recording_folder(&self) -> String {
        self.state
            .as_ref()
            .map(|state| state.recording.folder.display().to_string())
            .unwrap_or_default()
    }

    pub(crate) fn recording_format_index(&self) -> i32 {
        index_of(&FORMATS, Some(self.recording_settings().format))
    }

    pub(crate) fn recording_rate_names() -> Vec<String> {
        RecordingRate::ALL
            .iter()
            .map(|rate| format!("{} kHz", f64::from(rate.hz()) / 1e3))
            .collect()
    }

    pub(crate) fn recording_rate_index(&self) -> i32 {
        index_of(&RecordingRate::ALL, Some(self.recording_settings().rate))
    }

    pub(crate) fn recording_stereo(&self) -> bool {
        self.recording_settings().stereo
    }

    pub(crate) fn recording_skip_silence(&self) -> bool {
        self.recording_settings().skip_silence
    }

    /// The FLAC compression slider is there only while FLAC is the format.
    pub(crate) fn recording_flac_shown(&self) -> bool {
        self.recording_settings().format == RecordingFormat::Flac
    }

    pub(crate) fn recording_flac_level(&self) -> f32 {
        f32::from(self.recording_settings().flac_level.level())
    }

    pub(crate) fn move_recording_flac_level(&mut self, level: f32) -> Option<Command> {
        let level = level
            .round()
            .clamp(f32::from(FlacLevel::MIN), f32::from(FlacLevel::MAX));
        let level = FlacLevel::new(level as u8)?;
        if level == self.recording_settings().flac_level {
            return None;
        }
        Some(self.change_recording(|settings| settings.flac_level = level))
    }

    fn change_recording(&mut self, change: impl FnOnce(&mut RecordingSettings)) -> Command {
        let mut settings = self.recording_settings();
        change(&mut settings);
        self.error = None;
        self.pending_recording = Some(settings);
        Command::SetRecording(settings)
    }

    pub(crate) fn choose_recording_format(&mut self, index: i32) -> Option<Command> {
        let format = *FORMATS.get(usize::try_from(index).ok()?)?;
        Some(self.change_recording(|settings| settings.format = format))
    }

    pub(crate) fn choose_recording_rate(&mut self, index: i32) -> Option<Command> {
        let rate = *RecordingRate::ALL.get(usize::try_from(index).ok()?)?;
        Some(self.change_recording(|settings| settings.rate = rate))
    }

    pub(crate) fn set_recording_stereo(&mut self, on: bool) -> Command {
        self.change_recording(|settings| settings.stereo = on)
    }

    pub(crate) fn set_recording_skip_silence(&mut self, on: bool) -> Command {
        self.change_recording(|settings| settings.skip_silence = on)
    }

    /// A folder was typed and Enter pressed.
    pub(crate) fn submit_recording_folder(&mut self, text: &str) -> Option<Command> {
        let text = text.trim();
        if text.is_empty() {
            self.error = Some("Type the folder to record into.".to_owned());
            return None;
        }
        self.error = None;
        // Made absolute here, so the folder saved is the one used, whatever the directory
        // the program is started from next time.
        let folder = std::path::absolute(text).unwrap_or_else(|_| PathBuf::from(text));
        Some(Command::SetRecordingFolder(folder))
    }

    /// The Record or Stop button.
    pub(crate) fn toggle_recording(&mut self) -> Option<Command> {
        self.error = None;
        if self.recording_active() {
            Some(Command::StopRecording)
        } else if self.running() {
            Some(Command::StartRecording)
        } else {
            None
        }
    }

    /// How the recording is going, or what became of the last one.
    pub(crate) fn recording_text(&self) -> String {
        let Some(report) = &self.report else {
            return if self.running() {
                String::new()
            } else {
                "Start the receiver to record.".to_owned()
            };
        };
        let mut text = match (report.ended, report.phase) {
            (true, _) => format!(
                "Saved {} ({}, {})",
                report
                    .path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
                duration(report.seconds),
                size(report.bytes)
            ),
            (false, RecordingPhase::Recording) => {
                format!(
                    "Recording {}, {}",
                    duration(report.seconds),
                    size(report.bytes)
                )
            },
            (false, RecordingPhase::Paused) => format!(
                "Paused until the squelch opens: {}, {}",
                duration(report.seconds),
                size(report.bytes)
            ),
        };
        if let Some(error) = &report.error {
            text = format!("{text}. It stopped: {error}");
        }
        if report.dropped_frames > 0 {
            text.push_str(". Some audio was lost: the computer could not keep up");
        }
        if report.clipped > 0 {
            text.push_str(". Some of it was too loud and is cut off");
        }
        text
    }
}

/// Minutes and seconds, with hours when there are any.
fn duration(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (whole / 3_600, whole / 60 % 60, whole % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else {
        format!("{} kB", bytes.div_ceil(1_000))
    }
}

#[cfg(test)]
mod tests;
