/// Current config version.
pub const CURRENT_VERSION: u32 = 1;

/// Run the migration chain for a config.
///
/// Each migration: `v(n-1) -> v(n)`. Format: function that mutates the config.
///
/// Add new migrations here as the config schema evolves:
///   2 => migrate_v1_to_v2(config),
///   3 => migrate_v2_to_v3(config),
///   ...
pub fn migrate(config: &mut crate::Config) {
    let mut v = config.meta.version;
    while v < CURRENT_VERSION {
        v += 1;
        match v {
            2 => migrate_v1_to_v2(config),
            _ => {} // future migrations go here
        }
    }
    config.meta.version = CURRENT_VERSION;
}

/// v1 -> v2: example migration (no-op for now; placeholder for when we change keys).
fn migrate_v1_to_v2(config: &mut crate::Config) {
    // Example: rename a key, set a new default, etc.
    // No-op for now.
}
