//! What crosses between the user interface and the engine.

use std::time::Duration;

use crate::domain::{
    AgcSpeed, AmDetector, CaptureDelay, CarrierLock, ChannelWidth, DeEmphasis, DemodMode, DeviceId,
    FrameRate, Frequency, Gain, SampleRate, Squelch, Tone, TunerBandwidth, VfoId, Volume,
};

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
    },
    /// The widths the opened radio's tuner filter can be set to, narrowest first.
    TunerFilters(Vec<TunerBandwidth>),
    /// Whether samples from the radio are being lost at the moment.
    Losing(bool),
    /// Sent several times a second while receiving.
    Counts(Counts),
    /// A problem to show the user, in plain words.
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_vfo_is_found_by_id() {
        let frequency = Frequency::from_hz(100_100_000).unwrap();
        let vfo = |id| VfoState {
            id: VfoId(id),
            settings: VfoSettings {
                frequency,
                mode: DemodMode::FmWide,
                channel_width: ChannelWidth::WIDE_200_KHZ,
                am_detector: AmDetector::Envelope,
                agc_speed: AgcSpeed::Medium,
                tone: Tone::default(),
                de_emphasis: DeEmphasis::Us50,
                squelch: None,
                squelch_threshold: Squelch::from_db(-60.0).unwrap(),
                volume: Volume::new(0.8).unwrap(),
                muted: false,
            },
        };
        let mut state = StateSnapshot {
            running: false,
            selected_device: None,
            device: DeviceSettings {
                center: frequency,
                sample_rate: SampleRate::from_hz(2_048_000).unwrap(),
                tuner_bandwidth: None,
                capture_delay: None,
                gain: None,
                tuner_agc: false,
                rtl_agc: false,
                dc_block: false,
            },
            vfos: vec![vfo(0), vfo(1)],
            active_vfo: VfoId(1),
            frame_rate: FrameRate::new(30).unwrap(),
        };
        assert_eq!(state.active().map(|v| v.id), Some(VfoId(1)));
        state.active_vfo = VfoId(7);
        assert!(state.active().is_none());
    }
}
