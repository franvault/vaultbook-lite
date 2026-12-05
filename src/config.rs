use clap::Parser;
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

/// VaultBook Lite — Pure-Rust, zero-npm, read-only Polymarket CLOB V2 watcher & shadow simulator.
/// Never reads private keys, API keys, or .env files.
#[derive(Parser, Debug, Clone)]
#[command(name = "vaultbook", version, about)]
pub struct CliArgs {
    /// Optional TOML configuration file path.
    #[arg(short, long)]
    pub config: Option<PathBuf>,

    /// Explicit Polymarket CLOB token ID(s) to subscribe to. Repeatable.
    #[arg(short = 't', long = "token-id")]
    pub token_ids: Vec<String>,

    /// Number of highest-volume active markets to auto-discover if --token-id is omitted.
    #[arg(long, default_value_t = 3)]
    pub top_markets: usize,

    /// Path to local SQLite audit database.
    #[arg(long, default_value = "vaultbook_audit.sqlite")]
    pub db: PathBuf,

    /// Simulated USDC notional for deterministic shadow/dry-run execution.
    #[arg(long, default_value_t = 250.0)]
    pub shadow_size: f64,

    /// Silence threshold in seconds before flagging a feed gap.
    #[arg(long, default_value_t = 15)]
    pub gap_threshold_secs: u64,

    /// Interval in seconds between SQLite audit snapshot writes.
    #[arg(long, default_value_t = 10)]
    pub snapshot_interval_secs: u64,

    /// Run headless (no interactive TUI) for N seconds against the live feed and print telemetry report.
    #[arg(long)]
    pub headless_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, Default)]
struct FileConfig {
    token_ids: Option<Vec<String>>,
    top_markets: Option<usize>,
    db_path: Option<PathBuf>,
    shadow_notional_usd: Option<f64>,
    gap_threshold_secs: Option<u64>,
    snapshot_interval_secs: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub token_ids: Vec<String>,
    pub top_markets: usize,
    pub db_path: PathBuf,
    pub shadow_notional_usd: f64,
    pub gap_threshold_secs: u64,
    pub snapshot_interval_secs: u64,
    pub headless_seconds: Option<u64>,
}

impl AppConfig {
    /// Builds runtime config strictly from CLI args and optional explicit TOML file.
    /// Intentionally never inspects process environment variables or `.env` files.
    pub fn load(cli: CliArgs) -> Result<Self, String> {
        let file_cfg = if let Some(ref path) = cli.config {
            let raw = fs::read_to_string(path)
                .map_err(|e| format!("failed to read config {}: {e}", path.display()))?;
            toml::from_str::<FileConfig>(&raw)
                .map_err(|e| format!("invalid TOML in {}: {e}", path.display()))?
        } else {
            FileConfig::default()
        };

        let token_ids = if !cli.token_ids.is_empty() {
            cli.token_ids
        } else {
            file_cfg.token_ids.unwrap_or_default()
        };

        let top_markets = if cli.top_markets != 3 {
            cli.top_markets
        } else {
            file_cfg.top_markets.unwrap_or(cli.top_markets)
        }
        .clamp(1, 10);

        let db_path = if cli.db != PathBuf::from("vaultbook_audit.sqlite") {
            cli.db
        } else {
            file_cfg.db_path.unwrap_or(cli.db)
        };

        let shadow_notional_usd = if (cli.shadow_size - 250.0).abs() > f64::EPSILON {
            cli.shadow_size
        } else {
            file_cfg.shadow_notional_usd.unwrap_or(cli.shadow_size)
        }
        .max(1.0);

        let gap_threshold_secs = if cli.gap_threshold_secs != 15 {
            cli.gap_threshold_secs
        } else {
            file_cfg
                .gap_threshold_secs
                .unwrap_or(cli.gap_threshold_secs)
        }
        .max(3);

        let snapshot_interval_secs = if cli.snapshot_interval_secs != 10 {
            cli.snapshot_interval_secs
        } else {
            file_cfg
                .snapshot_interval_secs
                .unwrap_or(cli.snapshot_interval_secs)
        }
        .max(1);

        Ok(Self {
            token_ids,
            top_markets,
            db_path,
            shadow_notional_usd,
            gap_threshold_secs,
            snapshot_interval_secs,
            headless_seconds: cli.headless_seconds,
        })
    }
}
