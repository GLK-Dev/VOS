//! Settings loaded from `ledger.toml`, overridden by `LEDGER_*` environment
//! variables.

use std::path::PathBuf;

pub struct Settings {
    pub port: u16,
    pub data_dir: PathBuf,
    pub token_ttl_secs: u64,
    pub compaction_threshold: usize,
}

impl Settings {
    /// Load defaults, then apply environment variable overrides.
    pub fn load() -> Self {
        let mut settings = Self {
            port: 8080,
            data_dir: PathBuf::from("data"),
            token_ttl_secs: 3600,
            compaction_threshold: 8,
        };
        if let Ok(port) = std::env::var("LEDGER_PORT") {
            settings.port = port.parse().unwrap_or(settings.port);
        }
        if let Ok(dir) = std::env::var("LEDGER_DATA_DIR") {
            settings.data_dir = PathBuf::from(dir);
        }
        settings
    }
}
