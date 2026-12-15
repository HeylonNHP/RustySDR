use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Config, ConfigError};

// ---- bookmarks ----

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookmarksFile {
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub freq: f64,
    pub name: String,
    /// Optional tuning attached to the bookmark.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub bandwidth: Option<f64>,
    #[serde(default)]
    pub gain: Option<f64>,
    #[serde(default)]
    pub filter: Option<f64>,
    #[serde(default)]
    pub squelch: Option<f64>,
}

/// Load bookmarks. Returns an empty list if the file doesn't exist.
pub fn load_bookmarks(dir: &Path, cfg: &Config) -> Result<BookmarksFile, ConfigError> {
    let path = dir.join(&cfg.bookmarks_file);
    if !path.exists() {
        return Ok(BookmarksFile::default());
    }
    let contents = std::fs::read_to_string(path)?;
    let bm: BookmarksFile = toml::from_str(&contents)?;
    Ok(bm)
}

/// Save bookmarks.
pub fn save_bookmarks(
    dir: &Path,
    cfg: &Config,
    bookmarks: &BookmarksFile,
) -> Result<(), ConfigError> {
    let path = dir.join(&cfg.bookmarks_file);
    let text = toml::to_string_pretty(bookmarks)?;
    std::fs::write(path, text)?;
    Ok(())
}

// ---- band plans ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandPlanFile {
    /// Name derived from the filename stem (overrides any `name` in the file).
    #[serde(default)]
    pub name: String,
    pub ranges: Vec<BandPlanRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandPlanRange {
    pub label: String,
    pub center: f64, // Hz
    pub span: f64,   // Hz
}

/// Load band plans from bandplans/ (one file per plan).
pub fn load_bandplans(dir: &Path) -> Result<Vec<BandPlanFile>, ConfigError> {
    let bp_dir = dir.join("bandplans");
    if !bp_dir.exists() {
        return Ok(vec![]);
    }
    let mut plans = Vec::new();
    for entry in std::fs::read_dir(bp_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("toml") {
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            let contents = std::fs::read_to_string(&path)?;
            let mut plan: BandPlanFile = toml::from_str(&contents)?;
            plan.name = stem; // name from stem overrides file content
            plans.push(plan);
        }
    }
    plans.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(plans)
}

// ---- presets ----

/// The name of a preset, checked so that it can only name a file inside the presets folder.
///
/// Letters, digits, spaces and `- _ . ( ) + & '` are allowed, up to 64 characters. A name may not
/// start or end with a dot or a space, and may not be a name Windows reserves for a device
/// (`CON`, `NUL`, `COM1` and so on). Anything else is refused, not changed, so two names can
/// never end up as the same file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetName(String);

/// The longest preset name, in characters.
pub const PRESET_NAME_MAX: usize = 64;

impl PresetName {
    /// Check `name`.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::BadName`] saying why the name was refused.
    pub fn new(name: &str) -> Result<Self, ConfigError> {
        match refusal(name) {
            Some(why) => Err(ConfigError::BadName {
                name: name.to_owned(),
                why,
            }),
            None => Ok(Self(name.to_owned())),
        }
    }

    /// The name as given.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The preset's file, directly inside `folder`.
    fn file_in(&self, folder: &Path) -> Result<PathBuf, ConfigError> {
        self.file_with_extension(folder, "toml")
    }

    /// The file for this name with `extension`, directly inside `folder`.
    pub(crate) fn file_with_extension(
        &self,
        folder: &Path,
        extension: &str,
    ) -> Result<PathBuf, ConfigError> {
        let path = folder.join(format!("{}.{extension}", self.0));
        // The checks above already rule this out; this is a second line of defence.
        if path.parent() == Some(folder) {
            Ok(path)
        } else {
            Err(ConfigError::BadName {
                name: self.0.clone(),
                why: "it leaves the presets folder",
            })
        }
    }
}

impl std::fmt::Display for PresetName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn refusal(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("it is empty");
    }
    if name.chars().count() > PRESET_NAME_MAX {
        return Some("it is longer than 64 characters");
    }
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || " -_.()+&'".contains(c))
    {
        return Some("it has a character other than letters, digits, spaces and - _ . ( ) + & '");
    }
    if name.starts_with(['.', ' ']) || name.ends_with(['.', ' ']) {
        return Some("it starts or ends with a dot or a space");
    }
    if reserved_on_windows(name) {
        return Some("Windows reserves it for a device");
    }
    None
}

/// Whether Windows treats `name` (with any extension) as a device, such as `CON` or `com1.txt`.
fn reserved_on_windows(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        _ => {
            upper.len() == 4
                && (upper.starts_with("COM") || upper.starts_with("LPT"))
                && upper.as_bytes()[3].is_ascii_digit()
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetFile {
    /// Name derived from the filename stem (overrides any `name` in the file).
    #[serde(default)]
    pub name: String,
    pub preset: Preset,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub freq: f64,
    pub mode: String,
    pub bandwidth: f64,
    /// Device-wide, so optional: it would affect every VFO.
    #[serde(default)]
    pub gain: Option<f64>,
    pub filter: f64,
    pub squelch: f64,
}

/// Load presets from presets/ (one file per preset).
pub fn load_presets(dir: &Path, cfg: &Config) -> Result<Vec<PresetFile>, ConfigError> {
    let pdir = dir.join(&cfg.presets_dir);
    if !pdir.exists() {
        return Ok(vec![]);
    }
    let mut presets = Vec::new();
    for entry in std::fs::read_dir(pdir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("toml") {
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            // A file put there by hand with a name we would refuse is left out, not fatal.
            if PresetName::new(&stem).is_err() {
                continue;
            }
            let contents = std::fs::read_to_string(&path)?;
            let mut pf: PresetFile = toml::from_str(&contents)?;
            pf.name = stem; // name from stem overrides file content
            presets.push(pf);
        }
    }
    presets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(presets)
}

/// Save a single preset to its own file.
pub fn save_preset(
    dir: &Path,
    cfg: &Config,
    name: &PresetName,
    preset: &Preset,
) -> Result<(), ConfigError> {
    let pdir = dir.join(&cfg.presets_dir);
    let path = name.file_in(&pdir)?;
    std::fs::create_dir_all(&pdir)?;
    let pf = PresetFile {
        name: name.as_str().to_owned(),
        preset: preset.clone(),
    };
    let text = toml::to_string_pretty(&pf)?;
    std::fs::write(path, text)?;
    Ok(())
}

/// Delete a preset file.
pub fn delete_preset(dir: &Path, cfg: &Config, name: &PresetName) -> Result<(), ConfigError> {
    let path = name.file_in(&dir.join(&cfg.presets_dir))?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}
