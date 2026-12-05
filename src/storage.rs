use crate::hygiene::sanitize_diagnostic;
use crate::metrics::LatencySummary;
use crate::orderbook::ShadowSimulation;
use chrono::Utc;
use rusqlite::{params, Connection};
use std::path::Path;

pub struct AuditStore {
    conn: Connection,
    pub rows_written: u64,
}

impl AuditStore {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("SQLite open error: {e}"))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| format!("SQLite memory error: {e}"))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;

             CREATE TABLE IF NOT EXISTS latency_snapshots (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts_utc TEXT NOT NULL,
                 asset_id TEXT NOT NULL,
                 total_messages INTEGER NOT NULL,
                 sample_count INTEGER NOT NULL,
                 p50_ms REAL NOT NULL,
                 p95_ms REAL NOT NULL,
                 p99_ms REAL NOT NULL,
                 best_bid REAL,
                 best_ask REAL,
                 spread_bps REAL,
                 reconnect_count INTEGER NOT NULL,
                 feed_gap_count INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS connection_events (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts_utc TEXT NOT NULL,
                 event_type TEXT NOT NULL,
                 detail TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS shadow_simulations (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts_utc TEXT NOT NULL,
                 asset_id TEXT NOT NULL,
                 side TEXT NOT NULL,
                 requested_usd REAL NOT NULL,
                 filled_usd REAL NOT NULL,
                 filled_shares REAL NOT NULL,
                 vwap_price REAL,
                 mid_price REAL,
                 slippage_bps REAL,
                 levels_consumed INTEGER NOT NULL,
                 fully_filled INTEGER NOT NULL
             );",
        )
        .map_err(|e| format!("SQLite schema init error: {e}"))?;

        Ok(Self {
            conn,
            rows_written: 0,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_latency_snapshot(
        &mut self,
        asset_id: &str,
        total_messages: u64,
        summary: &LatencySummary,
        best_bid: Option<f64>,
        best_ask: Option<f64>,
        spread_bps: Option<f64>,
        reconnect_count: u64,
        feed_gap_count: u64,
    ) -> Result<(), String> {
        let ts = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO latency_snapshots (
                    ts_utc, asset_id, total_messages, sample_count,
                    p50_ms, p95_ms, p99_ms, best_bid, best_ask, spread_bps,
                    reconnect_count, feed_gap_count
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    ts,
                    sanitize_diagnostic(asset_id),
                    total_messages as i64,
                    summary.sample_count as i64,
                    summary.p50_ms,
                    summary.p95_ms,
                    summary.p99_ms,
                    best_bid,
                    best_ask,
                    spread_bps,
                    reconnect_count as i64,
                    feed_gap_count as i64,
                ],
            )
            .map_err(|e| format!("SQLite insert latency_snapshots error: {e}"))?;
        self.rows_written += 1;
        Ok(())
    }

    pub fn insert_connection_event(
        &mut self,
        event_type: &str,
        detail: &str,
    ) -> Result<(), String> {
        let ts = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO connection_events (ts_utc, event_type, detail) VALUES (?1, ?2, ?3)",
                params![
                    ts,
                    sanitize_diagnostic(event_type),
                    sanitize_diagnostic(detail),
                ],
            )
            .map_err(|e| format!("SQLite insert connection_events error: {e}"))?;
        self.rows_written += 1;
        Ok(())
    }

    pub fn insert_shadow_simulation(
        &mut self,
        asset_id: &str,
        sim: &ShadowSimulation,
    ) -> Result<(), String> {
        let ts = Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO shadow_simulations (
                    ts_utc, asset_id, side, requested_usd, filled_usd,
                    filled_shares, vwap_price, mid_price, slippage_bps,
                    levels_consumed, fully_filled
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    ts,
                    sanitize_diagnostic(asset_id),
                    sim.side.as_str(),
                    sim.requested_notional_usd,
                    sim.filled_notional_usd,
                    sim.filled_shares,
                    sim.vwap_price,
                    sim.mid_price,
                    sim.slippage_bps,
                    sim.levels_consumed as i64,
                    if sim.fully_filled { 1 } else { 0 },
                ],
            )
            .map_err(|e| format!("SQLite insert shadow_simulations error: {e}"))?;
        self.rows_written += 1;
        Ok(())
    }

    pub fn count_rows(&self, table: &str) -> Result<i64, String> {
        let sql = match table {
            "latency_snapshots" => "SELECT COUNT(*) FROM latency_snapshots",
            "connection_events" => "SELECT COUNT(*) FROM connection_events",
            "shadow_simulations" => "SELECT COUNT(*) FROM shadow_simulations",
            _ => return Err(format!("unknown audit table: {table}")),
        };
        self.conn
            .query_row(sql, [], |row| row.get(0))
            .map_err(|e| format!("SQLite count error: {e}"))
    }
}
