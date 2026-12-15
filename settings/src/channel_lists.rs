//! Saved channel lists for the scanner: some built into the program, the rest the user's own.
//!
//! A list is the scanner's CSV text (see `ui`'s channel list import), one file a list in the
//! `channel_lists` folder of the config directory, named after the list. The built-in lists are
//! part of the program and cannot be changed or deleted; a file in the folder with the same name
//! as one is ignored.

use std::path::{Path, PathBuf};

use crate::ConfigError;
use crate::files::PresetName;
use crate::store::replace;

/// The folder the user's lists are kept in, inside the config directory.
pub const CHANNEL_LISTS_DIR: &str = "channel_lists";

/// The lists that come with the program: a name, and the CSV text.
const BUILT_IN: &[(&str, &str)] = &[(
    "Australian UHF CB",
    include_str!("../channel_lists/australian_uhf_cb.csv"),
)];

/// A list that can be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelListEntry {
    pub name: String,
    /// Comes with the program, so it cannot be changed or deleted.
    pub built_in: bool,
}

fn built_in(name: &str) -> Option<&'static str> {
    BUILT_IN
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|&(_, csv)| csv)
}

fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join(CHANNEL_LISTS_DIR)
}

fn refuse_built_in(name: &PresetName) -> Result<(), ConfigError> {
    if built_in(name.as_str()).is_some() {
        return Err(ConfigError::BadName {
            name: name.to_string(),
            why: "it is the name of a list that comes with the program",
        });
    }
    Ok(())
}

/// Every list there is: the built-in ones first, then the user's, each in name order.
///
/// A file in the folder that is not a list, or is named in a way a list cannot be, is left out.
///
/// # Errors
///
/// Returns [`ConfigError`] if the folder exists and cannot be read.
pub fn list(config_dir: &Path) -> Result<Vec<ChannelListEntry>, ConfigError> {
    let mut entries: Vec<ChannelListEntry> = BUILT_IN
        .iter()
        .map(|&(name, _)| ChannelListEntry {
            name: name.to_owned(),
            built_in: true,
        })
        .collect();
    let folder = folder(config_dir);
    let mut own = Vec::new();
    match std::fs::read_dir(&folder) {
        Ok(read) => {
            for entry in read {
                let path = entry?.path();
                if path.extension().and_then(|e| e.to_str()) != Some("csv") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if PresetName::new(stem).is_ok() && built_in(stem).is_none() {
                    own.push(stem.to_owned());
                }
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(error.into()),
    }
    own.sort_by_key(|name| name.to_lowercase());
    entries.extend(own.into_iter().map(|name| ChannelListEntry {
        name,
        built_in: false,
    }));
    Ok(entries)
}

/// The CSV text of the list called `name`.
///
/// # Errors
///
/// Returns [`ConfigError`] if the name is not one a list can have, or the file cannot be read.
pub fn load(config_dir: &Path, name: &str) -> Result<String, ConfigError> {
    let name = PresetName::new(name)?;
    if let Some(csv) = built_in(name.as_str()) {
        return Ok(csv.to_owned());
    }
    let path = name.file_with_extension(&folder(config_dir), "csv")?;
    Ok(std::fs::read_to_string(path)?)
}

/// Keep `csv` as the list called `name`, replacing one of the user's with that name.
///
/// # Errors
///
/// Returns [`ConfigError`] if the name is not one a list can have, is a built-in list's, or the
/// file cannot be written. An old file is then left whole.
pub fn save(config_dir: &Path, name: &str, csv: &str) -> Result<(), ConfigError> {
    let name = PresetName::new(name)?;
    refuse_built_in(&name)?;
    let folder = folder(config_dir);
    let path = name.file_with_extension(&folder, "csv")?;
    std::fs::create_dir_all(&folder)?;
    replace(&path, csv)
}

/// Delete the user's list called `name`. One that is not there is not an error.
///
/// # Errors
///
/// Returns [`ConfigError`] if the name is not one a list can have, is a built-in list's, or the
/// file cannot be deleted.
pub fn delete(config_dir: &Path, name: &str) -> Result<(), ConfigError> {
    let name = PresetName::new(name)?;
    refuse_built_in(&name)?;
    let path = name.file_with_extension(&folder(config_dir), "csv")?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests;
