use super::*;

fn read_log(dir: &Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(dir).expect("read the log folder") {
        let path = entry.expect("entry").path();
        text += &std::fs::read_to_string(path).expect("read a log file");
    }
    text
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rustysdr-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn trace_id_is_32_hex_digits_and_differs_between_runs() {
    let a = new_trace_id();
    let b = new_trace_id();
    assert_eq!(a.len(), 32);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
}

#[test]
fn every_line_in_the_session_carries_the_trace_id() {
    let dir = temp_dir("logging_trace_id");
    let built = build(&dir, None).expect("build");
    let trace_id = built.logging.inner.trace_id.clone();
    tracing::subscriber::with_default(built.subscriber, || {
        let span = built.logging.session_span();
        let _entered = span.enter();
        tracing::info!(event = "first", "one");
        tracing::warn!(event = "second", "two");
    });
    drop(built.logging);
    let text = read_log(&dir);
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 2, "log was: {text}");
    for line in lines {
        let json: serde_json::Value = serde_json::from_str(line).expect("each line is JSON");
        assert_eq!(json["span"]["trace_id"], trace_id.as_str(), "line: {line}");
        assert!(json["event"].is_string(), "line: {line}");
        assert!(json["level"].is_string(), "line: {line}");
    }
}

#[test]
fn changing_the_level_changes_what_is_written() {
    let dir = temp_dir("logging_verbose");
    let built = build(&dir, None).expect("build");
    let debug_is_compiled_in = STATIC_MAX_LEVEL >= tracing::Level::DEBUG;
    tracing::subscriber::with_default(built.subscriber, || {
        tracing::debug!(event = "before", "hidden");
        built.logging.inner.set_verbose(true).expect("verbose on");
        tracing::debug!(event = "during", "shown");
        built.logging.inner.set_verbose(false).expect("verbose off");
        tracing::debug!(event = "after", "hidden again");
    });
    drop(built.logging);
    let text = read_log(&dir);
    assert!(!text.contains("\"before\""), "log was: {text}");
    assert!(!text.contains("\"after\""), "log was: {text}");
    assert_eq!(
        text.contains("\"during\""),
        debug_is_compiled_in,
        "log was: {text}"
    );
    assert_eq!(text.matches("log_verbosity_changed").count(), 2);
}

#[cfg(unix)]
#[test]
fn sigusr1_flips_verbose_logging() {
    use std::time::{Duration, Instant};

    let dir = temp_dir("logging_signal");
    let built = build(&dir, None).expect("build");
    let inner = Arc::clone(&built.logging.inner);
    tracing::subscriber::with_default(built.subscriber, || {
        let span = built.logging.session_span();
        built
            .logging
            .spawn_signal_toggle(&span)
            .expect("start the signal thread");
        signal_hook::low_level::raise(signal_hook::consts::SIGUSR1).expect("raise");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !inner.verbose.load(Ordering::Relaxed) {
            assert!(Instant::now() < deadline, "the signal was not handled");
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

#[test]
fn an_unwritable_folder_leaves_the_terminal_only() {
    let dir = temp_dir("logging_blocked");
    std::fs::create_dir_all(&dir).expect("create");
    let blocker = dir.join("file");
    std::fs::write(&blocker, "").expect("write");
    // A file where the folder should be.
    let built = build(&blocker.join("logs"), None).expect("build still works");
    assert!(built.file_error.is_some());
    assert!(built.logging.inner.set_verbose(true).is_err());
}

#[test]
fn a_bad_level_is_an_error() {
    let dir = temp_dir("logging_bad_level");
    assert!(build(&dir, Some("info,=")).is_err());
}

#[test]
fn verbose_never_shows_less_than_the_starting_level() {
    for (baseline, verbose) in [
        ("info", "debug"),
        ("warn,engine=info", "debug"),
        ("trace", "trace"),
        ("TRACE,engine=warn", "trace"),
        ("info,engine=trace", "debug,engine=trace"),
        ("engine=5, ui=debug", "debug,engine=5"),
        ("engine", "debug,engine"),
    ] {
        assert_eq!(verbose_directive(baseline), verbose, "from {baseline}");
        assert!(EnvFilter::try_new(verbose).is_ok(), "{verbose}");
    }
}
