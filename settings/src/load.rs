//! Reading `config.toml` so that a bad value costs only itself.
//!
//! The file is read in two passes. The first only parses the TOML; a file that cannot be parsed
//! gives every default and is left as it is. The second puts the file's values over the defaults
//! one at a time and keeps each only if the whole config still reads, so a value of the wrong
//! type falls back to its default. Then the values that read but make no sense, such as a frame
//! rate of 0, are checked. Every value not used becomes a [`ConfigWarning`] for the program to
//! log; nothing is written back.

use messages::{CaptureDelay, FlacLevel, FrameRate, RecordingRate, Squelch};

use crate::{Config, version};

/// A value in the config that was not used, and why. The default was used in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWarning {
    /// Where it is, such as `spectrum.fft_rate`, or `config.toml` for the whole file.
    pub key: String,
    /// The value as written in the file.
    pub value: String,
    pub reason: String,
}

impl std::fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.value.is_empty() {
            write!(f, "{} was not used: {}", self.key, self.reason)
        } else {
            write!(
                f,
                "{} = {} was not used: {}",
                self.key, self.value, self.reason
            )
        }
    }
}

/// A config read from a file, with what in it was not used.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: Config,
    pub warnings: Vec<ConfigWarning>,
    /// Whether the file could be parsed at all. If not, `config` is every default, and the file
    /// cannot have single settings saved into it until it is fixed.
    pub parsed: bool,
}

/// Read a config from the text of `config.toml`, keeping every value that can be used.
#[must_use]
pub fn parse(text: &str) -> Loaded {
    let file: toml::Table = match text.parse() {
        Ok(file) => file,
        Err(error) => {
            return Loaded {
                config: Config::default(),
                warnings: vec![ConfigWarning {
                    key: "config.toml".into(),
                    value: String::new(),
                    reason: format!(
                        "it is not valid TOML, so every setting has its default and the file is \
                         left as it is ({})",
                        error.message().trim_end()
                    ),
                }],
                parsed: false,
            };
        },
    };
    let mut warnings = Vec::new();
    let mut config = overlay(file, &mut warnings);
    version::migrate(&mut config);
    check(&mut config, &mut warnings);
    Loaded {
        config,
        warnings,
        parsed: true,
    }
}

/// The defaults with each of `file`'s values that reads put over them.
fn overlay(file: toml::Table, warnings: &mut Vec<ConfigWarning>) -> Config {
    let mut merged = toml::Table::try_from(Config::default()).expect("the defaults are TOML");
    // Without `[meta]`, the file is from before versions: its default says so.
    merged.remove("meta");
    for (key, value) in file {
        match value {
            toml::Value::Table(section) if !matches!(merged.get(&key), Some(v) if !v.is_table()) =>
            {
                merged
                    .entry(key.clone())
                    .or_insert_with(|| toml::Value::Table(toml::Table::new()));
                for (inner, value) in section {
                    keep_if_it_reads(&mut merged, Some(&key), inner, value, warnings);
                }
            },
            value => keep_if_it_reads(&mut merged, None, key, value, warnings),
        }
    }
    // Every value in `merged` was checked as it went in, so this only fails if the empty table
    // put in for a missing section does not read; then the defaults are the safe answer.
    merged.try_into().unwrap_or_else(|error: toml::de::Error| {
        warnings.push(ConfigWarning {
            key: "config.toml".into(),
            value: String::new(),
            reason: format!("it could not be read ({})", error.message().trim_end()),
        });
        Config::default()
    })
}

/// Put `value` at `key` (inside `section`, if given) and keep it only if the config still reads.
fn keep_if_it_reads(
    merged: &mut toml::Table,
    section: Option<&str>,
    key: String,
    value: toml::Value,
    warnings: &mut Vec<ConfigWarning>,
) {
    let shown = value.to_string();
    let old = place(merged, section).insert(key.clone(), value);
    let Err(error) = merged.clone().try_into::<Config>() else {
        return;
    };
    let slot = place(merged, section);
    match old {
        Some(old) => slot.insert(key.clone(), old),
        None => slot.remove(&key),
    };
    warnings.push(ConfigWarning {
        key: section.map_or_else(|| key.clone(), |section| format!("{section}.{key}")),
        value: shown,
        reason: error.message().trim_end().to_owned(),
    });
}

fn place<'a>(merged: &'a mut toml::Table, section: Option<&str>) -> &'a mut toml::Table {
    match section {
        None => merged,
        Some(section) => merged
            .get_mut(section)
            .and_then(toml::Value::as_table_mut)
            .expect("the section was made a table before its keys"),
    }
}

/// The largest and smallest FFT the spectrum accepts (`engine::spectrum::MIN_FFT_SIZE` and
/// `MAX_FFT_SIZE`; `settings` does not depend on `engine`).
const FFT_SIZES: std::ops::RangeInclusive<u32> = 64..=65_536;

/// Replace each value that reads but cannot be used with its default.
fn check(config: &mut Config, warnings: &mut Vec<ConfigWarning>) {
    let defaults = Config::default();
    let mut fix = Fixer { warnings };
    let (d, s) = (&defaults.device, &mut config.device);
    fix.float(
        &mut s.sample_rate,
        d.sample_rate,
        "device.sample_rate",
        1.0,
        f64::from(u32::MAX),
    );
    fix.float(
        &mut s.tuner_bandwidth,
        d.tuner_bandwidth,
        "device.tuner_bandwidth",
        0.0,
        f64::from(u32::MAX),
    );
    fix.float(
        &mut s.device_gain_db,
        d.device_gain_db,
        "device.device_gain_db",
        -100.0,
        100.0,
    );
    fix.float(
        &mut s.channel_gain_db,
        d.channel_gain_db,
        "device.channel_gain_db",
        -100.0,
        100.0,
    );
    fix.whole(
        &mut s.capture_delay_ms,
        d.capture_delay_ms,
        "device.capture_delay_ms",
        |ms| ms == 0 || CaptureDelay::MS.contains(&ms),
        &format!(
            "it must be 0 or from {} to {} ms",
            CaptureDelay::MS.start(),
            CaptureDelay::MS.end()
        ),
    );

    let (d, s) = (&defaults.spectrum, &mut config.spectrum);
    fix.whole(
        &mut s.fft_rate,
        d.fft_rate,
        "spectrum.fft_rate",
        |rate| FrameRate::new(rate).is_some(),
        &format!("it must be from 1 to {} a second", FrameRate::MAX),
    );
    fix.whole(
        &mut s.fft_size,
        d.fft_size,
        "spectrum.fft_size",
        |size| size.is_power_of_two() && FFT_SIZES.contains(&size),
        &format!(
            "it must be a power of two from {} to {}",
            FFT_SIZES.start(),
            FFT_SIZES.end()
        ),
    );
    fix.float(
        &mut s.floor_db,
        d.floor_db,
        "spectrum.floor_db",
        -200.0,
        50.0,
    );
    fix.float(&mut s.range_db, d.range_db, "spectrum.range_db", 1.0, 200.0);

    let (d, s) = (&defaults.demod, &mut config.demod);
    fix.float(
        &mut s.default_volume,
        d.default_volume,
        "demod.default_volume",
        0.0,
        1.0,
    );
    fix.float(
        &mut s.default_squelch,
        d.default_squelch,
        "demod.default_squelch",
        f64::from(Squelch::MIN_DB),
        f64::from(Squelch::MAX_DB),
    );
    fix.float(
        &mut s.default_bandwidth,
        d.default_bandwidth,
        "demod.default_bandwidth",
        1.0,
        f64::from(u32::MAX),
    );

    let (d, s) = (&defaults.recording, &mut config.recording);
    fix.whole(
        &mut s.sample_rate,
        d.sample_rate,
        "recording.sample_rate",
        |hz| RecordingRate::from_hz(hz).is_some(),
        "it must be one of 8000, 16000, 22050, 44100 or 48000",
    );
    fix.whole(
        &mut s.flac_level,
        d.flac_level,
        "recording.flac_level",
        |level| FlacLevel::new(level).is_some(),
        &format!("it must be from {} to {}", FlacLevel::MIN, FlacLevel::MAX),
    );
    fix.float(
        &mut s.min_duration,
        d.min_duration,
        "recording.min_duration",
        0.0,
        f64::INFINITY,
    );

    let (d, s) = (&defaults.scanner, &mut config.scanner);
    fix.float(
        &mut s.threshold_db,
        d.threshold_db,
        "scanner.threshold_db",
        -200.0,
        50.0,
    );
}

struct Fixer<'a> {
    warnings: &'a mut Vec<ConfigWarning>,
}

impl Fixer<'_> {
    /// A number with a fraction must be a real number from `low` to `high`; TOML allows `nan`
    /// and `inf`, which would turn into nonsense when made a whole number.
    fn float(&mut self, value: &mut f64, default: f64, key: &str, low: f64, high: f64) {
        if !(value.is_finite() && (low..=high).contains(value)) {
            let reason = if high.is_infinite() {
                format!("it must be a number from {low}")
            } else {
                format!("it must be a number from {low} to {high}")
            };
            self.replace(value, default, key, reason);
        }
    }

    fn whole<T: Copy + std::fmt::Display>(
        &mut self,
        value: &mut T,
        default: T,
        key: &str,
        ok: impl Fn(T) -> bool,
        reason: &str,
    ) {
        if !ok(*value) {
            self.replace(value, default, key, reason.to_owned());
        }
    }

    fn replace<T: std::fmt::Display>(
        &mut self,
        value: &mut T,
        default: T,
        key: &str,
        reason: String,
    ) {
        self.warnings.push(ConfigWarning {
            key: key.to_owned(),
            value: value.to_string(),
            reason,
        });
        *value = default;
    }
}
