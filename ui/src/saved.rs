//! What the window wants kept for next time, and what it was kept as.
//!
//! The window only says which setting changed; the binary writes it to the config.

use std::path::PathBuf;

use messages::{
    CaptureDelay, DeviceSettings, FftSize, FrameRate, RecordingFormat, RecordingRate, SampleRate,
    TunerBandwidth, VfoSettings,
};

/// The panel's sections, by the names they are saved under.
pub(crate) const SECTIONS: [&str; 6] = [
    "radio",
    "receiver",
    "audio",
    "recording",
    "display",
    "diagnostics",
];

/// What the scanner window holds, as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct ScannerSaved {
    pub range: bool,
    pub from: String,
    pub to: String,
    pub threshold_db: f32,
    pub settle_ms: String,
    pub resume_s: String,
    pub hold_s: String,
    /// Frequencies the scan never stops on, in hertz.
    pub excluded_hz: Vec<u64>,
}

/// What the scanner window starts with.
#[derive(Debug, Clone, PartialEq)]
pub struct ScannerStart {
    pub settings: ScannerSaved,
    /// The channel list, as CSV.
    pub channels_csv: String,
}

/// One setting that changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    FrameRate(FrameRate),
    FftSize(FftSize),
    SampleRate(SampleRate),
    CaptureDelay(Option<CaptureDelay>),
    TunerBandwidth(Option<TunerBandwidth>),
    ColorMap(&'static str),
    AutomaticRange(bool),
    NewRowsOnly(bool),
    FloorDb(f32),
    RangeDb(f32),
    /// The height of the automatic scale.
    AutoRangeDb(f32),
    /// The window's size when not maximized, in logical pixels.
    WindowSize {
        width: u32,
        height: u32,
    },
    Maximized(bool),
    PanelShown(bool),
    PanelOnRight(bool),
    PanelWidth(u32),
    /// The share of the pictures' height the spectrum takes, in percent.
    PlotPercent(u32),
    RecordingFolder(PathBuf),
    RecordingFormat(RecordingFormat),
    RecordingRate(RecordingRate),
    RecordingStereo(bool),
    RecordingSkipSilence(bool),
    RecordingFlacLevel(messages::FlacLevel),
    /// What the scanner window holds, apart from its channel list.
    Scanner(ScannerSaved),
    /// The scanner's channel list, as CSV.
    ScannerChannels(String),
    /// The names of the sections folded shut.
    FoldedSections(Vec<&'static str>),
    /// How the receiver is set, all together.
    Tuned {
        device: DeviceSettings,
        vfo: VfoSettings,
    },
}

/// How the window was left, to open it that way again.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub panel_shown: bool,
    pub panel_on_right: bool,
    pub panel_width: u32,
    /// The share of the pictures' height the spectrum takes, in percent.
    pub plot_percent: u32,
    pub folded_sections: Vec<String>,
    pub scanner: ScannerStart,
}

/// The switch for detailed logging, which the binary owns. Never saved.
pub struct Verbose {
    pub is_on: Box<dyn Fn() -> bool>,
    /// Switch it; the error is said to the user.
    pub set: Box<dyn Fn(bool) -> Result<(), String>>,
    /// Whether this build leaves most of the detail out.
    pub limited: bool,
}

impl std::fmt::Debug for Verbose {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Verbose")
            .field("limited", &self.limited)
            .finish_non_exhaustive()
    }
}

/// One saved channel list the scanner window can load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelListInfo {
    pub name: String,
    /// Comes with the program: it cannot be replaced or deleted.
    pub built_in: bool,
}

/// The saved channel lists, which the binary owns. Each error is said to the user as given.
#[allow(clippy::type_complexity)]
pub struct ChannelLists {
    /// Every list there is.
    pub list: Box<dyn Fn() -> Result<Vec<ChannelListInfo>, String>>,
    /// The CSV text of a list, by name.
    pub load: Box<dyn Fn(&str) -> Result<String, String>>,
    /// Keep CSV text as a list, by name.
    pub save: Box<dyn Fn(&str, &str) -> Result<(), String>>,
    /// Delete a list, by name.
    pub delete: Box<dyn Fn(&str) -> Result<(), String>>,
}

/// Fetching the neural noise-reduction model, which the binary does. Progress comes back as
/// events.
pub struct ModelDownloads {
    /// Begin the download.
    pub start: Box<dyn Fn()>,
    /// Stop it.
    pub cancel: Box<dyn Fn()>,
}

impl std::fmt::Debug for ModelDownloads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelDownloads").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ChannelLists {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelLists").finish_non_exhaustive()
    }
}

/// Decides when the window's size is worth saving.
///
/// A size counts once it has been seen twice running, so that nothing passing by while the window
/// is dragged or maximized is kept.
#[derive(Debug)]
pub(crate) struct WindowWatch {
    size: (u32, u32),
    maximized: bool,
    seen: Option<((u32, u32), bool)>,
}

impl WindowWatch {
    pub(crate) fn new(layout: &Layout) -> Self {
        Self {
            size: (layout.width, layout.height),
            maximized: layout.maximized,
            seen: None,
        }
    }

    /// The window is now this large. Returns what has changed and settled.
    pub(crate) fn observe(&mut self, size: (u32, u32), maximized: bool) -> Vec<Saved> {
        let now = (size, maximized);
        let settled = self.seen == Some(now);
        self.seen = Some(now);
        let mut changed = Vec::new();
        if !settled {
            return changed;
        }
        if maximized != self.maximized {
            self.maximized = maximized;
            changed.push(Saved::Maximized(maximized));
        }
        // A maximized window's size is the screen's; the one to come back to is kept.
        if !maximized && size != self.size {
            self.size = size;
            changed.push(Saved::WindowSize {
                width: size.0,
                height: size.1,
            });
        }
        changed
    }
}

#[cfg(test)]
mod tests;
