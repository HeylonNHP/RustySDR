//! The user interface. It talks to the engine only through `messages`: commands down, events up.

mod canvas;
mod measure;
mod saved;
mod spectrum;
mod startup;
mod view_model;
mod window;

/// The code `slint` makes from `app.slint`. It is not ours to lint.
mod generated {
    #![allow(
        clippy::all,
        clippy::pedantic,
        clippy::nursery,
        clippy::cargo,
        clippy::restriction,
        clippy::unwrap_used,
        missing_debug_implementations,
        missing_docs,
        unsafe_code,
        unused_qualifications,
        trivial_casts,
        trivial_numeric_casts,
        unreachable_pub,
        elided_lifetimes_in_paths
    )]
    slint::include_modules!();
}

pub use measure::{CpuClock, Drawing, Measure, Report};
pub use saved::{
    ChannelListInfo, ChannelLists, Layout, ModelDownloads, Saved, ScannerSaved, ScannerStart,
    Verbose,
};
pub use spectrum::DisplayOptions;
pub use startup::Startup;
pub use window::{UiError, run};
