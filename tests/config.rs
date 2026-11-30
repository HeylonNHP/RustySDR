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
    config::save_config(&changed, &dir).expect("save");
    let loaded = config::load_config(&dir).expect("reload");
    assert_eq!(loaded.spectrum.fft_rate, 15);
    assert!((loaded.device.device_gain_db - 12.5).abs() < f64::EPSILON);
    assert_eq!(loaded.bookmarks_file, "other.toml");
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
