//! Tests that run the program itself.

use std::path::Path;

/// Run the program and check it reads the directory named on the command line.
#[test]
fn config_dir_option_is_used() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli_override");
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("chosen");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_RustySDR"))
        .arg("--config-dir")
        .arg(&dir)
        // The option must win over the environment variable.
        .env("RUSTYSDR_CONFIG_DIR", root.join("from_env"))
        .output()
        .expect("run the program");
    assert!(out.status.success(), "program failed: {out:?}");
    assert!(dir.join("config.toml").exists());
    assert!(!root.join("from_env").exists());
}
