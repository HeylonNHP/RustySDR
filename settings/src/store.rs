//! Writing single settings into `config.toml` without disturbing the rest of it.
//!
//! The file is the user's: comments, order, spacing and keys this version does not know all
//! stay. Only the values named are changed or added.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value};

use crate::{ConfigError, SessionConfig};
use crate::{
    SavedCut, SavedNoiseBlanking, SavedNoiseMethod, SavedNoiseReduction, SavedTail, SavedTone,
};

/// A setting that the program writes back.
#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    /// Spectrum frames a second.
    FrameRate(u32),
    /// Bins in each spectrum frame.
    FftSize(u32),
    /// Samples a second.
    SampleRate(u32),
    CaptureDelayMs(u32),
    /// The tuner's filter width in hertz, or 0 for automatic.
    TunerBandwidth(u32),
    ColorMap(String),
    /// Whether the spectrum's dB scale follows the noise.
    AutomaticRange(bool),
    NewRowsOnly(bool),
    FloorDb(f64),
    RangeDb(f64),
    AutoRangeDb(f64),
    /// The window's size when not maximized, in logical pixels.
    WindowSize {
        width: u32,
        height: u32,
    },
    Maximized(bool),
    PanelShown(bool),
    PanelOnRight(bool),
    PanelWidth(u32),
    /// The spectrum's share of the pictures' height, in percent.
    PlotPercent(u32),
    /// The names of the panel's sections that are folded shut.
    FoldedSections(Vec<String>),
    /// Where recordings go, as the user typed it.
    RecordingFolder(String),
    RecordingFormat(String),
    RecordingRate(u32),
    RecordingStereo(bool),
    RecordingSkipSilence(bool),
    RecordingFlacLevel(u8),
    /// What the scanner window holds.
    Scanner(Box<crate::ScannerConfig>),
    /// The scanner's channel list as CSV. It goes in a file of its own, [`CHANNELS_FILE`], not
    /// in `config.toml`.
    ScannerChannels(String),
    /// How the receiver was left. Values that are `None` stay as they are in the file.
    Session(Box<SessionConfig>),
}

/// The scanner's channel list, in the config directory.
pub const CHANNELS_FILE: &str = "scanner_channels.csv";

/// Write `settings` into `config.toml` in `config_dir`, leaving everything else as it is.
///
/// The new file is written beside the old one and then takes its place, so a failure part way
/// leaves the old file whole.
///
/// # Errors
///
/// Returns [`ConfigError`] if the file cannot be read or written, is not valid TOML, or has
/// something other than a table where a table of settings should be. It is then left untouched.
pub fn save_settings(config_dir: &Path, settings: &[Setting]) -> Result<(), ConfigError> {
    let path = followed(config_dir.join("config.toml"));
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let mut document: DocumentMut = text.parse().map_err(ConfigError::Edit)?;
    // A file started here is the current version. One that exists without a version is left
    // without one, so it is still migrated from the first version.
    if text.trim().is_empty() {
        set(
            &mut document,
            "meta",
            "version",
            Value::from(i64::from(crate::version::CURRENT_VERSION)),
        )?;
    }
    for setting in settings {
        if let Setting::ScannerChannels(csv) = setting {
            std::fs::create_dir_all(config_dir)?;
            replace(&followed(config_dir.join(CHANNELS_FILE)), csv)?;
        } else {
            apply(&mut document, setting)?;
        }
    }
    let new = document.to_string();
    if new == text {
        return Ok(());
    }
    std::fs::create_dir_all(config_dir)?;
    replace(&path, &new)
}

/// The file a link leads to, so that replacing it leaves a link to a file kept elsewhere as a
/// link.
fn followed(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

fn apply(document: &mut DocumentMut, setting: &Setting) -> Result<(), ConfigError> {
    let whole = |number: u32| Value::from(i64::from(number));
    match setting {
        Setting::FrameRate(rate) => set(document, "spectrum", "fft_rate", whole(*rate)),
        Setting::FftSize(bins) => set(document, "spectrum", "fft_size", whole(*bins)),
        Setting::SampleRate(hz) => set(document, "device", "sample_rate", f64::from(*hz).into()),
        Setting::CaptureDelayMs(ms) => set(
            document,
            "device",
            "capture_delay_ms",
            i64::from(*ms).into(),
        ),
        Setting::TunerBandwidth(hz) => {
            set(document, "device", "tuner_bandwidth", f64::from(*hz).into())
        },
        Setting::ColorMap(name) => set(document, "spectrum", "color_map", name.as_str().into()),
        Setting::AutomaticRange(on) => set(document, "spectrum", "auto_range", (*on).into()),
        Setting::NewRowsOnly(on) => set(
            document,
            "spectrum",
            "waterfall_new_rows_only",
            (*on).into(),
        ),
        Setting::FloorDb(db) => set(document, "spectrum", "floor_db", (*db).into()),
        Setting::RangeDb(db) => set(document, "spectrum", "range_db", (*db).into()),
        Setting::AutoRangeDb(db) => set(document, "spectrum", "auto_range_db", (*db).into()),
        Setting::WindowSize { width, height } => {
            let ui = table(document.as_item_mut(), "ui")?;
            let geometry = ui
                .as_table_like_mut()
                .ok_or(ConfigError::NotATable("ui"))?
                .entry("geometry")
                .or_insert_with(|| Item::Value(InlineTable::new().into()));
            put(geometry, "geometry", "width", whole(*width))?;
            put(geometry, "geometry", "height", whole(*height))
        },
        Setting::Maximized(on) => set(document, "ui", "maximized", (*on).into()),
        Setting::PanelShown(on) => set(document, "ui", "panel_shown", (*on).into()),
        Setting::PanelOnRight(on) => set(document, "ui", "panel_on_right", (*on).into()),
        Setting::PanelWidth(width) => set(document, "ui", "panel_width", whole(*width)),
        Setting::PlotPercent(percent) => set(document, "ui", "plot_percent", whole(*percent)),
        Setting::FoldedSections(names) => {
            let names: Array = names.iter().map(String::as_str).collect();
            set(document, "ui", "folded_sections", names.into())
        },
        Setting::RecordingFolder(folder) => {
            set(document, "recording", "folder", folder.as_str().into())
        },
        Setting::RecordingFormat(format) => {
            set(document, "recording", "format", format.as_str().into())
        },
        Setting::RecordingRate(hz) => set(document, "recording", "sample_rate", whole(*hz)),
        Setting::RecordingStereo(on) => set(document, "recording", "stereo", (*on).into()),
        Setting::RecordingSkipSilence(on) => {
            set(document, "recording", "skip_silence", (*on).into())
        },
        Setting::RecordingFlacLevel(level) => set(
            document,
            "recording",
            "flac_level",
            whole(u32::from(*level)),
        ),
        // Written as a file of its own, before this is reached.
        Setting::ScannerChannels(_) => Ok(()),
        Setting::Scanner(scanner) => {
            set(document, "scanner", "range", scanner.range.into())?;
            set(document, "scanner", "from", scanner.from.as_str().into())?;
            set(document, "scanner", "to", scanner.to.as_str().into())?;
            set(
                document,
                "scanner",
                "threshold_db",
                scanner.threshold_db.into(),
            )?;
            set(
                document,
                "scanner",
                "settle_ms",
                scanner.settle_ms.as_str().into(),
            )?;
            set(
                document,
                "scanner",
                "resume_s",
                scanner.resume_s.as_str().into(),
            )?;
            set(
                document,
                "scanner",
                "hold_s",
                scanner.hold_s.as_str().into(),
            )?;
            let excluded: Array = scanner
                .excluded_hz
                .iter()
                .map(|&hz| i64::try_from(hz).unwrap_or(i64::MAX))
                .collect();
            set(document, "scanner", "excluded_hz", excluded.into())
        },
        Setting::Session(session) => save_session(document, session),
    }
}

fn tone(tone: SavedTone) -> Value {
    let mut table = InlineTable::new();
    table.insert("on", tone.on.into());
    table.insert("db", tone.db.into());
    table.into()
}

fn noise_reduction(saved: SavedNoiseReduction) -> Value {
    let mut table = InlineTable::new();
    table.insert("on", saved.on.into());
    table.insert("db", saved.db.into());
    let method = match saved.method {
        SavedNoiseMethod::Neural => "neural",
        SavedNoiseMethod::Spectral | SavedNoiseMethod::Other => "spectral",
    };
    table.insert("method", method.into());
    table.into()
}

fn noise_blanking(saved: SavedNoiseBlanking) -> Value {
    let mut table = InlineTable::new();
    table.insert("on", saved.on.into());
    table.insert("times", saved.times.into());
    table.into()
}

fn cut(cut: SavedCut) -> Value {
    let mut table = InlineTable::new();
    table.insert("high_pass", cut.high_pass.into());
    table.insert("low_pass", cut.low_pass.into());
    table.into()
}

fn tail(tail: SavedTail) -> Value {
    let mut table = InlineTable::new();
    table.insert("on", tail.on.into());
    table.insert("hold_ms", tail.hold_ms.into());
    if let Some(margin_ms) = tail.margin_ms {
        table.insert("margin_ms", margin_ms.into());
    }
    table.into()
}

fn save_session(document: &mut DocumentMut, session: &SessionConfig) -> Result<(), ConfigError> {
    let hz = |hz: u64| Value::from(i64::try_from(hz).unwrap_or(i64::MAX));
    let values: [(&str, Option<Value>); 45] = [
        ("frequency_hz", session.frequency_hz.map(hz)),
        ("center_hz", session.center_hz.map(hz)),
        ("mode", session.mode.as_deref().map(Value::from)),
        ("wide_width_hz", session.wide_width_hz.map(|w| hz(w.into()))),
        (
            "narrow_width_hz",
            session.narrow_width_hz.map(|w| hz(w.into())),
        ),
        ("am_width_hz", session.am_width_hz.map(|w| hz(w.into()))),
        (
            "am_detector",
            session.am_detector.as_deref().map(Value::from),
        ),
        ("stereo", session.stereo.as_deref().map(Value::from)),
        (
            "stereo_threshold_db",
            session.stereo_threshold_db.map(Value::from),
        ),
        (
            "click_suppressor",
            session.click_suppressor.map(Value::from),
        ),
        ("nb", session.nb.map(noise_blanking)),
        ("tone_fm_w", session.tone_fm_w.map(tone)),
        ("tone_fm_n", session.tone_fm_n.map(tone)),
        ("tone_am", session.tone_am.map(tone)),
        ("tone_usb", session.tone_usb.map(tone)),
        ("tone_lsb", session.tone_lsb.map(tone)),
        ("nr_fm_n", session.nr_fm_n.map(noise_reduction)),
        ("nr_am", session.nr_am.map(noise_reduction)),
        ("nr_usb", session.nr_usb.map(noise_reduction)),
        ("nr_lsb", session.nr_lsb.map(noise_reduction)),
        ("cut_fm_w", session.cut_fm_w.map(cut)),
        ("cut_fm_n", session.cut_fm_n.map(cut)),
        ("cut_am", session.cut_am.map(cut)),
        ("cut_usb", session.cut_usb.map(cut)),
        ("cut_lsb", session.cut_lsb.map(cut)),
        ("tail_fm_w", session.tail_fm_w.map(tail)),
        ("tail_fm_n", session.tail_fm_n.map(tail)),
        ("tail_am", session.tail_am.map(tail)),
        ("tail_usb", session.tail_usb.map(tail)),
        ("tail_lsb", session.tail_lsb.map(tail)),
        ("ssb_width_hz", session.ssb_width_hz.map(|w| hz(w.into()))),
        ("ssb_agc", session.ssb_agc.as_deref().map(Value::from)),
        (
            "de_emphasis",
            session.de_emphasis.as_deref().map(Value::from),
        ),
        ("gain_db", session.gain_db.map(Value::from)),
        ("tuner_agc", session.tuner_agc.map(Value::from)),
        ("rtl_agc", session.rtl_agc.map(Value::from)),
        ("dc_block", session.dc_block.map(Value::from)),
        ("ppm", session.ppm.map(Value::from)),
        (
            "direct_sampling",
            session.direct_sampling.as_deref().map(Value::from),
        ),
        ("offset_tuning", session.offset_tuning.map(Value::from)),
        ("bias_tee", session.bias_tee.map(Value::from)),
        ("squelch_on", session.squelch_on.map(Value::from)),
        ("squelch_db", session.squelch_db.map(Value::from)),
        ("volume", session.volume.map(Value::from)),
        ("muted", session.muted.map(Value::from)),
    ];
    for (key, value) in values {
        if let Some(value) = value {
            set(document, "session", key, value)?;
        }
    }
    Ok(())
}

/// The table `name` in `parent`, added if it is missing.
fn table<'a>(parent: &'a mut Item, name: &'static str) -> Result<&'a mut Item, ConfigError> {
    let item = parent
        .as_table_like_mut()
        .ok_or(ConfigError::NotATable(name))?
        .entry(name)
        .or_insert_with(|| Item::Table(Table::new()));
    if item.is_table_like() {
        Ok(item)
    } else {
        Err(ConfigError::NotATable(name))
    }
}

fn set(
    document: &mut DocumentMut,
    section: &'static str,
    key: &str,
    value: Value,
) -> Result<(), ConfigError> {
    put(table(document.as_item_mut(), section)?, section, key, value)
}

/// Set `key`, keeping the spacing and any comment around the old value.
fn put(
    table: &mut Item,
    name: &'static str,
    key: &str,
    mut value: Value,
) -> Result<(), ConfigError> {
    let table = table
        .as_table_like_mut()
        .ok_or(ConfigError::NotATable(name))?;
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        *value.decor_mut() = old.decor().clone();
        *old = value;
    } else {
        table.insert(key, Item::Value(value));
    }
    Ok(())
}

pub(crate) fn replace(path: &Path, text: &str) -> Result<(), ConfigError> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let temporary = Path::new(&temporary);
    let written = (|| {
        let mut file = std::fs::File::create(temporary)?;
        if let Ok(old) = std::fs::metadata(path) {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(temporary, path)
    })();
    if written.is_err() {
        // Best effort: the error worth reporting is the first one.
        let _ = std::fs::remove_file(temporary);
    }
    written.map_err(ConfigError::from)
}
