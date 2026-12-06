use settings::SessionConfig;
use settings::{SavedCut, SavedTail, SavedTone};

use super::*;

fn start(session: SessionConfig, tune: Option<f64>) -> Defaults {
    let config = Config {
        session,
        ..Config::default()
    };
    defaults(&config, tune, FrameQueue::new()).expect("defaults")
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
