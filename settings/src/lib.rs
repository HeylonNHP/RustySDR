//! Configuration for RustySDR.
//!
//! Layout: $RUSTYSDR_CONFIG_DIR/
//!   config.toml          — main config (single monolithic file)
//!   bookmarks.toml       — single user-owned bookmark list
//!   bandplans/           — one file per band plan
//!   presets/             — one file per named preset
//!
//! Config dir: OS-conformant by default, overridable via --config-dir / RUSTYSDR_CONFIG_DIR.
//!   Linux:   ~/.config/RustySDR/
//!   Windows: %APPDATA%\RustySDR\
//!   macOS:   ~/Library/Application Support/RustySDR/
//!
//! Format: TOML, schema-less (tolerate unknown keys), versioned (`[meta] version`),
//!         with migration code per version transition.
//!
//! How the receiver was left (frequency, mode, gain, volume, squelch and so on) is kept in
//! `[session]`; see [`SessionConfig`].
//! Window geometry IS persisted (validated on restore).

pub mod channel_lists;
pub mod dir;
pub mod files;
pub mod geometry;
pub mod load;
pub mod store;
pub mod version;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use load::{ConfigWarning, Loaded};

// ---- errors ----

#[derive(Debug)]
pub enum ConfigError {
    Io(std::io::Error),
    Toml(toml::de::Error),
    TomlSer(toml::ser::Error),
    OldVersion {
        found: u32,
        current: u32,
    },
    NotFound(String),
    /// The file could not be parsed for editing.
    Edit(toml_edit::TomlError),
    /// Something other than a table is where a table of settings should be.
    NotATable(&'static str),
    /// A name that cannot be used for a file, and why.
    BadName {
        name: String,
        why: &'static str,
    },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Io(e) => write!(f, "IO error: {e}"),
            ConfigError::Toml(e) => write!(f, "TOML parse error: {e}"),
            ConfigError::TomlSer(e) => write!(f, "TOML serialize error: {e}"),
            ConfigError::OldVersion { found, current } => {
                write!(f, "config version {found} is too old (current: {current})")
            },
            ConfigError::NotFound(p) => write!(f, "config file not found: {p}"),
            ConfigError::Edit(e) => write!(f, "TOML parse error: {e}"),
            ConfigError::NotATable(name) => write!(f, "`{name}` in the config is not a table"),
            ConfigError::BadName { name, why } => {
                write!(f, "\"{name}\" cannot be used as a name: {why}")
            },
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<std::io::Error> for ConfigError {
    fn from(e: std::io::Error) -> Self {
        ConfigError::Io(e)
    }
}

impl From<toml::ser::Error> for ConfigError {
    fn from(e: toml::ser::Error) -> Self {
        ConfigError::TomlSer(e)
    }
}

impl From<toml::de::Error> for ConfigError {
    fn from(e: toml::de::Error) -> Self {
        ConfigError::Toml(e)
    }
}

// ---- Config ----

/// Main configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)] // uses Default impl when fields are missing
pub struct Config {
    /// A file with no `[meta]` predates versioning, so it is version 1 and is migrated.
    #[serde(rename = "meta", default = "Meta::unversioned")]
    pub meta: Meta,
    #[serde(rename = "device")]
    pub device: DeviceConfig,
    #[serde(rename = "spectrum")]
    pub spectrum: SpectrumConfig,
    #[serde(rename = "demod")]
    pub demod: DemodConfig,
    #[serde(rename = "recording")]
    pub recording: RecordingConfig,
    /// What the scanner window was left holding.
    pub scanner: ScannerConfig,
    /// Active band plan, naming a file in `bandplans/`.
    #[serde(default = "bandplan_default")]
    pub bandplan: String,
    /// Whether the band plan overlay is shown.
    #[serde(default = "bandplan_enabled_default")]
    pub bandplan_enabled: bool,
    /// Path to the bookmarks file (relative to config dir).
    #[serde(default = "bookmarks_file_default")]
    pub bookmarks_file: String,
    /// Directory for preset files (relative to config dir).
    #[serde(default = "presets_dir_default")]
    pub presets_dir: String,
    #[serde(rename = "ui")]
    pub ui: UiConfig,
    /// How the receiver was left.
    #[serde(default)]
    pub session: SessionConfig,
    #[serde(rename = "remote_control")]
    pub remote_control: RemoteControlConfig,
}

/// How the receiver was left, written by the program. Every value is optional, and one of the
/// wrong type counts as missing, so that it cannot stop the config loading.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionConfig {
    #[serde(deserialize_with = "lenient")]
    pub frequency_hz: Option<u64>,
    #[serde(deserialize_with = "lenient")]
    pub center_hz: Option<u64>,
    #[serde(deserialize_with = "lenient")]
    pub mode: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub wide_width_hz: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    pub narrow_width_hz: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    pub am_width_hz: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    pub am_detector: Option<String>,
    /// Wide FM's stereo: "mono", "stereo" or "auto".
    #[serde(deserialize_with = "lenient")]
    pub stereo: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub stereo_threshold_db: Option<i64>,
    /// Wide FM's click suppressor.
    #[serde(deserialize_with = "lenient")]
    pub click_suppressor: Option<bool>,
    /// The impulse noise blanker, which works in every mode.
    #[serde(deserialize_with = "lenient")]
    pub nb: Option<SavedNoiseBlanking>,
    #[serde(deserialize_with = "lenient")]
    pub ssb_width_hz: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    pub ssb_agc: Option<String>,
    /// Each mode's tone control.
    #[serde(deserialize_with = "lenient")]
    pub tone_fm_w: Option<SavedTone>,
    #[serde(deserialize_with = "lenient")]
    pub tone_fm_n: Option<SavedTone>,
    #[serde(deserialize_with = "lenient")]
    pub tone_am: Option<SavedTone>,
    #[serde(deserialize_with = "lenient")]
    pub tone_usb: Option<SavedTone>,
    #[serde(deserialize_with = "lenient")]
    pub tone_lsb: Option<SavedTone>,
    /// Each mode's noise reduction. There is none in wide FM.
    #[serde(deserialize_with = "lenient")]
    pub nr_fm_n: Option<SavedNoiseReduction>,
    #[serde(deserialize_with = "lenient")]
    pub nr_am: Option<SavedNoiseReduction>,
    #[serde(deserialize_with = "lenient")]
    pub nr_usb: Option<SavedNoiseReduction>,
    #[serde(deserialize_with = "lenient")]
    pub nr_lsb: Option<SavedNoiseReduction>,
    /// Each mode's audio cuts.
    #[serde(deserialize_with = "lenient")]
    pub cut_fm_w: Option<SavedCut>,
    #[serde(deserialize_with = "lenient")]
    pub cut_fm_n: Option<SavedCut>,
    #[serde(deserialize_with = "lenient")]
    pub cut_am: Option<SavedCut>,
    #[serde(deserialize_with = "lenient")]
    pub cut_usb: Option<SavedCut>,
    #[serde(deserialize_with = "lenient")]
    pub cut_lsb: Option<SavedCut>,
    /// Each mode's zero-tail squelch.
    #[serde(deserialize_with = "lenient")]
    pub tail_fm_w: Option<SavedTail>,
    #[serde(deserialize_with = "lenient")]
    pub tail_fm_n: Option<SavedTail>,
    #[serde(deserialize_with = "lenient")]
    pub tail_am: Option<SavedTail>,
    #[serde(deserialize_with = "lenient")]
    pub tail_usb: Option<SavedTail>,
    #[serde(deserialize_with = "lenient")]
    pub tail_lsb: Option<SavedTail>,
    #[serde(deserialize_with = "lenient")]
    pub de_emphasis: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub gain_db: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub tuner_agc: Option<bool>,
    #[serde(deserialize_with = "lenient")]
    pub rtl_agc: Option<bool>,
    #[serde(deserialize_with = "lenient")]
    pub dc_block: Option<bool>,
    /// Crystal correction in parts per million.
    #[serde(deserialize_with = "lenient")]
    pub ppm: Option<i64>,
    /// `off`, `i` or `q`.
    #[serde(deserialize_with = "lenient")]
    pub direct_sampling: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub offset_tuning: Option<bool>,
    #[serde(deserialize_with = "lenient")]
    pub bias_tee: Option<bool>,
    #[serde(deserialize_with = "lenient")]
    pub squelch_on: Option<bool>,
    #[serde(deserialize_with = "lenient")]
    pub squelch_db: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub volume: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub muted: Option<bool>,
}

/// A tone control as it was left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedTone {
    pub on: bool,
    pub db: i64,
}

/// How noise reduction was left. A name this version does not know reads as `Other`, and a key
/// that is missing, as the spectral method that files from before the choice always meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedNoiseMethod {
    #[default]
    Spectral,
    Neural,
    #[serde(other)]
    Other,
}

/// A noise reduction as it was left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedNoiseReduction {
    pub on: bool,
    pub db: i64,
    #[serde(default)]
    pub method: SavedNoiseMethod,
}

/// The impulse noise blanker as it was left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedNoiseBlanking {
    pub on: bool,
    pub times: i64,
}

/// The audio cuts as they were left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedCut {
    pub high_pass: bool,
    pub low_pass: bool,
}

/// A zero-tail squelch as it was left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedTail {
    pub on: bool,
    pub hold_ms: i64,
    /// Missing from a file written before there was a choice.
    #[serde(default)]
    pub margin_ms: Option<i64>,
}

fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(toml::Value::deserialize(deserializer)?.try_into().ok())
}

/// Metadata section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    #[serde(default = "meta_version_default")]
    pub version: u32,
}

impl Meta {
    fn unversioned() -> Self {
        Self {
            version: version::UNVERSIONED,
        }
    }
}

fn meta_version_default() -> u32 {
    version::UNVERSIONED
}

/// Device configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceConfig {
    /// Preferred devices, in order. First available is used.
    #[serde(default)]
    pub devices: Vec<DeviceEntry>,
    /// Default device type when the user hasn't picked one.
    #[serde(default = "default_device_type_default")]
    pub default_device_type: String,
    /// Default sample rate (Hz).
    #[serde(default = "sample_rate_default")]
    pub sample_rate: f64,
    /// The tuner's filter width in hertz; 0 lets it follow the sample rate.
    #[serde(default)]
    pub tuner_bandwidth: f64,
    /// How far behind the radio to run, in milliseconds; 0 is no delay.
    #[serde(default)]
    pub capture_delay_ms: u32,
    /// Default device-side gain (dB). The one in use is saved in `[session]`.
    #[serde(rename = "device_gain_dB", default = "device_gain_db_default")]
    pub device_gain_db: f64,
    /// Default channel/DSP-side gain (dB). The one in use is saved in `[session]`.
    #[serde(rename = "channel_gain_dB", default = "channel_gain_db_default")]
    pub channel_gain_db: f64,
    /// Remove the constant the receiver adds at its centre frequency. Off unless asked for, so
    /// the raw signal stays untouched.
    #[serde(default)]
    pub dc_block: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceEntry {
    #[serde(rename = "type")]
    pub device_type: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub sample_rate: Option<f64>,
}

fn default_device_type_default() -> String {
    "rtlsdr".into()
}
fn sample_rate_default() -> f64 {
    2_048_000.0
}
fn device_gain_db_default() -> f64 {
    20.0
}
fn channel_gain_db_default() -> f64 {
    0.0
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            devices: vec![],
            default_device_type: default_device_type_default(),
            sample_rate: sample_rate_default(),
            tuner_bandwidth: 0.0,
            capture_delay_ms: 0,
            device_gain_db: device_gain_db_default(),
            channel_gain_db: channel_gain_db_default(),
            dc_block: false,
        }
    }
}

/// Spectrum / waterfall defaults (user prefs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpectrumConfig {
    #[serde(default = "spectrum_fft_size_default")]
    pub fft_size: u32,
    #[serde(default = "spectrum_fft_rate_default")]
    pub fft_rate: u32,
    #[serde(default = "spectrum_fft_window_default")]
    pub fft_window: String,
    #[serde(default = "spectrum_fft_height_default")]
    pub fft_height: u32,
    #[serde(default = "spectrum_peak_hold_default")]
    pub peak_hold: u32,
    #[serde(default = "spectrum_spectrum_averaging_default")]
    pub spectrum_averaging: u32,
    #[serde(default = "spectrum_waterfall_history_default")]
    pub waterfall_history: u32,
    #[serde(default = "spectrum_color_map_default")]
    pub color_map: String,
    /// Whether the spectrum's dB scale follows the noise; if not, `floor_db` and `range_db`.
    /// Colour only the new waterfall rows, not the whole picture at each update.
    #[serde(default)]
    pub waterfall_new_rows_only: bool,
    #[serde(default = "spectrum_auto_range_default")]
    pub auto_range: bool,
    #[serde(default = "spectrum_floor_db_default")]
    pub floor_db: f64,
    #[serde(default = "spectrum_range_db_default")]
    pub range_db: f64,
    /// How tall the automatic scale is, in dB. Less shows weak signals better; more fits
    /// stronger ones in.
    #[serde(default = "spectrum_auto_range_db_default")]
    pub auto_range_db: f64,
    #[serde(default = "spectrum_zoom_model_default")]
    pub zoom_model: String,
}

fn spectrum_fft_size_default() -> u32 {
    2048
}
fn spectrum_fft_rate_default() -> u32 {
    30
}
fn spectrum_fft_window_default() -> String {
    "hann".into()
}
fn spectrum_fft_height_default() -> u32 {
    256
}
fn spectrum_peak_hold_default() -> u32 {
    3
}
fn spectrum_spectrum_averaging_default() -> u32 {
    5
}
fn spectrum_waterfall_history_default() -> u32 {
    200
}
fn spectrum_color_map_default() -> String {
    "default".into()
}
fn spectrum_auto_range_default() -> bool {
    true
}
fn spectrum_floor_db_default() -> f64 {
    -90.0
}
fn spectrum_range_db_default() -> f64 {
    60.0
}
fn spectrum_auto_range_db_default() -> f64 {
    60.0
}
fn spectrum_zoom_model_default() -> String {
    "dynamic_fft".into()
}

impl Default for SpectrumConfig {
    fn default() -> Self {
        Self {
            fft_size: spectrum_fft_size_default(),
            fft_rate: spectrum_fft_rate_default(),
            fft_window: spectrum_fft_window_default(),
            fft_height: spectrum_fft_height_default(),
            peak_hold: spectrum_peak_hold_default(),
            spectrum_averaging: spectrum_spectrum_averaging_default(),
            waterfall_history: spectrum_waterfall_history_default(),
            color_map: spectrum_color_map_default(),
            waterfall_new_rows_only: false,
            auto_range: spectrum_auto_range_default(),
            floor_db: spectrum_floor_db_default(),
            range_db: spectrum_range_db_default(),
            auto_range_db: spectrum_auto_range_db_default(),
            zoom_model: spectrum_zoom_model_default(),
        }
    }
}

/// Demod / audio defaults (user prefs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DemodConfig {
    #[serde(default = "demod_default_mode_default")]
    pub default_mode: String,
    #[serde(default = "demod_default_bandwidth_default")]
    pub default_bandwidth: f64,
    #[serde(default = "demod_default_squelch_default")]
    pub default_squelch: f64,
    #[serde(default = "demod_de_emphasis_default")]
    pub de_emphasis: String,
    /// Audio output device name (empty = system default).
    #[serde(default)]
    pub audio_output_device: String,
    /// Default volume (0..1). The one in use is saved in `[session]`.
    #[serde(default = "demod_default_volume_default")]
    pub default_volume: f64,
    /// Default audio output sink.
    #[serde(default = "demod_default_audio_output_default")]
    pub audio_output: String,
}

fn demod_default_mode_default() -> String {
    "fm_w".into()
}
fn demod_default_bandwidth_default() -> f64 {
    200_000.0
}
fn demod_default_squelch_default() -> f64 {
    -60.0
}
fn demod_de_emphasis_default() -> String {
    "50us".into()
}
fn demod_default_volume_default() -> f64 {
    0.8
}
fn demod_default_audio_output_default() -> String {
    "default".into()
}

impl Default for DemodConfig {
    fn default() -> Self {
        Self {
            default_mode: demod_default_mode_default(),
            default_bandwidth: demod_default_bandwidth_default(),
            default_squelch: demod_default_squelch_default(),
            de_emphasis: demod_de_emphasis_default(),
            audio_output_device: String::new(),
            default_volume: demod_default_volume_default(),
            audio_output: demod_default_audio_output_default(),
        }
    }
}

/// What the scanner window holds, as typed. The boxes are kept as text so that half-typed values
/// come back as they were left; the window checks them when a scan starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScannerConfig {
    /// Scan a range (true) or the channel list.
    pub range: bool,
    /// The range's ends, in MHz.
    #[serde(deserialize_with = "text_or_number")]
    pub from: String,
    #[serde(deserialize_with = "text_or_number")]
    pub to: String,
    /// The spectrum level a peak must reach, in dB.
    pub threshold_db: f64,
    #[serde(deserialize_with = "text_or_number")]
    pub settle_ms: String,
    #[serde(deserialize_with = "text_or_number")]
    pub resume_s: String,
    #[serde(deserialize_with = "text_or_number")]
    pub hold_s: String,
    /// Frequencies the scan never stops on, in hertz.
    pub excluded_hz: Vec<u64>,
}

/// A box's value written by hand as a number, `settle_ms = 20`, is read as the text `"20"`. The
/// program writes text, and one number in the wrong form would stop the whole config loading.
fn text_or_number<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Text(String),
        Whole(i64),
        Fraction(f64),
    }
    Ok(match Value::deserialize(deserializer)? {
        Value::Text(text) => text,
        Value::Whole(number) => number.to_string(),
        Value::Fraction(number) => number.to_string(),
    })
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            range: true,
            from: String::new(),
            to: String::new(),
            threshold_db: -60.0,
            settle_ms: "10".into(),
            resume_s: "2".into(),
            hold_s: String::new(),
            excluded_hz: Vec::new(),
        }
    }
}

/// Recording config (destination / template), NOT output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingConfig {
    /// Folder for recordings (absolute or relative to config dir).
    #[serde(default = "recording_folder_default")]
    pub folder: String,
    /// Filename template. Tokens: {date}, {time}, {freq}, {mode}, {seq}.
    #[serde(default = "recording_template_default")]
    pub template: String,
    /// Minimum recording duration (seconds). Recordings shorter than this are dropped.
    #[serde(default = "recording_min_duration_default")]
    pub min_duration: f64,
    /// Sequence width (digits).
    #[serde(default = "recording_seq_width_default")]
    pub seq_width: u32,
    /// The file format: "flac" or "wav".
    #[serde(default = "recording_format_default")]
    pub format: String,
    /// The recording's sample rate in hertz: 8000, 16000, 22050, 44100 or 48000.
    #[serde(default = "recording_rate_default")]
    pub sample_rate: u32,
    /// Two channels; otherwise one, the two mixed.
    #[serde(default = "recording_stereo_default")]
    pub stereo: bool,
    /// Pause while the squelch is shut.
    #[serde(default)]
    pub skip_silence: bool,
    /// How hard the FLAC encoder works, 0 (fastest) to 8 (smallest).
    #[serde(default = "recording_flac_level_default")]
    pub flac_level: u8,
}

fn recording_flac_level_default() -> u8 {
    5
}

fn recording_format_default() -> String {
    "flac".into()
}
fn recording_rate_default() -> u32 {
    48_000
}
fn recording_stereo_default() -> bool {
    true
}

fn recording_folder_default() -> String {
    "recordings".into()
}
fn recording_template_default() -> String {
    "{date}_{time}_{freq}_{mode}_{seq}".into()
}
fn recording_min_duration_default() -> f64 {
    2.0
}
fn recording_seq_width_default() -> u32 {
    3
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            folder: recording_folder_default(),
            template: recording_template_default(),
            min_duration: recording_min_duration_default(),
            seq_width: recording_seq_width_default(),
            format: recording_format_default(),
            sample_rate: recording_rate_default(),
            stereo: recording_stereo_default(),
            skip_silence: false,
            flac_level: recording_flac_level_default(),
        }
    }
}

/// UI config (window geometry + theme).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    #[serde(default = "ui_theme_default")]
    pub theme: String,
    #[serde(default = "ui_show_menu_default")]
    pub show_menu: bool,
    #[serde(default = "ui_show_waterfall_default")]
    pub show_waterfall: bool,
    #[serde(default = "ui_fullscreen_default")]
    pub fullscreen: bool,
    #[serde(default = "ui_maximized_default")]
    pub maximized: bool,
    #[serde(default = "ui_geometry_default")]
    pub geometry: geometry::WindowGeometry,
    /// The side panel of settings.
    #[serde(default = "ui_panel_shown_default")]
    pub panel_shown: bool,
    #[serde(default)]
    pub panel_on_right: bool,
    #[serde(default = "ui_panel_width_default")]
    pub panel_width: u32,
    /// How much of the pictures' height the spectrum takes, in percent; the waterfall has the
    /// rest.
    #[serde(default = "ui_plot_percent_default")]
    pub plot_percent: u32,
    /// Names of the panel's sections that are folded shut.
    #[serde(default)]
    pub folded_sections: Vec<String>,
}

fn ui_theme_default() -> String {
    "dark".into()
}
fn ui_show_menu_default() -> bool {
    true
}
fn ui_show_waterfall_default() -> bool {
    true
}
fn ui_fullscreen_default() -> bool {
    false
}
fn ui_maximized_default() -> bool {
    false
}
fn ui_geometry_default() -> geometry::WindowGeometry {
    geometry::WindowGeometry::default()
}
fn ui_panel_shown_default() -> bool {
    true
}
fn ui_panel_width_default() -> u32 {
    300
}
fn ui_plot_percent_default() -> u32 {
    33
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: ui_theme_default(),
            show_menu: ui_show_menu_default(),
            show_waterfall: ui_show_waterfall_default(),
            fullscreen: ui_fullscreen_default(),
            maximized: ui_maximized_default(),
            geometry: ui_geometry_default(),
            panel_shown: ui_panel_shown_default(),
            panel_on_right: false,
            panel_width: ui_panel_width_default(),
            plot_percent: ui_plot_percent_default(),
            folded_sections: Vec::new(),
        }
    }
}

/// Remote control config (if enabled).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteControlConfig {
    #[serde(default = "remote_control_enabled_default")]
    pub enabled: bool,
    #[serde(default = "remote_control_port_default")]
    pub port: u16,
}

fn remote_control_enabled_default() -> bool {
    false
}
fn remote_control_port_default() -> u16 {
    7356
}

impl Default for RemoteControlConfig {
    fn default() -> Self {
        Self {
            enabled: remote_control_enabled_default(),
            port: remote_control_port_default(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            meta: Meta {
                version: version::CURRENT_VERSION,
            },
            device: DeviceConfig::default(),
            spectrum: SpectrumConfig::default(),
            demod: DemodConfig::default(),
            recording: RecordingConfig::default(),
            scanner: ScannerConfig::default(),
            bandplan: bandplan_default(),
            bandplan_enabled: bandplan_enabled_default(),
            bookmarks_file: bookmarks_file_default(),
            presets_dir: presets_dir_default(),
            ui: UiConfig::default(),
            session: SessionConfig::default(),
            remote_control: RemoteControlConfig::default(),
        }
    }
}

fn bandplan_default() -> String {
    "broadcast".into()
}
fn bandplan_enabled_default() -> bool {
    true
}
fn bookmarks_file_default() -> String {
    "bookmarks.toml".into()
}
fn presets_dir_default() -> String {
    "presets".into()
}

// ---- public API ----

/// Detect the config directory.
///
/// Priority:
/// 1. `--config-dir` CLI override (passed in explicitly)
/// 2. `RUSTYSDR_CONFIG_DIR` env var
/// 3. Directory next to the executable (if it contains config.toml)
/// 4. Platform default (OS-conformant)
pub fn config_dir(cli_override: Option<&Path>) -> PathBuf {
    if let Some(p) = cli_override {
        return p.to_path_buf();
    }
    if let Ok(d) = std::env::var("RUSTYSDR_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    // Directory next to the executable (portable mode): if the executable's
    // parent directory contains a config.toml, use it.
    if let Ok(exe) = std::env::current_exe() {
        let exe_dir = exe.parent().unwrap_or(Path::new("."));
        let candidate = exe_dir.join("config.toml");
        if candidate.exists() {
            return exe_dir.to_path_buf();
        }
    }
    dir::platform_default()
}

/// The commented example config, written as `config.toml` on the first run.
pub const EXAMPLE: &str = include_str!("../../examples_config/config.toml");

/// Load the config. If there is none, write the commented example first.
///
/// A value that cannot be used, or a file that cannot be parsed at all, does not stop the
/// loading: see [`load`] and [`Loaded::warnings`].
///
/// # Errors
///
/// Returns [`ConfigError`] if the file exists but cannot be read, or the first-run file cannot
/// be written.
pub fn load_or_create(config_dir: &Path) -> Result<Loaded, ConfigError> {
    let path = config_dir.join("config.toml");
    if path.exists() {
        load_config_file(&path)
    } else {
        // On first run the directory does not exist yet.
        std::fs::create_dir_all(config_dir)?;
        store::replace(&path, EXAMPLE)?;
        Ok(load::parse(EXAMPLE))
    }
}

/// Load `config.toml` from `config_dir`.
///
/// # Errors
///
/// Returns [`ConfigError::NotFound`] if there is no file, or [`ConfigError::Io`] if it cannot be
/// read.
pub fn load_config(config_dir: &Path) -> Result<Loaded, ConfigError> {
    load_config_file(&config_dir.join("config.toml"))
}

fn load_config_file(path: &Path) -> Result<Loaded, ConfigError> {
    if !path.exists() {
        return Err(ConfigError::NotFound(path.to_string_lossy().into()));
    }
    let contents = std::fs::read_to_string(path)?;
    Ok(load::parse(&contents))
}

/// Get the path to the bookmarks file.
pub fn bookmarks_path(config_dir: &Path, cfg: &Config) -> PathBuf {
    config_dir.join(&cfg.bookmarks_file)
}

/// Get the path to the presets directory.
pub fn presets_dir_path(config_dir: &Path, cfg: &Config) -> PathBuf {
    config_dir.join(&cfg.presets_dir)
}

/// Get the path to the band plans directory.
pub fn bandplans_dir_path(config_dir: &Path) -> PathBuf {
    config_dir.join("bandplans")
}
