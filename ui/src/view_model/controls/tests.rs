use messages::{AudioCut, Event, Gain, ZeroTail};

use super::super::tests::state;
use messages::CarrierLock;

use super::*;

fn model(change: impl FnOnce(&mut messages::StateSnapshot)) -> ViewModel {
    let mut shown = state(false, None);
    change(&mut shown);
    let mut model = ViewModel::default();
    model.apply(Event::State(shown));
    model
}

const V0: VfoId = VfoId(0);

#[test]
fn mode_width_and_de_emphasis_are_shown_and_chosen() {
    let mut wide = model(|_| {});
    assert_eq!((wide.mode_index(), wide.de_emphasis_index()), (0, 1));
    assert_eq!((wide.width_index(), wide.width_text().as_str()), (4, "200"));
    assert_eq!(
        wide.width_names(),
        ["100", "120", "150", "180", "200", "250"]
    );
    assert!(wide.submit_width("90").is_some());
    assert!(wide.submit_width("50").is_none());
    assert_eq!(
        wide.choose_mode(1),
        Some(Command::SetMode {
            vfo: V0,
            mode: DemodMode::FmNarrow
        })
    );
    assert_eq!(
        wide.choose_de_emphasis(2),
        Some(Command::SetDeEmphasis {
            vfo: V0,
            de_emphasis: DeEmphasis::Us75
        })
    );
    assert_eq!(wide.choose_mode(-1), None);

    let mut narrow = model(|state| {
        state.vfos[0].settings.mode = DemodMode::FmNarrow;
        state.vfos[0].settings.channel_width = ChannelWidth::NARROW_12_5_KHZ;
    });
    assert_eq!(
        (narrow.width_index(), narrow.width_text().as_str()),
        (0, "12.5")
    );
    let width = |hz| {
        Some(Command::SetChannelWidth {
            vfo: V0,
            width: ChannelWidth::from_hz(hz).expect("width"),
        })
    };
    assert_eq!(narrow.choose_width(1), width(25_000));
    assert_eq!(narrow.submit_width(" 8,33 "), width(8_330));
    for bad in ["", "wide", "0", "0.5", "2.9", "501", "-8", "inf"] {
        assert_eq!(narrow.submit_width(bad), None, "{bad}");
        assert!(narrow.error().contains("channel width"), "{bad}");
    }
    let other = model(|state| {
        state.vfos[0].settings.channel_width = ChannelWidth::from_hz(8_000).expect("width");
    });
    assert_eq!(other.width_index(), -1);
}

#[test]
fn the_gain_slider_waits_for_the_steps() {
    let mut model = model(|state| {
        state.device.tuner_agc = false;
        state.device.gain = Some(Gain::from_tenths_db(100));
    });
    assert!(!model.gain_known());
    assert_eq!(model.move_gain(1.0), None);
    assert_eq!(model.gain_text(), "");

    let steps = [0, 90, 496].map(Gain::from_tenths_db).to_vec();
    assert!(model.apply(Event::GainSteps(steps)));
    assert!(model.gain_known());
    assert_eq!((model.gain_last(), model.gain_index()), (2, 1));
    assert_eq!(model.gain_text(), "9.0 dB");
    let set = |tenths| Some(Command::SetGain(Gain::from_tenths_db(tenths)));
    assert_eq!(model.move_gain(1.6), set(496));
    assert_eq!(model.move_gain(99.0), set(496));
    assert_eq!(model.move_gain(-1.0), set(0));

    let mut automatic = state(false, None);
    automatic.device.tuner_agc = true;
    model.apply(Event::State(automatic));
    assert_eq!(model.gain_text(), "automatic");
}

#[test]
fn volume_squelch_and_switches_send_their_commands() {
    let mut model = model(|_| {});
    assert_eq!(model.volume_percent(), 30.0);
    assert_eq!(
        model.move_volume(55.2),
        Some(Command::SetVolume {
            vfo: V0,
            volume: Volume::new(0.55).expect("volume")
        })
    );
    assert_eq!(
        model.set_muted(true),
        Some(Command::SetMuted {
            vfo: V0,
            muted: true
        })
    );
    assert_eq!(model.set_tuner_agc(false), Command::SetTunerAgc(false));
    assert_eq!(model.set_rtl_agc(true), Command::SetRtlAgc(true));
    assert_eq!(model.set_dc_block(true), Command::SetDcBlock(true));

    let squelch = |db: Option<f32>| {
        Some(Command::SetSquelch {
            vfo: V0,
            squelch: db.and_then(Squelch::from_db),
        })
    };
    assert!(!model.squelch_on());
    assert_eq!(model.squelch_db(), -60.0);
    assert_eq!(model.set_squelch_on(true), squelch(Some(-60.0)));
    assert_eq!(model.set_squelch_on(false), squelch(None));
    assert_eq!(model.move_squelch(-42.4), squelch(Some(-42.0)));
    assert_eq!(model.move_squelch(5.0), squelch(Some(0.0)));
}

#[test]
fn am_has_its_own_widths_and_a_detector_and_no_de_emphasis() {
    let mut am = model(|state| {
        state.vfos[0].settings.mode = DemodMode::Am;
        state.vfos[0].settings.channel_width = ChannelWidth::AM_10_KHZ;
    });
    assert!(am.am() && !am.fm());
    assert_eq!(ViewModel::mode_names()[2], "AM");
    assert_eq!(am.mode_index(), 2);
    assert_eq!(am.width_names(), ["6", "8", "10", "12", "16", "20"]);
    assert_eq!(am.width_index(), 2);
    assert_eq!(am.detector_index(), 0);
    assert_eq!(
        am.choose_detector(2),
        Some(Command::SetAmDetector {
            vfo: VfoId(0),
            detector: AmDetector::SynchronousUpper
        })
    );
    assert_eq!(
        am.choose_width(0),
        Some(Command::SetChannelWidth {
            vfo: VfoId(0),
            width: ChannelWidth::from_hz(6_000).expect("width")
        })
    );
}

#[test]
fn ssb_has_narrow_widths_and_a_gain_speed() {
    let mut usb = model(|state| {
        state.vfos[0].settings.mode = DemodMode::SsbUpper;
        state.vfos[0].settings.channel_width = ChannelWidth::SSB_2_7_KHZ;
    });
    assert!(usb.ssb() && !usb.am() && !usb.fm());
    assert_eq!(ViewModel::mode_names()[3..], ["USB", "LSB"]);
    assert_eq!(usb.width_names(), ["1.8", "2.4", "2.7", "3.3", "4"]);
    assert_eq!((usb.width_index(), usb.speed_index()), (2, 1));
    assert_eq!(
        usb.choose_speed(2),
        Some(Command::SetAgcSpeed {
            vfo: VfoId(0),
            speed: AgcSpeed::Slow
        })
    );
    assert!(usb.submit_width("1.5").is_some());
    assert!(usb.submit_width("0.5").is_none());
    assert!(usb.submit_width("12").is_none());
}

#[test]
fn the_tone_control_switches_and_turns() {
    let mut model = model(|_| {});
    assert_eq!((model.tone_on(), model.tone_db()), (false, 0.0));
    let set = |on, db| {
        Tone::new(on, db).map(|tone| Command::SetTone {
            vfo: VfoId(0),
            tone,
        })
    };
    assert_eq!(model.set_tone(true, 0.0), set(true, 0));
    assert_eq!(model.set_tone(true, 6.4), set(true, 6));
    // No answer yet: going back is still sent.
    assert_eq!(model.set_tone(true, 0.0), set(true, 0));
    assert_eq!(model.set_tone(false, -99.0), set(false, -12));
}

#[test]
fn the_level_is_shown_only_while_receiving() {
    let mut model = model(|state| state.running = true);
    assert_eq!(model.level_text(), "");
    let level = |db, squelch_open| Event::Level {
        db,
        squelch_open,
        carrier: None,
        stereo: None,
    };
    model.apply(level(-35.4, true));
    assert_eq!(model.level_text(), "Signal level -35 dB");
    model.apply(Event::Level {
        db: -35.0,
        squelch_open: true,
        carrier: Some(CarrierLock {
            locked: true,
            offset_hz: -120.4,
        }),
        stereo: None,
    });
    assert_eq!(model.level_text(), "Signal level -35 dB, locked -120 Hz");
    model.apply(level(-80.0, false));
    assert!(model.level_text().contains("muted by squelch"));
    model.apply(Event::State(state(false, None)));
    assert_eq!(model.level_text(), "");
}

#[test]
fn the_zero_tail_is_switched_and_its_hold_chosen_or_typed() {
    let mut model = model(|_| {});
    assert!(!model.tail_on());
    assert_eq!(
        (model.hold_index(), model.hold_text().as_str()),
        (1, "0.25")
    );
    assert_eq!(ViewModel::hold_names(), ["0.1", "0.25", "0.5", "1", "2"]);
    let set = |on, ms| {
        ZeroTail::new(on, ms, 3).map(|zero_tail| Command::SetZeroTail {
            vfo: VfoId(0),
            zero_tail,
        })
    };
    // Each change builds on the one before, answered or not.
    assert_eq!(model.choose_hold(2), set(false, 500));
    assert_eq!(model.set_tail_on(true), set(true, 500));
    assert_eq!(model.submit_hold("0,3"), set(true, 300));
    assert_eq!(
        (model.hold_index(), model.hold_text().as_str()),
        (-1, "0.3")
    );
    for refused in ["0.01", "6", "long"] {
        assert_eq!(model.submit_hold(refused), None);
        assert!(model.error().contains(refused));
    }
}

#[test]
fn the_answer_to_a_zero_tail_change_is_seen_as_a_change_to_save() {
    let mut model = model(|_| {});
    let before = model.tuned();
    assert!(model.set_tail_on(true).is_some());
    assert!(model.tail_on(), "shown as asked");
    assert_eq!(model.tuned(), before, "but not yet reported");
    let mut answer = state(false, None);
    answer.vfos[0].settings.zero_tail = ZeroTail::new(true, 250, 3).expect("tail");
    model.apply(Event::State(answer));
    assert!(model.tail_on());
    assert_ne!(model.tuned(), before);
}

#[test]
fn the_zero_tail_margin_is_chosen_or_typed_and_keeps_the_rest() {
    let mut model = model(|_| {});
    assert_eq!(
        (model.margin_index(), model.margin_text().as_str()),
        (2, "3")
    );
    assert_eq!(ViewModel::margin_names(), ["0", "1", "3", "5", "10", "20"]);
    let set = |margin| {
        ZeroTail::new(false, 250, margin).map(|zero_tail| Command::SetZeroTail {
            vfo: VfoId(0),
            zero_tail,
        })
    };
    assert_eq!(model.choose_margin(0), set(0));
    assert_eq!(model.submit_margin(" 7 "), set(7));
    assert_eq!(
        (model.margin_index(), model.margin_text().as_str()),
        (-1, "7")
    );
    for refused in ["101", "-1", "2.5"] {
        assert_eq!(model.submit_margin(refused), None);
        assert!(model.error().contains(refused));
    }
}

#[test]
fn the_audio_cuts_are_sent_together() {
    let mut model = model(|_| {});
    assert!(!model.high_pass_on() && !model.low_pass_on());
    let cut = AudioCut {
        high_pass: true,
        low_pass: true,
    };
    assert_eq!(
        model.set_cut(true, true),
        Some(Command::SetCut { vfo: VfoId(0), cut })
    );
}

#[test]
fn the_stereo_choice_threshold_and_state_are_shown_and_sent() {
    let mut model = model(|_| {});
    assert!(model.wide_fm() && model.stereo_auto());
    assert_eq!((model.stereo_index(), model.stereo_db()), (2, 22.0));
    assert_eq!(
        model.choose_stereo(0),
        Some(Command::SetStereo {
            vfo: VfoId(0),
            stereo: StereoMode::Mono
        })
    );
    assert_eq!(
        model.move_stereo_threshold(300.0),
        Some(Command::SetStereoThreshold {
            vfo: VfoId(0),
            threshold: StereoThreshold::new(35).expect("threshold")
        })
    );
    let mut model = self::model(|state| state.running = true);
    let level = |stereo| Event::Level {
        db: -30.0,
        squelch_open: true,
        carrier: None,
        stereo,
    };
    for (blend, text) in [
        (Some(1.0), "Signal level -30 dB, stereo"),
        (Some(0.0), "Signal level -30 dB, mono"),
        (Some(0.42), "Signal level -30 dB, stereo 42%"),
        (None, "Signal level -30 dB"),
    ] {
        model.apply(level(blend));
        assert_eq!(model.level_text(), text);
    }
}

#[test]
fn the_click_suppressor_box_is_shown_and_sent() {
    let mut model = model(|_| {});
    assert!(model.click_suppressor());
    assert_eq!(
        model.set_click_suppressor(false),
        Some(Command::SetClickSuppressor {
            vfo: VfoId(0),
            on: false
        })
    );
}
