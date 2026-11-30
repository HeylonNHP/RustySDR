use std::path::PathBuf;

use clap::Parser;
use rustysdr::config;

/// Software-defined radio receiver.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// Directory holding config.toml, bookmarks, presets and band plans.
    /// Overrides RUSTYSDR_CONFIG_DIR and the platform default.
    #[arg(long, value_name = "PATH")]
    config_dir: Option<PathBuf>,
}

fn main() -> Result<(), config::ConfigError> {
    let cli = Cli::parse();
    let dir = config::config_dir(cli.config_dir.as_deref());
    config::load_or_create(&dir)?;
    println!("Config loaded from {}", dir.display());
    Ok(())
}
