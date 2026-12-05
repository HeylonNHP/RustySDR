//! What the window wants kept for next time, and what it was kept as.
//!
//! The window only says which setting changed; the binary writes it to the config.

use messages::{CaptureDelay, DeviceSettings, FrameRate, SampleRate, TunerBandwidth, VfoSettings};

/// The panel's sections, by the names they are saved under.
pub(crate) const SECTIONS: [&str; 5] = ["radio", "receiver", "audio", "display", "diagnostics"];

/// One setting that changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    FrameRate(FrameRate),
    SampleRate(SampleRate),
    CaptureDelay(Option<CaptureDelay>),
    TunerBandwidth(Option<TunerBandwidth>),
    ColorMap(&'static str),
    AutomaticRange(bool),
    NewRowsOnly(bool),
    FloorDb(f32),
    RangeDb(f32),
    /// The window's size when not maximized, in logical pixels.
    WindowSize {
        width: u32,
        height: u32,
    },
    Maximized(bool),
    PanelShown(bool),
    PanelOnRight(bool),
    PanelWidth(u32),
    /// The names of the sections folded shut.
    FoldedSections(Vec<&'static str>),
    /// How the receiver is set, all together.
    Tuned {
        device: DeviceSettings,
        vfo: VfoSettings,
    },
}

/// How the window was left, to open it that way again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub panel_shown: bool,
    pub panel_on_right: bool,
    pub panel_width: u32,
    pub folded_sections: Vec<String>,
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
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout {
            width: 1_000,
            height: 700,
            maximized: false,
            panel_shown: true,
            panel_on_right: false,
            panel_width: 300,
            folded_sections: Vec::new(),
        }
    }

    #[test]
    fn a_size_is_saved_once_it_holds_and_never_while_maximized() {
        let mut watch = WindowWatch::new(&layout());
        assert_eq!(watch.observe((1_000, 700), false), []);
        assert_eq!(watch.observe((1_000, 700), false), [], "nothing new");
        assert_eq!(watch.observe((1_100, 700), false), [], "still moving");
        assert_eq!(watch.observe((1_200, 800), false), []);
        assert_eq!(
            watch.observe((1_200, 800), false),
            [Saved::WindowSize {
                width: 1_200,
                height: 800
            }]
        );
        assert_eq!(watch.observe((1_920, 1_050), true), []);
        assert_eq!(
            watch.observe((1_920, 1_050), true),
            [Saved::Maximized(true)]
        );
        assert_eq!(watch.observe((1_200, 800), false), []);
        assert_eq!(
            watch.observe((1_200, 800), false),
            [Saved::Maximized(false)]
        );
    }
}
