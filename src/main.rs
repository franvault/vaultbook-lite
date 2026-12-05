#![forbid(unsafe_code)]

use clap::Parser;
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use vaultbook_lite::allowlist::SafeHttpClient;
use vaultbook_lite::config::{AppConfig, CliArgs};
use vaultbook_lite::feed::{
    discover_top_markets, fetch_rest_snapshot, run_ws_loop, DiscoveredMarket, FeedEvent,
};
use vaultbook_lite::metrics::FeedMetrics;
use vaultbook_lite::orderbook::{OrderBook, Side};
use vaultbook_lite::storage::AuditStore;
use vaultbook_lite::tui::{render_ui, TuiState};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("vaultbook error: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let cli = CliArgs::parse();
    let cfg = AppConfig::load(cli)?;

    let http = SafeHttpClient::new()?;
    let mut store = AuditStore::open(&cfg.db_path)?;
    store.insert_connection_event("STARTUP", "VaultBook Lite initialized (read-only / shadow)")?;

    // Resolve target markets (explicit token IDs or auto-discovered top active markets)
    let markets: Vec<DiscoveredMarket> = if cfg.token_ids.is_empty() {
        discover_top_markets(&http, cfg.top_markets).await?
    } else {
        cfg.token_ids
            .iter()
            .enumerate()
            .map(|(i, id)| DiscoveredMarket {
                asset_id: id.clone(),
                question: format!("Token #{}", i + 1),
                volume_24h: 0.0,
            })
            .collect()
    };

    let mut books: Vec<OrderBook> = markets
        .iter()
        .map(|m| OrderBook::new(m.asset_id.clone(), m.question.clone()))
        .collect();
    let mut metrics = FeedMetrics::new(512);

    // Fetch initial REST snapshots before starting WS stream
    for (idx, m) in markets.iter().enumerate() {
        match fetch_rest_snapshot(&http, &m.asset_id).await {
            Ok(ev) => apply_feed_event(&mut books, &mut metrics, &mut store, ev),
            Err(e) => {
                let _ = store.insert_connection_event(
                    "REST_SNAPSHOT_WARN",
                    &format!("market[{idx}] snapshot error: {e}"),
                );
            }
        }
    }

    let asset_ids: Vec<String> = markets.iter().map(|m| m.asset_id.clone()).collect();
    let (tx, rx) = mpsc::channel::<FeedEvent>(1024);
    let ws_handle = tokio::spawn(run_ws_loop(asset_ids, tx));

    let res = if let Some(secs) = cfg.headless_seconds {
        run_headless(&cfg, &mut books, &mut metrics, &mut store, rx, secs).await
    } else {
        run_tui(&cfg, &mut books, &mut metrics, &mut store, rx).await
    };

    ws_handle.abort();
    let _ = store.insert_connection_event("SHUTDOWN", "VaultBook Lite stopped cleanly");
    res
}

fn apply_feed_event(
    books: &mut [OrderBook],
    metrics: &mut FeedMetrics,
    store: &mut AuditStore,
    event: FeedEvent,
) {
    match event {
        FeedEvent::Connected => {
            metrics.record_connected();
            let _ = store.insert_connection_event("WS_CONNECTED", "Polymarket CLOB V2 market feed");
        }
        FeedEvent::Disconnected(reason) => {
            metrics.record_reconnect();
            let _ = store.insert_connection_event("WS_DISCONNECTED", &reason);
        }
        FeedEvent::Pong { rtt_ms } => {
            metrics.record_pong(rtt_ms);
        }
        FeedEvent::BookSnapshot {
            asset_id,
            bids,
            asks,
            timestamp_ms,
            latency_ms,
            tick_size,
            last_trade_price,
        } => {
            metrics.record_message(latency_ms);
            if let Some(book) = books.iter_mut().find(|b| b.asset_id == asset_id) {
                book.apply_snapshot(&bids, &asks, timestamp_ms);
                if let Some(ts) = tick_size {
                    book.tick_size = ts;
                }
                if let Some(ltp) = last_trade_price {
                    book.last_trade_price = Some(ltp);
                }
            }
        }
        FeedEvent::PriceDelta {
            asset_id,
            side,
            price,
            size,
            timestamp_ms,
            latency_ms,
        } => {
            metrics.record_message(latency_ms);
            if let Some(book) = books.iter_mut().find(|b| b.asset_id == asset_id) {
                book.apply_level_delta(side, price, size, timestamp_ms);
            }
        }
        FeedEvent::LastTrade {
            asset_id,
            price,
            latency_ms,
        } => {
            metrics.record_message(latency_ms);
            if let Some(book) = books.iter_mut().find(|b| b.asset_id == asset_id) {
                book.last_trade_price = Some(price);
            }
        }
        FeedEvent::TickSizeChange {
            asset_id,
            new_tick_size,
        } => {
            metrics.record_message(None);
            if let Some(book) = books.iter_mut().find(|b| b.asset_id == asset_id) {
                book.tick_size = new_tick_size;
            }
        }
    }
}

fn persist_audit_snapshots(
    books: &[OrderBook],
    metrics: &FeedMetrics,
    store: &mut AuditStore,
    shadow_notional: f64,
) {
    let summary = metrics.latency_summary();
    for book in books {
        let _ = store.insert_latency_snapshot(
            &book.asset_id,
            metrics.total_messages,
            &summary,
            book.best_bid().map(|l| l.price),
            book.best_ask().map(|l| l.price),
            book.spread_bps(),
            metrics.reconnect_count,
            metrics.feed_gap_count,
        );
        let buy_sim = book.simulate_shadow(Side::Buy, shadow_notional);
        let sell_sim = book.simulate_shadow(Side::Sell, shadow_notional);
        let _ = store.insert_shadow_simulation(&book.asset_id, &buy_sim);
        let _ = store.insert_shadow_simulation(&book.asset_id, &sell_sim);
    }
}

async fn run_headless(
    cfg: &AppConfig,
    books: &mut [OrderBook],
    metrics: &mut FeedMetrics,
    store: &mut AuditStore,
    mut rx: mpsc::Receiver<FeedEvent>,
    duration_secs: u64,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(duration_secs.max(1));
    let mut last_snap = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(200));

    println!("=== VAULTBOOK LITE v0.1.0 (HEADLESS LIVE TELEMETRY) ===");
    println!(
        "Mode: READ-ONLY / SHADOW | Markets: {} | Shadow Notional: ${:.2} | Duration: {}s",
        books.len(),
        cfg.shadow_notional_usd,
        duration_secs
    );

    while Instant::now() < deadline {
        tokio::select! {
            Some(ev) = rx.recv() => {
                apply_feed_event(books, metrics, store, ev);
            }
            _ = tick.tick() => {
                if metrics.check_gap(cfg.gap_threshold_secs) {
                    let _ = store.insert_connection_event("FEED_GAP", "Silence threshold exceeded");
                }
                if last_snap.elapsed().as_secs() >= cfg.snapshot_interval_secs {
                    persist_audit_snapshots(books, metrics, store, cfg.shadow_notional_usd);
                    last_snap = Instant::now();
                }
            }
        }
    }

    // Final snapshot flush
    persist_audit_snapshots(books, metrics, store, cfg.shadow_notional_usd);
    let lat = metrics.latency_summary();

    println!("\n--- LIVE FEED SUMMARY ---");
    println!(
        "Connected: {} | Total Msgs: {} ({:.2}/s) | Reconnects: {} | Gaps: {} | Pongs: {}",
        metrics.connected,
        metrics.total_messages,
        metrics.messages_per_sec(),
        metrics.reconnect_count,
        metrics.feed_gap_count,
        metrics.pong_count
    );
    println!(
        "Latency ms (n={}): p50={:.2} | p95={:.2} | p99={:.2} | min={:.2} | max={:.2}",
        lat.sample_count, lat.p50_ms, lat.p95_ms, lat.p99_ms, lat.min_ms, lat.max_ms
    );
    println!(
        "SQLite Audit DB: {} ({} rows written)",
        cfg.db_path.display(),
        store.rows_written
    );

    for (i, book) in books.iter().enumerate() {
        let bid_s = book
            .best_bid()
            .map(|l| format!("{:.4} x {:.1}", l.price, l.size))
            .unwrap_or_else(|| "none".to_string());
        let ask_s = book
            .best_ask()
            .map(|l| format!("{:.4} x {:.1}", l.price, l.size))
            .unwrap_or_else(|| "none".to_string());
        let spread_s = book
            .spread_bps()
            .map(|b| format!("{b:.1} bps"))
            .unwrap_or_else(|| "n/a".to_string());
        let buy_sim = book.simulate_shadow(Side::Buy, cfg.shadow_notional_usd);
        let sell_sim = book.simulate_shadow(Side::Sell, cfg.shadow_notional_usd);

        println!("\n[Market {}] {}", i + 1, book.market_question);
        println!("  Asset ID : {}", book.asset_id);
        println!(
            "  Book     : Best Bid [{}] | Best Ask [{}] | Spread [{}] | Levels {}/{} | Updates {}",
            bid_s,
            ask_s,
            spread_s,
            book.bid_levels_count(),
            book.ask_levels_count(),
            book.update_count
        );
        println!(
            "  Shadow BUY  ${:.0}: VWAP={:?} | Slippage={:?} bps | Levels={} | FullFill={}",
            cfg.shadow_notional_usd,
            buy_sim.vwap_price.map(|v| format!("{v:.4}")),
            buy_sim.slippage_bps.map(|v| format!("{v:+.2}")),
            buy_sim.levels_consumed,
            buy_sim.fully_filled
        );
        println!(
            "  Shadow SELL ${:.0}: VWAP={:?} | Slippage={:?} bps | Levels={} | FullFill={}",
            cfg.shadow_notional_usd,
            sell_sim.vwap_price.map(|v| format!("{v:.4}")),
            sell_sim.slippage_bps.map(|v| format!("{v:+.2}")),
            sell_sim.levels_consumed,
            sell_sim.fully_filled
        );
    }

    Ok(())
}

async fn run_tui(
    cfg: &AppConfig,
    books: &mut [OrderBook],
    metrics: &mut FeedMetrics,
    store: &mut AuditStore,
    mut rx: mpsc::Receiver<FeedEvent>,
) -> Result<(), String> {
    enable_raw_mode().map_err(|e| format!("terminal raw mode error: {e}"))?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)
        .map_err(|e| format!("enter alternate screen error: {e}"))?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).map_err(|e| format!("terminal init error: {e}"))?;

    let mut selected_idx = 0usize;
    let mut last_snap = Instant::now();
    let mut status_banner = "Streaming live Polymarket CLOB V2 (read-only)".to_string();
    let db_display = cfg.db_path.display().to_string();

    let loop_result: Result<(), String> = loop {
        // Drain all queued feed events without blocking UI
        while let Ok(ev) = rx.try_recv() {
            apply_feed_event(books, metrics, store, ev);
        }

        if metrics.check_gap(cfg.gap_threshold_secs) {
            let _ = store.insert_connection_event("FEED_GAP", "Silence threshold exceeded");
            status_banner = "ALERT: Feed gap detected (silence threshold exceeded)".to_string();
        }

        if last_snap.elapsed().as_secs() >= cfg.snapshot_interval_secs {
            persist_audit_snapshots(books, metrics, store, cfg.shadow_notional_usd);
            last_snap = Instant::now();
        }

        let state = TuiState {
            books,
            selected_idx,
            metrics,
            shadow_notional_usd: cfg.shadow_notional_usd,
            sqlite_rows: store.rows_written,
            db_path_display: &db_display,
            status_banner: &status_banner,
        };

        if let Err(e) = terminal.draw(|f| render_ui(f, &state)) {
            break Err(format!("TUI draw error: {e}"));
        }

        // Poll keyboard events (50ms frame cadence)
        if event::poll(Duration::from_millis(50)).unwrap_or(false) {
            if let Ok(Event::Key(key)) = event::read() {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => break Ok(()),
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        break Ok(())
                    }
                    KeyCode::Tab | KeyCode::Right => {
                        if !books.is_empty() {
                            selected_idx = (selected_idx + 1) % books.len();
                        }
                    }
                    KeyCode::Left => {
                        if !books.is_empty() {
                            selected_idx = (selected_idx + books.len() - 1) % books.len();
                        }
                    }
                    KeyCode::Char('s') => {
                        persist_audit_snapshots(books, metrics, store, cfg.shadow_notional_usd);
                        status_banner = format!(
                            "Manual shadow snapshot persisted ({} total rows)",
                            store.rows_written
                        );
                    }
                    KeyCode::Char(c) if ('1'..='9').contains(&c) => {
                        let idx = (c as usize) - ('1' as usize);
                        if idx < books.len() {
                            selected_idx = idx;
                        }
                    }
                    _ => {}
                }
            }
        }
    };

    // Always restore terminal state cleanly
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();

    loop_result
}
