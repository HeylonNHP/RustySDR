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
            zero_tail: ZeroTail::DEFAULT,
            tone: Tone::default(),
            cut: AudioCut::default(),
            noise_reduction: NoiseReduction::default(),
            noise_blanking: NoiseBlanking::default(),
            stereo: StereoMode::default(),
            stereo_threshold: StereoThreshold::default(),
            click_suppressor: true,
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
            hardware: Hardware::default(),
        },
        vfos: vec![vfo(0), vfo(1)],
        active_vfo: VfoId(1),
        frame_rate: FrameRate::new(30).unwrap(),
        fft_size: FftSize::DEFAULT,
        recording: RecordingSetup {
            settings: RecordingSettings::default(),
            folder: PathBuf::from("/rec"),
            active: false,
        },
    };
    assert_eq!(state.active().map(|v| v.id), Some(VfoId(1)));
    state.active_vfo = VfoId(7);
    assert!(state.active().is_none());
}
