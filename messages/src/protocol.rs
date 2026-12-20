//! What crosses between the user interface and the engine.

use std::path::PathBuf;
use std::time::Duration;

use crate::domain::{
    AgcSpeed, AmDetector, AudioCut, CaptureDelay, CarrierLock, ChannelWidth, DeEmphasis, DemodMode,
    DeviceId, DirectSampling, FftSize, FrameRate, Frequency, FrequencyCorrection, Gain, Hardware,
    NoiseBlanking, NoiseReduction, RecordingPhase, RecordingSettings, SampleRate, Squelch,
    StereoMode, StereoThreshold, Tone, TunerBandwidth, VfoId, Volume, ZeroTail,
};
use crate::scan::{ScanReport, ScanSetup};

/// Settings of the radio itself, shared by every VFO.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceSettings {
    pub center: Frequency,
    pub sample_rate: SampleRate,
    /// `None` is automatic: the tuner's filter follows the sample rate.
    pub tuner_bandwidth: Option<TunerBandwidth>,
    pub capture_delay: Option<CaptureDelay>,
    /// The manual gain, which is in use while `tuner_agc` is off and remembered while it is on.
    /// `None` until one has been chosen or a radio has said what its steps are.
    pub gain: Option<Gain>,
    pub tuner_agc: bool,
    pub rtl_agc: bool,
    /// Remove the constant the receiver adds at its centre frequency.
    pub dc_block: bool,
    /// The front-end settings that only some radios have.
    pub hardware: Hardware,
}

/// Settings of one VFO.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VfoSettings {
    pub frequency: Frequency,
    pub mode: DemodMode,
    pub channel_width: ChannelWidth,
    /// Used while the mode is AM.
    pub am_detector: AmDetector,
    /// Used while the mode is SSB.
    pub agc_speed: AgcSpeed,
    pub de_emphasis: DeEmphasis,
    /// The current mode's; each mode keeps its own.
    pub tone: Tone,
    /// The current mode's; each mode keeps its own.
    pub cut: AudioCut,
    /// The current mode's; each mode keeps its own. It does nothing in wide FM.
    pub noise_reduction: NoiseReduction,
    /// Used in every mode.
    pub noise_blanking: NoiseBlanking,
    /// Used while the mode is wide FM.
    pub stereo: StereoMode,
    pub stereo_threshold: StereoThreshold,
    /// Patch the clicks of a weak signal; wide FM only.
    pub click_suppressor: bool,
    /// The current mode's; each mode keeps its own. It acts only while the squelch is on.
    pub zero_tail: ZeroTail,
    /// `None` is off: the audio is never muted for a weak signal.
    pub squelch: Option<Squelch>,
    /// Where the squelch is, or will be when switched on.
    pub squelch_threshold: Squelch,
    pub volume: Volume,
    pub muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VfoState {
    pub id: VfoId,
    pub settings: VfoSettings,
}

/// Where recordings go and how they are made.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingSetup {
    pub settings: RecordingSettings,
    pub folder: PathBuf,
    /// A recording is being made.
    pub active: bool,
}

/// How a recording is going, sent several times a second while there is one.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingReport {
    pub phase: RecordingPhase,
    /// The length of the audio in the file.
    pub seconds: f64,
    /// The file's size so far.
    pub bytes: u64,
    /// Audio lost because the recorder could not keep up.
    pub dropped_frames: u64,
    /// Samples too loud for 16 bits.
    pub clipped: u64,
    pub path: PathBuf,
    /// This is the last report: the file is closed.
    pub ended: bool,
    /// Why it ended, in plain words, if it went wrong.
    pub error: Option<String>,
}

/// The engine's current state, as the user interface sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct StateSnapshot {
    pub running: bool,
    /// The radio Start will open, once one is chosen.
    pub selected_device: Option<DeviceId>,
    pub device: DeviceSettings,
    pub vfos: Vec<VfoState>,
    pub active_vfo: VfoId,
    pub frame_rate: FrameRate,
    /// The spectrum's number of bins.
    pub fft_size: FftSize,
    pub recording: RecordingSetup,
}

impl StateSnapshot {
    pub fn active(&self) -> Option<&VfoState> {
        self.vfos.iter().find(|vfo| vfo.id == self.active_vfo)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
}

/// Sent from the user interface to the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Look for radios again.
    FindDevices,
    SelectDevice(DeviceId),
    Start,
    Stop,
    SetCenterFrequency(Frequency),
    /// Move the centre up (or, if negative, down) from where it is now.
    StepCenterFrequency(i64),
    /// Move a VFO up or down from where it is now. Relative, so that quick steps are not lost
    /// while the interface still shows an older frequency.
    StepVfoFrequency {
        vfo: VfoId,
        by_hz: i64,
    },
    /// While receiving, the receiver is started again, with a short gap.
    SetSampleRate(SampleRate),
    /// The tuner's filter, or `None` to follow the sample rate. The centre moves if the
    /// station would be outside it.
    SetTunerBandwidth(Option<TunerBandwidth>),
    /// Delay everything heard and seen by this much, or not at all. Applies at once, with a
    /// short silence.
    SetCaptureDelay(Option<CaptureDelay>),
    SetGain(Gain),
    SetTunerAgc(bool),
    SetRtlAgc(bool),
    SetDcBlock(bool),
    /// Correct the radio's crystal error. Retunes the radio, which is heard as a click.
    SetFrequencyCorrection(FrequencyCorrection),
    /// Read the converter directly, or use the tuner. Retunes, and the display jumps.
    SetDirectSampling(DirectSampling),
    SetOffsetTuning(bool),
    SetBiasTee(bool),
    SetVfoFrequency {
        vfo: VfoId,
        frequency: Frequency,
    },
    SetMode {
        vfo: VfoId,
        mode: DemodMode,
    },
    SetChannelWidth {
        vfo: VfoId,
        width: ChannelWidth,
    },
    SetAmDetector {
        vfo: VfoId,
        detector: AmDetector,
    },
    SetAgcSpeed {
        vfo: VfoId,
        speed: AgcSpeed,
    },
    SetDeEmphasis {
        vfo: VfoId,
        de_emphasis: DeEmphasis,
    },
    /// Set the current mode's tone control.
    SetTone {
        vfo: VfoId,
        tone: Tone,
    },
    /// Set the current mode's noise reduction.
    SetNoiseReduction {
        vfo: VfoId,
        reduction: NoiseReduction,
    },
    /// Set the impulse noise blanker.
    SetNoiseBlanking {
        vfo: VfoId,
        blanking: NoiseBlanking,
    },
    /// Choose how wide FM's stereo is decoded.
    SetStereo {
        vfo: VfoId,
        stereo: StereoMode,
    },
    /// Set the signal quality at which automatic stereo is complete.
    SetStereoThreshold {
        vfo: VfoId,
        threshold: StereoThreshold,
    },
    /// Turn wide FM's click suppressor on or off.
    SetClickSuppressor {
        vfo: VfoId,
        on: bool,
    },
    /// Set the current mode's audio cuts.
    SetCut {
        vfo: VfoId,
        cut: AudioCut,
    },
    /// Set the current mode's zero-tail squelch.
    SetZeroTail {
        vfo: VfoId,
        zero_tail: ZeroTail,
    },
    SetSquelch {
        vfo: VfoId,
        squelch: Option<Squelch>,
    },
    SetVolume {
        vfo: VfoId,
        volume: Volume,
    },
    SetMuted {
        vfo: VfoId,
        muted: bool,
    },
    SetFrameRate(FrameRate),
    /// The spectrum's number of bins. A spectrum being made is rebuilt, so one frame may be missed.
    SetFftSize(FftSize),
    /// How recordings are made. Changing "skip silence" applies to a recording in progress; the
    /// rest, to the next one.
    SetRecording(RecordingSettings),
    /// The folder recordings go in. It is made if it does not exist.
    SetRecordingFolder(PathBuf),
    /// Record the audio to a new file. Only while receiving.
    StartRecording,
    /// Close the file.
    StopRecording,
    /// Start scanning. Only while receiving. Any tuning by hand ends the scan.
    StartScan(ScanSetup),
    /// End the scan, leaving the VFO where it is.
    StopScan,
    /// Stop everything: the program is closing.
    Quit,
}

/// One frame of the spectrum, with what it covers, so a frame made before a retune is not drawn
/// as if made after it.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectrumFrame {
    /// The radio's centre frequency, which is the middle of the frame.
    pub center: Frequency,
    /// The width of the frame in frequency: the radio's sample rate.
    pub span: SampleRate,
    /// Power in decibels for each bin, lowest frequency first. 0 dB is a full-scale tone.
    pub bins_db: Vec<f32>,
}

/// Running totals since Start, for judging whether a machine keeps up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// How long the receiver has been running.
    pub since_start: Duration,
    /// Samples that have arrived from the radio.
    pub captured: u64,
    /// Radio samples the demodulator lost by falling behind.
    pub demod_lost: u64,
    /// Radio samples the spectrum lost. It is allowed to.
    pub spectrum_lost: u64,
    /// Audio samples dropped because the sound's ring was full.
    pub audio_dropped: u64,
    /// Times the sound ran out of audio.
    pub underruns: u64,
}

/// Sent from the engine to the user interface. [`SpectrumFrame`]s are not among these: they go
/// on a short queue of their own, so that a slow window cannot pile them up.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    DevicesFound(Vec<DeviceInfo>),
    /// The gain steps the opened radio supports.
    GainSteps(Vec<Gain>),
    State(StateSnapshot),
    /// The channel's power while receiving, on the scale the squelch uses, and whether the
    /// squelch is passing audio.
    Level {
        db: f32,
        squelch_open: bool,
        /// With synchronous AM only.
        carrier: Option<CarrierLock>,
        /// How much stereo is being decoded, 0 to 1; with wide FM only.
        stereo: Option<f32>,
    },
    /// The widths the opened radio's tuner filter can be set to, narrowest first.
    TunerFilters(Vec<TunerBandwidth>),
    /// Whether samples from the radio are being lost at the moment.
    Losing(bool),
    /// Sent several times a second while receiving.
    Counts(Counts),
    /// How the recording is going. The last one of each recording has `ended` set.
    Recording(RecordingReport),
    /// The scanner's phase, sent when it changes.
    Scan(ScanReport),
    /// A noise-reduction method was asked for whose model file is not on this computer: ask the
    /// user whether to download it. The receiver went on as it was.
    ModelNeeded,
    /// How a download of the model file is going, once the user has agreed to one.
    ModelDownload(ModelDownload),
    /// A problem to show the user, in plain words.
    Error(String),
}

/// How the download of the noise-reduction model file is going.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelDownload {
    /// Bytes received so far, and in all if the server said.
    Progress { received: u64, total: Option<u64> },
    /// The file is in place and was checked.
    Finished,
    /// It did not work, in plain words. Nothing was kept.
    Failed(String),
    /// The user stopped it. Nothing was kept.
    Cancelled,
}

#[cfg(test)]
mod tests;
