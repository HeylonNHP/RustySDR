use clap::Parser as _;
use settings::SessionConfig;
use settings::{SavedCut, SavedTail, SavedTone};

use super::*;

fn start(session: SessionConfig, tune: Option<f64>) -> Defaults {
    let config = Config {
        session,
        ..Config::default()
    };
    let args = WindowArgs {
        tune,
        ..WindowArgs::default()
    };
    defaults(&config, Path::new("/config"), &args, FrameQueue::new()).expect("defaults")
}

#[test]
fn the_receiver_starts_as_it_was_left() {
    let left = SessionConfig {
        frequency_hz: Some(101_500_000),
        center_hz: Some(101_300_000),
        mode: Some("fm_n".into()),
        wide_width_hz: None,
        narrow_width_hz: Some(25_000),
        am_width_hz: Some(8_000),
        am_detector: Some("sync_upper".into()),
        stereo: Some("stereo".into()),
        stereo_threshold_db: Some(25),
        click_suppressor: Some(false),
        tone_fm_w: None,
        tone_fm_n: None,
        tone_am: Some(SavedTone { on: true, db: 7 }),
        tone_usb: None,
        tone_lsb: None,
        cut_fm_w: None,
        cut_fm_n: Some(SavedCut {
            high_pass: true,
            low_pass: false,
        }),
        cut_am: None,
        cut_usb: None,
        cut_lsb: None,
        tail_fm_w: None,
        tail_fm_n: Some(SavedTail {
            on: true,
            hold_ms: 300,
            margin_ms: Some(5),
        }),
        tail_am: None,
        tail_usb: None,
        tail_lsb: None,
        ssb_width_hz: None,
        ssb_agc: Some("slow".into()),
        gain_db: Some(28.0),
        tuner_agc: Some(true),
        squelch_on: Some(true),
        squelch_db: Some(-45.0),
        muted: Some(true),
        ..SessionConfig::default()
    };
    let back = start(left.clone(), None);
    assert_eq!(back.listen.frequency.hz(), 101_500_000);
    assert_eq!(back.listen.center.map(Frequency::hz), Some(101_300_000));
    assert_eq!(back.listen.mode, DemodMode::FmNarrow);
    assert_eq!(back.listen.width.hz(), 25_000);
    // Automatic gain is on, and the manual step is still remembered.
    assert!(back.tuner_agc);
    assert_eq!(back.manual_gain, Some(Gain::from_tenths_db(280)));
    assert_eq!(back.listen.squelch, Some(back.squelch_threshold));
    assert!(back.muted);

    // `--tune` wins, and takes no notice of where the centre was.
    let tuned = start(left.clone(), Some(102.3));
    assert_eq!(tuned.listen.frequency.hz(), 102_300_000);
    assert_eq!(tuned.listen.center, None);

    // A centre too far from the station is replaced.
    let far = start(
        SessionConfig {
            center_hz: Some(90_000_000),
            ..left
        },
        None,
    );
    let center = far.listen.center.expect("placed").hz();
    assert!(center.abs_diff(101_500_000) < 1_000_000, "{center}");
}

#[test]
fn saved_values_out_of_range_are_ignored_one_by_one() {
    let back = start(
        SessionConfig {
            frequency_hz: Some(0),
            mode: Some("morse".into()),
            gain_db: Some(f64::NAN),
            volume: Some(7.0),
            rtl_agc: Some(true),
            ..SessionConfig::default()
        },
        None,
    );
    assert_eq!(back.listen.frequency.hz(), 100_000_000);
    assert_eq!(back.listen.mode, DemodMode::FmWide);
    assert_eq!(back.manual_gain, None);
    assert!(back.volume.level() <= 1.0);
    assert!(back.listen.rtl_agc);
}

#[test]
fn recording_starts_as_it_was_left_with_a_folder_inside_the_config_folder() {
    let mut config = Config::default();
    config.recording.format = "wav".into();
    config.recording.sample_rate = 22_050;
    config.recording.stereo = false;
    config.recording.skip_silence = true;
    config.recording.flac_level = 8;
    let loaded = defaults(
        &config,
        Path::new("/config"),
        &WindowArgs::default(),
        FrameQueue::new(),
    )
    .expect("defaults");
    assert_eq!(loaded.recording.format, messages::RecordingFormat::Wav);
    assert_eq!(loaded.recording.rate.hz(), 22_050);
    assert!(!loaded.recording.stereo && loaded.recording.skip_silence);
    assert_eq!(loaded.recording.flac_level.level(), 8);
    assert_eq!(loaded.recording_folder, Path::new("/config/recordings"));

    // A rate that is not offered, or a format not known, is ignored, and so is an absolute folder
    // made absolute already.
    config.recording.format = "mp3".into();
    config.recording.sample_rate = 12_345;
    config.recording.flac_level = 9;
    config.recording.folder = "/srv/radio".into();
    let loaded = defaults(
        &config,
        Path::new("/config"),
        &WindowArgs::default(),
        FrameQueue::new(),
    )
    .expect("defaults");
    assert_eq!(loaded.recording.format, messages::RecordingFormat::Flac);
    assert_eq!(loaded.recording.rate.hz(), 48_000);
    assert_eq!(loaded.recording.flac_level.level(), 5);
    assert_eq!(loaded.recording_folder, Path::new("/srv/radio"));
}

#[test]
fn command_line_options_stand_in_for_what_was_saved() {
    let config = Config {
        session: SessionConfig {
            mode: Some("am".into()),
            squelch_on: Some(true),
            volume: Some(0.9),
            tuner_agc: Some(true),
            ..SessionConfig::default()
        },
        ..Config::default()
    };
    let line = crate::Cli::try_parse_from([
        "x",
        "--mode",
        "fm-narrow",
        "--width",
        "25",
        "--squelch",
        "off",
        "--volume",
        "0.2",
        "--gain",
        "28",
        "--de-emphasis",
        "75us",
        "--dc-block",
    ])
    .expect("parses");
    let loaded = defaults(
        &config,
        Path::new("/config"),
        &line.window,
        FrameQueue::new(),
    )
    .expect("defaults");
    assert_eq!(loaded.listen.mode, DemodMode::FmNarrow);
    assert_eq!(loaded.listen.width.hz(), 25_000);
    assert_eq!(loaded.listen.squelch, None);
    assert!((loaded.volume.level() - 0.2).abs() < 1e-6);
    assert!(!loaded.tuner_agc);
    assert_eq!(loaded.manual_gain, Some(Gain::from_tenths_db(280)));
    assert_eq!(loaded.listen.de_emphasis, DeEmphasis::Us75);
    assert!(loaded.listen.dc_block);
}
