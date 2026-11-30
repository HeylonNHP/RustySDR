//! Round-trip and example-file tests for the config layer.

use std::path::{Path, PathBuf};

use rustysdr::config::{self, Config, files, geometry};

/// A fresh, empty directory unique to one test.
fn scratch_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples_config")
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

/// Run the program and check it reads the directory named on the command line.
#[test]
fn config_dir_option_is_used() {
    let dir = scratch_dir("cli_override").join("chosen");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_RustySDR"))
        .arg("--config-dir")
        .arg(&dir)
        // The option must win over the environment variable.
        .env("RUSTYSDR_CONFIG_DIR", dir.with_file_name("from_env"))
        .output()
        .expect("run the program");
    assert!(out.status.success(), "program failed: {out:?}");
    assert!(dir.join("config.toml").exists());
    assert!(!dir.with_file_name("from_env").exists());
}
