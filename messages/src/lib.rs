//! Types shared between the engine and the user interface.
//!
//! The user interface sends [`Command`]s down and the engine sends [`Event`]s up. Every value is a
//! checked type, so neither side handles raw numbers or strings. Nothing here reads or writes files.

mod domain;
mod protocol;
mod scan;

pub use domain::{
    AgcSpeed, AmDetector, AudioCut, CaptureDelay, CarrierLock, ChannelWidth, DeEmphasis, DemodMode,
    DeviceId, DirectSampling, FftSize, FlacLevel, FrameRate, Frequency, FrequencyCorrection, Gain,
    Hardware, NoiseBlanking, NoiseMethod, NoiseReduction, RecordingFormat, RecordingPhase,
    RecordingRate, RecordingSettings, SampleRate, Squelch, StereoMode, StereoThreshold, Tone,
    TunerBandwidth, VfoId, Volume, ZeroTail,
};
pub use protocol::{
    Command, Counts, DeviceInfo, DeviceSettings, Event, ModelDownload, RecordingReport,
    RecordingSetup, SpectrumFrame, StateSnapshot, VfoSettings, VfoState,
};
pub use scan::{ScanEnd, ScanMode, ScanPhase, ScanReport, ScanSetup, ScanThreshold, ScanTiming};
