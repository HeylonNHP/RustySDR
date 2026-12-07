//! Round-trip and example-file tests for the config layer.

use settings::store::{Setting, save_settings};
use std::path::{Path, PathBuf};

use settings::{self as config, Config, files, geometry};

/// A fresh, empty directory unique to one test.
fn scratch_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples_config")
}

#[test]
fn first_run_writes_a_default_config_that_loads_again() {
    let dir = scratch_dir("first_run");
    config::load_or_create(&dir).expect("create default config");
    let mut changed = config::load_config(&dir).expect("reload default config");
    assert_eq!(changed.spectrum.fft_rate, 30);

    changed.spectrum.fft_rate = 15;
    changed.device.device_gain_db = 12.5;
    changed.bookmarks_file = "other.toml".into();
    changed.bandplan = "airband".into();
    changed.bandplan_enabled = false;
    config::save_config(&changed, &dir).expect("save");
    let loaded = config::load_config(&dir).expect("reload");
    assert_eq!(loaded.spectrum.fft_rate, 15);
    assert!((loaded.device.device_gain_db - 12.5).abs() < f64::EPSILON);
    assert_eq!(loaded.bookmarks_file, "other.toml");
    assert_eq!(loaded.bandplan, "airband");
    assert!(!loaded.bandplan_enabled);
}

#[test]
fn example_files_load() {
    let dir = examples();
    let cfg = config::load_config(&dir).expect("example config.toml");
    let bookmarks = files::load_bookmarks(&dir, &cfg).expect("example bookmarks");
    assert!(!bookmarks.bookmarks.is_empty());
    assert_eq!(
        files::load_bandplans(&dir)
            .expect("example band plans")
            .len(),
        2
    );
    assert_eq!(
        files::load_presets(&dir, &cfg)
            .expect("example presets")
            .len(),
        2
    );
}

/// Unknown keys are tolerated on load, so a misplaced key is silently ignored.
/// Every key in the example must therefore be one the config actually has.
#[test]
fn every_example_config_key_is_read() {
    fn unread(example: &toml::Table, read: &toml::Table, prefix: &str, out: &mut Vec<String>) {
        for (key, value) in example {
            match (value, read.get(key)) {
                (_, None) => out.push(format!("{prefix}{key}")),
                (toml::Value::Table(a), Some(toml::Value::Table(b))) => {
                    unread(a, b, &format!("{prefix}{key}."), out);
                },
                _ => {},
            }
        }
    }

    let text = std::fs::read_to_string(examples().join("config.toml")).expect("read example");
    let example: toml::Table = toml::from_str(&text).expect("parse example");
    let cfg = config::load_config(&examples()).expect("load example");
    let read = toml::Table::try_from(cfg).expect("serialize config");

    let mut out = Vec::new();
    unread(&example, &read, "", &mut out);
    assert!(out.is_empty(), "keys ignored by Config: {out:?}");
}

#[test]
fn preset_without_gain_round_trips() {
    let dir = scratch_dir("preset_no_gain");
    let cfg = Config::default();
    let preset = files::Preset {
        freq: 100_100_000.0,
        mode: "fm_w".into(),
        bandwidth: 200_000.0,
        gain: None,
        filter: 200_000.0,
        squelch: -60.0,
    };
    files::save_preset(&dir, &cfg, "no_gain", &preset).expect("save preset");
    let loaded = files::load_presets(&dir, &cfg).expect("load presets");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].name, "no_gain");
    assert!(loaded[0].preset.gain.is_none());
    files::delete_preset(&dir, &cfg, "no_gain").expect("delete preset");
    assert!(files::load_presets(&dir, &cfg).expect("reload").is_empty());
}

#[test]
fn off_screen_window_is_moved_onto_the_screen() {
    let screen = geometry::ScreenRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let lost = geometry::WindowGeometry {
        x: 5000,
        y: 5000,
        width: 800,
        height: 600,
    };
    let fixed = geometry::validate_geometry(&lost, &[screen]);
    assert_eq!((fixed.x, fixed.y), (560, 240));
}

#[test]
fn first_run_creates_a_missing_config_directory() {
    let dir = scratch_dir("missing_dir").join("not").join("yet");
    config::load_or_create(&dir).expect("create directory and default config");
    assert!(dir.join("config.toml").exists());
}

#[test]
fn absurd_window_size_on_a_left_hand_monitor_does_not_overflow() {
    let screen = geometry::ScreenRect {
        x: -3840,
        y: -2160,
        width: 1920,
        height: 1080,
    };
    let huge = geometry::WindowGeometry {
        x: -3000,
        y: -2000,
        width: u32::MAX,
        height: u32::MAX,
    };
    let fixed = geometry::validate_geometry(&huge, &[screen]);
    assert_eq!((fixed.x, fixed.y), (-3840, -2160));
    assert_eq!((fixed.width, fixed.height), (1920, 1080));
}

#[test]
fn a_newer_config_version_is_not_overwritten() {
    let dir = scratch_dir("newer_version");
    std::fs::write(dir.join("config.toml"), "[meta]\nversion = 99\n").expect("write config");
    let loaded = config::load_or_create(&dir).expect("load newer config");
    assert_eq!(loaded.meta.version, 99);
    config::save_config(&loaded, &dir).expect("save");
    assert_eq!(config::load_config(&dir).expect("reload").meta.version, 99);
}

#[test]
fn an_older_config_version_is_brought_up_to_date() {
    let dir = scratch_dir("older_version");
    std::fs::write(dir.join("config.toml"), "[meta]\nversion = 0\n").expect("write config");
    let loaded = config::load_config(&dir).expect("load older config");
    assert_eq!(loaded.meta.version, config::version::CURRENT_VERSION);
}

#[test]
fn saving_a_setting_changes_only_its_own_line() {
    let dir = scratch_dir("save_one");
    std::fs::create_dir_all(&dir).expect("dir");
    let mut original = std::fs::read_to_string(examples().join("config.toml")).expect("example");
    original.push_str("\n[mine] # not known to the program\nkept = 1\n");
    std::fs::write(dir.join("config.toml"), &original).expect("write");

    save_settings(&dir, &[Setting::FrameRate(12), Setting::PanelOnRight(true)]).expect("save");
    let saved = std::fs::read_to_string(dir.join("config.toml")).expect("read");
    let changed: Vec<_> = original
        .lines()
        .zip(saved.lines())
        .filter(|(old, new)| old != new)
        .map(|(_, new)| new)
        .collect();
    assert_eq!(original.lines().count(), saved.lines().count());
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert!(
        changed[0].starts_with("fft_rate = 12 ") && changed[0].contains('#'),
        "the comment stays: {}",
        changed[0]
    );
    assert!(
        changed[1].starts_with("panel_on_right = true"),
        "{}",
        changed[1]
    );
    assert!(!dir.join("config.toml.new").exists());
}

#[test]
fn saved_settings_load_again_even_into_an_empty_file() {
    let dir = scratch_dir("save_empty");
    let session = config::SessionConfig {
        frequency_hz: Some(101_500_000),
        center_hz: Some(101_244_000),
        mode: Some("fm_n".into()),
        wide_width_hz: Some(150_000),
        narrow_width_hz: Some(25_000),
        am_width_hz: Some(8_000),
        am_detector: Some("sync_upper".into()),
        stereo: Some("stereo".into()),
        stereo_threshold_db: Some(25),
        click_suppressor: Some(false),
        tone_fm_w: Some(config::SavedTone { on: false, db: 0 }),
        tone_fm_n: None,
        tone_am: Some(config::SavedTone { on: true, db: 7 }),
        tone_usb: None,
        tone_lsb: Some(config::SavedTone { on: true, db: -4 }),
        ssb_width_hz: Some(2_400),
        cut_fm_w: None,
        cut_fm_n: Some(config::SavedCut {
            high_pass: true,
            low_pass: false,
        }),
        cut_am: None,
        cut_usb: None,
        cut_lsb: None,
        tail_fm_w: None,
        tail_fm_n: Some(config::SavedTail {
            on: true,
            hold_ms: 300,
            margin_ms: Some(5),
        }),
        tail_am: None,
        tail_usb: None,
        tail_lsb: None,
        ssb_agc: Some("slow".into()),
        de_emphasis: Some("75us".into()),
        gain_db: Some(28.0),
        tuner_agc: Some(false),
        rtl_agc: Some(true),
        dc_block: Some(true),
        ppm: Some(-37),
        direct_sampling: Some("q".to_owned()),
        offset_tuning: Some(false),
        bias_tee: Some(true),
        squelch_on: Some(true),
        squelch_db: Some(-45.0),
        volume: Some(0.25),
        muted: Some(true),
    };
    let all = [
        Setting::FrameRate(20),
        Setting::SampleRate(250_000),
        Setting::TunerBandwidth(1_200_000),
        Setting::ColorMap("Heat".into()),
        Setting::AutomaticRange(false),
        Setting::NewRowsOnly(true),
        Setting::CaptureDelayMs(500),
        Setting::FloorDb(-100.0),
        Setting::RangeDb(40.0),
        Setting::WindowSize {
            width: 900,
            height: 600,
        },
        Setting::Maximized(true),
        Setting::PanelShown(false),
        Setting::PanelOnRight(true),
        Setting::PanelWidth(420),
        Setting::PlotPercent(55),
        Setting::FoldedSections(vec!["audio".into()]),
        Setting::RecordingFolder("/srv/radio".into()),
        Setting::RecordingFormat("wav".into()),
        Setting::RecordingRate(16_000),
        Setting::RecordingStereo(false),
        Setting::RecordingSkipSilence(true),
        Setting::RecordingFlacLevel(8),
        Setting::Scanner(Box::new(config::ScannerConfig {
            range: false,
            from: "118".into(),
            to: "137".into(),
            threshold_db: -72.0,
            settle_ms: "15".into(),
            resume_s: "3.5".into(),
            hold_s: "30".into(),
        })),
        Setting::ScannerChannels("Freq (Hz),Enable,Notes\n121500000,1,Guard\n".into()),
        Setting::Session(Box::new(session.clone())),
    ];
    // Neither the directory nor the file is there yet.
    for _ in 0..2 {
        save_settings(&dir, &all).expect("save");
        let loaded = config::load_config(&dir).expect("load");
        assert_eq!(loaded.spectrum.fft_rate, 20);
        assert!((loaded.device.sample_rate - 250_000.0).abs() < 1e-9);
        assert!((loaded.device.tuner_bandwidth - 1_200_000.0).abs() < 1e-9);
        assert_eq!(loaded.spectrum.color_map, "Heat");
        assert!(!loaded.spectrum.auto_range);
        assert!(loaded.spectrum.waterfall_new_rows_only);
        assert_eq!(loaded.device.capture_delay_ms, 500);
        assert!((loaded.spectrum.floor_db + 100.0).abs() < 1e-9);
        assert!((loaded.spectrum.range_db - 40.0).abs() < 1e-9);
        assert_eq!(loaded.ui.geometry.width, 900);
        assert_eq!(loaded.ui.geometry.height, 600);
        assert!(loaded.ui.maximized && !loaded.ui.panel_shown && loaded.ui.panel_on_right);
        assert_eq!(loaded.ui.panel_width, 420);
        assert_eq!(loaded.ui.plot_percent, 55);
        assert_eq!(loaded.ui.folded_sections, ["audio"]);
        assert_eq!(loaded.recording.folder, "/srv/radio");
        assert_eq!(loaded.recording.format, "wav");
        assert_eq!(loaded.recording.sample_rate, 16_000);
        assert!(!loaded.recording.stereo && loaded.recording.skip_silence);
        assert_eq!(loaded.recording.flac_level, 8);
        assert!(!loaded.scanner.range);
        assert_eq!(
            (loaded.scanner.from.as_str(), loaded.scanner.to.as_str()),
            ("118", "137")
        );
        assert!((loaded.scanner.threshold_db + 72.0).abs() < 1e-9);
        assert_eq!(loaded.scanner.resume_s, "3.5");
        assert_eq!(loaded.scanner.hold_s, "30");
        assert_eq!(
            std::fs::read_to_string(dir.join(settings::store::CHANNELS_FILE)).expect("list"),
            "Freq (Hz),Enable,Notes\n121500000,1,Guard\n"
        );
        assert_eq!(loaded.session, session);
    }
    // What is not given stays as it was.
    let partial = config::SessionConfig {
        volume: Some(0.5),
        ..config::SessionConfig::default()
    };
    save_settings(&dir, &[Setting::Session(Box::new(partial))]).expect("save");
    let loaded = config::load_config(&dir).expect("load");
    assert_eq!(loaded.session.wide_width_hz, Some(150_000));
    assert_eq!(loaded.session.narrow_width_hz, Some(25_000));
    assert_eq!(loaded.session.am_width_hz, Some(8_000));
    assert_eq!(loaded.session.ssb_width_hz, Some(2_400));
    assert_eq!(loaded.session.ssb_agc.as_deref(), Some("slow"));
    assert_eq!(
        loaded.session.tone_am,
        Some(config::SavedTone { on: true, db: 7 })
    );
    assert_eq!(loaded.session.am_detector.as_deref(), Some("sync_upper"));
    assert_eq!(loaded.session.volume, Some(0.5));
}

#[test]
fn a_file_that_cannot_be_edited_is_left_alone() {
    let dir = scratch_dir("save_broken");
    std::fs::create_dir_all(&dir).expect("dir");
    for broken in ["[spectrum\nfft_rate = 1\n", "spectrum = 5\n"] {
        std::fs::write(dir.join("config.toml"), broken).expect("write");
        assert!(save_settings(&dir, &[Setting::FrameRate(12)]).is_err());
        let left = std::fs::read_to_string(dir.join("config.toml")).expect("read");
        assert_eq!(left, broken);
    }
}

#[test]
fn a_saved_value_of_the_wrong_type_costs_only_itself() {
    let dir = scratch_dir("session_wrong_type");
    std::fs::create_dir_all(&dir).expect("dir");
    let text = "[session]\nfrequency_hz = \"loud\"\nvolume = 0.5\nmuted = 3\ncenter_hz = -1\n";
    let mut full = std::fs::read_to_string(examples().join("config.toml")).expect("example");
    full.push_str(text);
    std::fs::write(dir.join("config.toml"), full).expect("write");
    let session = config::load_config(&dir).expect("load").session;
    assert_eq!(session.volume, Some(0.5));
    assert_eq!(
        (session.frequency_hz, session.center_hz, session.muted),
        (None, None, None)
    );
}

#[test]
fn scanner_boxes_written_as_numbers_by_hand_still_load() {
    let dir = scratch_dir("scanner_numbers");
    std::fs::write(
        dir.join("config.toml"),
        "[meta]\nversion = 1\n[scanner]\nfrom = 118\nto = 137.5\nsettle_ms = 20\nresume_s = 2.5\nhold_s = \"\"\nthreshold_db = -70\n",
    )
    .expect("write");
    let loaded = config::load_config(&dir).expect("load");
    assert_eq!(loaded.scanner.from, "118");
    assert_eq!(loaded.scanner.to, "137.5");
    assert_eq!(loaded.scanner.settle_ms, "20");
    assert_eq!(loaded.scanner.resume_s, "2.5");
    assert!((loaded.scanner.threshold_db + 70.0).abs() < 1e-9);
}
