use std::path::Path;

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
    name: &str,
    preset: &Preset,
) -> Result<(), ConfigError> {
    let pdir = dir.join(&cfg.presets_dir);
    std::fs::create_dir_all(&pdir)?;
    let path = pdir.join(format!("{name}.toml"));
    let pf = PresetFile {
        name: name.to_string(),
        preset: preset.clone(),
    };
    let text = toml::to_string_pretty(&pf)?;
    std::fs::write(path, text)?;
    Ok(())
}

/// Delete a preset file.
pub fn delete_preset(dir: &Path, cfg: &Config, name: &str) -> Result<(), ConfigError> {
    let pdir = dir.join(&cfg.presets_dir);
    let path = pdir.join(format!("{name}.toml"));
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}
