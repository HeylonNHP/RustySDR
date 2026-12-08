/// Current config version.
pub const CURRENT_VERSION: u32 = 1;

/// The version of a file that does not say which version it is: it was written before
/// `[meta] version` existed, so it is the first.
pub const UNVERSIONED: u32 = 1;

/// Run the migration chain for a config.
///
/// Each migration: `v(n-1) -> v(n)`. Format: function that mutates the config.
///
/// Add new migrations here as the config schema evolves:
///   2 => migrate_v1_to_v2(config),
///   3 => migrate_v2_to_v3(config),
///   ...
/// A config from a newer version is left alone, including its version number.
pub fn migrate(config: &mut super::Config) {
    if config.meta.version >= CURRENT_VERSION {
        return;
    }
    let mut v = config.meta.version;
    while v < CURRENT_VERSION {
        v += 1;
        // Future migrations are added here, one per version.
        if v == 2 {
            migrate_v1_to_v2(config);
        }
    }
    config.meta.version = CURRENT_VERSION;
}

/// v1 -> v2: example migration (no-op for now; placeholder for when we change keys).
fn migrate_v1_to_v2(_config: &mut super::Config) {
    // Example: rename a key, set a new default, etc.
    // No-op for now.
}
