mod probe;

use std::path::PathBuf;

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
    /// Read from the radio for this many seconds, report the sample rate and exit.
    #[arg(long, value_name = "SECONDS")]
    probe_radio: Option<u64>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    // Logs go to stderr. The structured file logging in LOGGING_PLAN.md comes later.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();

    let dir = settings::config_dir(cli.config_dir.as_deref());
    settings::load_or_create(&dir)
        .with_context(|| format!("loading the config in {}", dir.display()))?;
    tracing::info!(
        event = "startup",
        version = env!("CARGO_PKG_VERSION"),
        config_dir = %dir.display(),
        "config loaded"
    );
    if let Some(seconds) = cli.probe_radio {
        probe::run(seconds)?;
    }
    Ok(())
}
