//! What the window asks about the noise-reduction model file: whether to fetch it, and how the
//! fetching is going. The downloading itself is the binary's.

use messages::{Command, ModelDownload, NoiseMethod};

use super::ViewModel;

/// The question and the progress shown under the noise-reduction method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    /// Nothing to ask.
    #[default]
    Hidden,
    /// Asking whether to download.
    Asking,
    /// Downloading, with the bytes so far and in all, if known.
    Downloading { received: u64, total: Option<u64> },
}

/// The phase, and whether a finished download means trying the method again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ModelPrompt {
    phase: Phase,
    retry: bool,
}

impl ModelPrompt {
    pub(super) fn needed(&mut self) {
        // A download already going is not asked about again.
        if !matches!(self.phase, Phase::Downloading { .. }) {
            self.phase = Phase::Asking;
        }
    }

    /// Take a report. Returns a message to show the user, if it failed.
    pub(super) fn download(&mut self, download: ModelDownload) -> Option<String> {
        match download {
            ModelDownload::Progress { received, total } => {
                self.phase = Phase::Downloading { received, total };
                None
            },
            ModelDownload::Finished => {
                self.phase = Phase::Hidden;
                self.retry = true;
                None
            },
            ModelDownload::Failed(message) => {
                self.phase = Phase::Hidden;
                Some(message)
            },
            ModelDownload::Cancelled => {
                self.phase = Phase::Hidden;
                None
            },
        }
    }
}

impl ViewModel {
    /// 0 for nothing to show, 1 for the question, 2 for the progress.
    pub(crate) fn model_phase(&self) -> i32 {
        match self.model.phase {
            Phase::Hidden => 0,
            Phase::Asking => 1,
            Phase::Downloading { .. } => 2,
        }
    }

    /// How much of the file has come, 0 to 1; 0 while the size is not known.
    pub(crate) fn model_fraction(&self) -> f32 {
        match self.model.phase {
            Phase::Downloading {
                received,
                total: Some(total),
            } if total > 0 => (received as f64 / total as f64).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }

    /// The words next to the progress bar.
    pub(crate) fn model_text(&self) -> String {
        let megabytes = |bytes: u64| bytes as f64 / 1_000_000.0;
        match self.model.phase {
            Phase::Hidden => String::new(),
            Phase::Asking => "Neural needs a 10 MB model file, downloaded once from \
                huggingface.co. Download it now?"
                .to_owned(),
            Phase::Downloading {
                received,
                total: Some(total),
            } => format!(
                "Downloading the model: {:.1} of {:.1} MB",
                megabytes(received),
                megabytes(total)
            ),
            Phase::Downloading {
                received,
                total: None,
            } => format!("Downloading the model: {:.1} MB", megabytes(received)),
        }
    }

    /// The user said yes. Shown as downloading at once, before the first report.
    pub(crate) fn model_download_asked(&mut self) {
        self.model.phase = Phase::Downloading {
            received: 0,
            total: None,
        };
    }

    /// The user said no.
    pub(crate) fn model_declined(&mut self) {
        self.model.phase = Phase::Hidden;
    }

    /// Once a download has finished, the choice that started it, to make again. Once only.
    pub(crate) fn take_model_retry(&mut self) -> Option<Command> {
        if !std::mem::take(&mut self.model.retry) {
            return None;
        }
        let index = NoiseMethod::ALL
            .iter()
            .position(|method| *method == NoiseMethod::Neural)?;
        self.choose_noise_method(i32::try_from(index).ok()?)
    }
}

#[cfg(test)]
mod tests;
