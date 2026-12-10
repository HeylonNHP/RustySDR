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
        .arg("--no-window")
        // The option must win over the environment variable.
        .env("RUSTYSDR_CONFIG_DIR", root.join("from_env"))
        .output()
        .expect("run the program");
    assert!(out.status.success(), "program failed: {out:?}");
    assert!(dir.join("config.toml").exists());
    assert!(!root.join("from_env").exists());
}

/// Run the program and check it writes NDJSON with the session's `trace_id` on every line.
#[test]
fn log_file_has_a_trace_id_on_every_line() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli_logging");
    let _ = std::fs::remove_dir_all(&root);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_RustySDR"))
        .arg("--config-dir")
        .arg(&root)
        .arg("--no-window")
        .env_remove("RUST_LOG")
        .output()
        .expect("run the program");
    assert!(out.status.success(), "program failed: {out:?}");
    // The terminal stays quiet at the default level.
    assert!(out.stderr.is_empty(), "stderr was: {out:?}");

    let files: Vec<_> = std::fs::read_dir(root.join("logs"))
        .expect("the logs folder exists")
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(files.len(), 1, "files: {files:?}");
    let text = std::fs::read_to_string(&files[0]).expect("read the log");
    let mut trace_ids = std::collections::HashSet::new();
    for line in text.lines() {
        let json: serde_json::Value = serde_json::from_str(line).expect("each line is JSON");
        let id = json["span"]["trace_id"]
            .as_str()
            .expect("trace_id on the line");
        trace_ids.insert(id.to_owned());
    }
    assert!(text.contains("\"startup\""), "log was: {text}");
    assert_eq!(trace_ids.len(), 1, "one session, one trace_id");
}

/// A level that does not parse stops the program with a message, not a panic.
#[test]
fn a_bad_log_level_is_reported() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_RustySDR"))
        .args(["--log-level", "info,="])
        .output()
        .expect("run the program");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("log level"));
}

/// Run the program with some options, in a throwaway config directory. Only for options that
/// stop it before it would open a window.
fn refused(name: &str, args: &[&str]) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_RustySDR"))
        .arg("--config-dir")
        .arg(&dir)
        .args(args)
        .output()
        .expect("run the program");
    assert!(!out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn window_options_need_a_window() {
    for option in ["--start", "--scan", "--record", "--synthetic"] {
        let stderr = refused("cli_no_window", &["--no-window", option]);
        assert!(stderr.contains("cannot be used with"), "{option}: {stderr}");
    }
}

#[test]
fn a_bad_value_is_refused_before_the_window_opens() {
    let stderr = refused("cli_bad_volume", &["--record", "--volume", "2"]);
    assert!(stderr.contains("volume 2"), "{stderr}");
    let stderr = refused("cli_bad_frequency", &["--tune", "-5"]);
    assert!(stderr.contains("not a frequency"), "{stderr}");
    let stderr = refused("cli_bad_squelch", &["--squelch", "-500"]);
    assert!(stderr.contains("squelch"), "{stderr}");
}
