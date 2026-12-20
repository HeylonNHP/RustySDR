//! What the window does by itself once it is open.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::measure::Measure;
use crate::saved::{ChannelLists, ModelDownloads};

/// What was asked for on the command line, and how the program is asked to end from outside.
#[derive(Debug, Default)]
pub struct Startup {
    /// Start receiving.
    pub start: bool,
    /// Once receiving, start the scanner with what its window holds.
    pub scan: bool,
    /// Once receiving, start recording.
    pub record: bool,
    /// Time a run and close.
    pub measure: Option<Measure>,
    /// Once set, the window closes as if by hand.
    pub quit: Arc<AtomicBool>,
    /// The saved channel lists. Without them the scanner window offers none.
    pub channel_lists: Option<ChannelLists>,
    /// Fetching the neural model. Without it nothing is offered.
    pub models: Option<ModelDownloads>,
}
