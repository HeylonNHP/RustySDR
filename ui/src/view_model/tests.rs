use messages::{
    ChannelWidth, DeEmphasis, DemodMode, DeviceSettings, FrameRate, Frequency, SampleRate, Squelch,
    VfoId, VfoSettings, VfoState, Volume, ZeroTail,
};

use super::*;

fn radios(count: usize) -> Vec<DeviceInfo> {
    (0..count)
        .map(|n| DeviceInfo {
            id: DeviceId(format!("r{n}")),
            name: format!("Radio {n}"),
        })
        .collect()
}

pub(crate) fn state(running: bool, selected: Option<&str>) -> StateSnapshot {
    let frequency = Frequency::from_hz(102_300_000).expect("frequency");
    StateSnapshot {
        running,
        selected_device: selected.map(|id| DeviceId(id.to_owned())),
        device: DeviceSettings {
            tuner_bandwidth: None,
            capture_delay: None,
            center: frequency,
            sample_rate: SampleRate::from_hz(2_048_000).expect("rate"),
            gain: None,
            tuner_agc: true,
            rtl_agc: false,
            dc_block: false,
            hardware: messages::Hardware::default(),
        },
        vfos: vec![VfoState {
            id: VfoId(0),
            settings: VfoSettings {
                frequency,
                mode: DemodMode::FmWide,
                channel_width: ChannelWidth::WIDE_200_KHZ,
                am_detector: messages::AmDetector::Envelope,
                agc_speed: messages::AgcSpeed::Medium,
                zero_tail: ZeroTail::DEFAULT,
                tone: messages::Tone::default(),
                cut: messages::AudioCut::default(),
                noise_reduction: messages::NoiseReduction::default(),
                noise_blanking: messages::NoiseBlanking::default(),
                stereo: messages::StereoMode::default(),
                stereo_threshold: messages::StereoThreshold::default(),
                click_suppressor: true,
                de_emphasis: DeEmphasis::Us50,
                squelch: None,
                squelch_threshold: Squelch::from_db(-60.0).expect("squelch"),
                volume: Volume::new(0.3).expect("volume"),
                muted: false,
            },
        }],
        active_vfo: VfoId(0),
        frame_rate: FrameRate::new(30).expect("fps"),
        fft_size: messages::FftSize::DEFAULT,
        recording: messages::RecordingSetup {
            settings: RecordingSettings::default(),
            folder: std::path::PathBuf::from("/rec"),
            active: false,
        },
    }
}

pub(crate) fn model(count: usize, state: StateSnapshot) -> ViewModel {
    let mut model = ViewModel::default();
    model.apply(Event::DevicesFound(radios(count)));
    model.apply(Event::State(state));
    model
}

#[test]
fn before_anything_arrives_it_says_it_is_looking() {
    let model = ViewModel::default();
    assert!(model.status().contains("Looking"));
    assert!(!model.can_start());
    assert_eq!(model.selected_index(), -1);
}

#[test]
fn the_status_says_what_to_do_next() {
    assert!(model(0, state(false, None)).status().contains("No radio"));
    assert!(model(2, state(false, None)).status().contains("Choose"));
    let ready = model(1, state(false, Some("r0")));
    assert!(ready.status().contains("Ready"));
    assert!(ready.can_start());
    let running = model(1, state(true, Some("r0")));
    assert_eq!(running.status(), "Receiving on 102.300 MHz.");
    assert!(!running.can_start());
}

#[test]
fn the_buttons_send_the_right_commands() {
    let mut model = model(2, state(false, Some("r1")));
    assert_eq!(model.selected_index(), 1);
    assert_eq!(model.start_stop(), Command::Start);
    assert_eq!(
        model.choose(0),
        Some(Command::SelectDevice(DeviceId("r0".into())))
    );
    assert_eq!(model.choose(-1), None);
    assert_eq!(model.choose(9), None);
    assert_eq!(model.rescan(), Command::FindDevices);
    model.apply(Event::State(state(true, Some("r1"))));
    assert_eq!(model.start_stop(), Command::Stop);
}

#[test]
fn an_error_stays_until_dismissed_or_a_new_attempt() {
    let mut model = model(1, state(false, Some("r0")));
    model.apply(Event::Error("The radio is busy.".into()));
    assert_eq!(model.error(), "The radio is busy.");
    // A state update does not hide it.
    model.apply(Event::State(state(false, Some("r0"))));
    assert_eq!(model.error(), "The radio is busy.");
    model.dismiss_error();
    assert_eq!(model.error(), "");
    model.apply(Event::Error("again".into()));
    model.start_stop();
    assert_eq!(model.error(), "");
}

fn hz(hz: u64) -> Frequency {
    Frequency::from_hz(hz).expect("frequency")
}

#[test]
fn frequencies_are_shown_and_read_in_megahertz() {
    assert_eq!(format_mhz(hz(102_300_000)), "102.300");
    assert_eq!(format_mhz(hz(102_312_500)), "102.3125");
    assert_eq!(format_mhz(hz(94_000_001)), "94.000001");
    assert_eq!(parse_mhz(" 102.3 "), Some(hz(102_300_000)));
    assert_eq!(parse_mhz("102,3125"), Some(hz(102_312_500)));
    for bad in ["", "loud", "-3", "0", "inf", "1e30"] {
        assert_eq!(parse_mhz(bad), None, "{bad}");
    }
}

#[test]
fn the_boxes_show_the_station_and_the_centre() {
    let mut shown = state(false, None);
    shown.device.center = hz(102_044_000);
    let model = model(1, shown);
    assert_eq!(model.text_of(Target::Station), "102.300");
    assert_eq!(model.text_of(Target::Center), "102.044");
    assert_eq!(ViewModel::default().text_of(Target::Station), "");
}

#[test]
fn the_marker_follows_the_tuning() {
    let mut shown = state(false, None);
    shown.device.center = hz(102_044_000);
    let model = model(1, shown);
    // 256 kHz above the middle of 2.048 MHz is five eighths of the way across.
    let (at, width) = model.marker().expect("a marker");
    assert!((at - 0.625).abs() < 1e-6, "{at}");
    assert!((width - 200.0 / 2_048.0).abs() < 1e-6, "{width}");
    assert_eq!(ViewModel::default().marker(), None);
}

#[test]
fn a_click_tunes_to_the_nearest_step() {
    let mut shown = state(false, None);
    shown.device.center = hz(94_744_000);
    let mut model = model(1, shown);
    let to = |frequency| {
        Some(Command::SetVfoFrequency {
            vfo: VfoId(0),
            frequency: hz(frequency),
        })
    };
    // The middle is 94.744, so with 100 kHz steps 94.7.
    assert_eq!(model.click(0.5), to(94_700_000));
    // A quarter across 2.048 MHz is 512 kHz below the middle: 94.232.
    assert_eq!(model.click(0.25), to(94_200_000));
    model.choose_step(3); // 1 kHz
    assert_eq!(model.click(0.25), to(94_232_000));
    // Off either end counts as the end.
    assert_eq!(model.click(-3.0), to(93_720_000));
    assert_eq!(model.click(7.0), to(95_768_000));
    assert_eq!(ViewModel::default().click(0.5), None);
}

#[test]
fn typing_sends_the_frequency_or_says_it_is_not_one() {
    let mut model = model(1, state(false, Some("r0")));
    assert_eq!(
        model.submit(Target::Station, "94.3"),
        Some(Command::SetVfoFrequency {
            vfo: VfoId(0),
            frequency: hz(94_300_000)
        })
    );
    assert_eq!(
        model.submit(Target::Center, "94"),
        Some(Command::SetCenterFrequency(hz(94_000_000)))
    );
    assert_eq!(model.submit(Target::Station, "abc"), None);
    assert!(model.error().contains("abc"));
    assert!(model.submit(Target::Station, "94.3").is_some());
    assert_eq!(model.error(), "");
}

#[test]
fn the_step_suits_the_mode_until_one_is_chosen() {
    let mut wide = model(1, state(false, None));
    assert_eq!(
        wide.step(Target::Station, 1),
        Some(Command::StepVfoFrequency {
            vfo: VfoId(0),
            by_hz: 100_000
        })
    );
    let mut narrow = state(false, None);
    narrow.vfos[0].settings.mode = DemodMode::FmNarrow;
    let mut narrow = model(1, narrow);
    assert_eq!(
        narrow.step(Target::Center, -1),
        Some(Command::StepCenterFrequency(-12_500))
    );
    narrow.choose_step(3);
    assert_eq!(
        narrow.step(Target::Center, 2),
        Some(Command::StepCenterFrequency(2_000))
    );
    narrow.choose_step(99);
    assert_eq!(narrow.step_index(), 3);
    assert_eq!(
        ViewModel::step_names()[..4],
        ["10 Hz", "100 Hz", "500 Hz", "1 kHz"]
    );
    assert_eq!(ViewModel::step_names()[NARROW_STEP], "12.5 kHz");
    let mut usb = state(false, None);
    usb.vfos[0].settings.mode = DemodMode::SsbUpper;
    assert_eq!(
        model(1, usb).step(Target::Station, 1),
        Some(Command::StepVfoFrequency {
            vfo: VfoId(0),
            by_hz: 100
        })
    );
}

#[test]
fn scrolling_adds_up_to_notches() {
    let mut model = model(1, state(false, None));
    let up = |by_hz| {
        Some(Command::StepVfoFrequency {
            vfo: VfoId(0),
            by_hz,
        })
    };
    assert_eq!(model.scroll(Target::Station, 60.0), up(100_000));
    assert_eq!(model.scroll(Target::Station, 120.0), up(200_000));
    // A trackpad: four small amounts make one notch.
    for _ in 0..3 {
        assert_eq!(model.scroll(Target::Station, 15.0), None);
    }
    assert_eq!(model.scroll(Target::Station, 15.0), up(100_000));
    // Turning back, or moving to the other box, starts afresh.
    assert_eq!(model.scroll(Target::Station, 40.0), None);
    assert_eq!(model.scroll(Target::Station, -60.0), up(-100_000));
    assert_eq!(model.scroll(Target::Station, 40.0), None);
    assert_eq!(model.scroll(Target::Center, 40.0), None);
}

#[test]
fn the_frame_rate_is_typed_or_stepped_within_its_limits() {
    let mut model = ViewModel::default();
    assert_eq!(model.step_frame_rate(1), None, "not known yet");
    model.apply(Event::State(state(false, None)));
    let start = model.frame_rate().expect("rate");
    let set = |rate| Command::SetFrameRate(FrameRate::new(rate).expect("fps"));
    // Quick presses add up before any answer has come.
    assert_eq!(model.step_frame_rate(1), Some(set(start + 1)));
    assert_eq!(model.step_frame_rate(1), Some(set(start + 2)));
    assert_eq!(model.submit_frame_rate(" 60 "), Some(set(60)));
    assert_eq!(model.step_frame_rate(1), None);
    assert_eq!(model.submit_frame_rate("5"), Some(set(5)));
    assert_eq!(model.step_frame_rate(-1), None);
    assert_eq!(model.frame_rate_text(), "5");
    for wrong in ["4", "61", "2.5", "", "fast"] {
        assert_eq!(model.submit_frame_rate(wrong), None, "{wrong}");
    }
    assert_eq!(model.frame_rate_text(), "5");
}

#[test]
fn a_typed_correction_is_checked_and_the_choices_are_sent() {
    use messages::{DirectSampling, FrequencyCorrection};
    let mut model = ViewModel::default();
    for (text, ppm) in [("12", 12), (" +7 ", 7), ("-100", -100), ("0", 0)] {
        assert_eq!(
            model.submit_ppm(text),
            Some(Command::SetFrequencyCorrection(
                FrequencyCorrection::from_ppm(ppm).expect("ppm")
            )),
            "{text}"
        );
    }
    for text in ["", "abc", "1.5", "1001", "-1001"] {
        assert_eq!(model.submit_ppm(text), None, "{text}");
        assert!(!model.error().is_empty(), "{text}");
    }
    assert_eq!(
        model.choose_direct_sampling(2),
        Some(Command::SetDirectSampling(DirectSampling::QBranch))
    );
    assert_eq!(model.choose_direct_sampling(3), None);
    assert_eq!(model.choose_direct_sampling(-1), None);
}

#[test]
fn the_fft_size_is_chosen_from_the_sizes_offered() {
    let size = |bins| messages::FftSize::new(bins).expect("size");
    let mut empty = ViewModel::default();
    // Nothing is known before the engine has said.
    assert_eq!(empty.fft_size_index(), -1);
    assert_eq!(empty.choose_fft_size(0), None);

    let mut shown = state(false, None);
    shown.fft_size = size(2_048);
    let mut current = model(1, shown.clone());
    assert_eq!(
        current.fft_size_names(),
        [
            "256", "512", "1024", "2048", "4096", "8192", "16384", "32768"
        ]
    );
    assert_eq!(current.fft_size_index(), 3);
    // The size in use is not sent again, and an index off the list is ignored.
    assert_eq!(current.choose_fft_size(3), None);
    assert_eq!(current.choose_fft_size(-1), None);
    assert_eq!(current.choose_fft_size(99), None);
    assert_eq!(
        current.choose_fft_size(6),
        Some(Command::SetFftSize(size(16_384)))
    );

    // A size from the config that is not offered is listed too, in its place.
    shown.fft_size = size(128);
    let listed = model(1, shown);
    assert_eq!(listed.fft_size_names()[0], "128");
    assert_eq!(listed.fft_size_names().len(), 9);
    assert_eq!(listed.fft_size_index(), 0);
}

#[test]
fn the_noise_reduction_amount_is_held_to_its_range() {
    let mut view = model(1, state(false, Some("a")));
    for (asked, sent) in [(12.4, 12), (0.0, 6), (99.0, 24)] {
        let command = view.set_noise_reduction(true, asked);
        let reduction = messages::NoiseReduction::new(true, sent).expect("amount");
        assert_eq!(
            command,
            Some(Command::SetNoiseReduction {
                vfo: VfoId(0),
                reduction
            })
        );
    }
}

#[test]
fn the_noise_blanker_number_is_held_to_its_range() {
    let mut view = model(1, state(false, Some("a")));
    for (asked, sent) in [(5.4, 5), (0.0, 2), (99.0, 20)] {
        let command = view.set_noise_blanking(true, asked);
        let blanking = messages::NoiseBlanking::new(true, sent).expect("number");
        assert_eq!(
            command,
            Some(Command::SetNoiseBlanking {
                vfo: VfoId(0),
                blanking
            })
        );
    }
}

#[test]
fn choosing_a_noise_method_keeps_the_box_and_the_amount_and_they_keep_the_method() {
    let mut view = model(1, state(false, Some("a")));
    // The list is the one the window shows: Spectral, then Neural.
    let neural = messages::NoiseReduction::new(false, 12)
        .expect("amount")
        .with_method(messages::NoiseMethod::Neural);
    assert_eq!(
        view.choose_noise_method(1),
        Some(Command::SetNoiseReduction {
            vfo: VfoId(0),
            reduction: neural
        })
    );
    assert_eq!(view.choose_noise_method(2), None);
    assert_eq!(view.noise_method_index(), 0);
}
