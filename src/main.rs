mod gui;
mod listen;
mod logging;
mod measure;
mod probe;
mod saver;
mod spectrum_view;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Parser;

/// Software-defined radio receiver.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// Directory holding config.toml, bookmarks, presets and band plans.
    /// Overrides RUSTYSDR_CONFIG_DIR and the platform default.
    #[arg(long, value_name = "PATH")]
    config_dir: Option<PathBuf>,
    /// Log level for the log file and the terminal, for example `debug` or `info,engine=debug`.
    /// Overrides RUST_LOG. The default is info for the file and warn for the terminal.
    #[arg(long, value_name = "LEVEL")]
    log_level: Option<String>,
    /// Read from the radio for this many seconds, report the sample rate and exit.
    #[arg(long, value_name = "SECONDS")]
    probe_radio: Option<u64>,
    /// Load the config, then exit without opening the window.
    #[arg(long)]
    no_window: bool,
    /// The station the window starts on, in MHz. The default is 100.0.
    #[arg(long, value_name = "MHZ", conflicts_with = "listen")]
    tune: Option<f64>,
    /// Start the radio, measure how the machine copes for this many seconds, print it and exit.
    #[arg(
        long,
        value_name = "SECONDS",
        value_parser = clap::value_parser!(u64).range(1..=3600),
        conflicts_with_all = ["listen", "probe_radio", "no_window"]
    )]
    measure: Option<u64>,
    #[command(flatten)]
    listen: listen::ListenArgs,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let dir = settings::config_dir(cli.config_dir.as_deref());
    // Keep this alive to the end: dropping it flushes the log file.
    let logging = match logging::Logging::init(&dir.join("logs"), cli.log_level.as_deref()) {
        Ok(logging) => logging,
        Err(error) => {
            eprintln!("{}", logging::render_fatal(&error));
            return ExitCode::FAILURE;
        },
    };
    let session = logging.session_span();
    let _entered = session.enter();
    // On Unix, `SIGUSR1` flips the log level while the program runs. Windows has no such
    // signal; the window's switch does it on every system.
    #[cfg(unix)]
    if let Err(error) = logging.spawn_signal_toggle(&session) {
        tracing::warn!(
            event = "log_signal_unavailable",
            error = %format!("{error:#}"),
            "the log level cannot be changed with a signal",
        );
    }
    match run(&cli, &dir, logging.toggle()) {
        Ok(()) => {
            tracing::info!(event = "shutdown", "finished");
            ExitCode::SUCCESS
        },
        Err(error) => {
            logging::report_fatal(&error);
            eprintln!("{}", logging::render_fatal(&error));
            ExitCode::FAILURE
        },
    }
}

fn run(cli: &Cli, dir: &std::path::Path, verbose: logging::Toggle) -> Result<()> {
    let loaded = settings::load_or_create(dir)
        .with_context(|| format!("loading the config in {}", dir.display()))?;
    for warning in &loaded.warnings {
        tracing::warn!(
            event = "config_value_ignored",
            key = %warning.key,
            value = %warning.value,
            reason = %warning.reason,
            "{warning}",
        );
    }
    let config = loaded.config;
    tracing::info!(
        event = "startup",
        version = env!("CARGO_PKG_VERSION"),
        config_dir = %dir.display(),
        "config loaded"
    );
    if let Some(seconds) = cli.probe_radio {
        probe::run(seconds)?;
    }
    if cli.listen.listen.is_some() {
        listen::run(&cli.listen, &config)?;
    } else if cli.probe_radio.is_none() && !cli.no_window {
        gui::run(&config, dir, cli.tune, verbose, cli.measure)?;
    }
    Ok(())
}
