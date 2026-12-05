use crate::allowlist::{ALLOWED_HTTPS_HOSTS, ALLOWED_WSS_HOSTS};
use crate::metrics::FeedMetrics;
use crate::orderbook::{OrderBook, Side};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, Tabs};
use ratatui::Frame;

pub struct TuiState<'a> {
    pub books: &'a [OrderBook],
    pub selected_idx: usize,
    pub metrics: &'a FeedMetrics,
    pub shadow_notional_usd: f64,
    pub sqlite_rows: u64,
    pub db_path_display: &'a str,
    pub status_banner: &'a str,
}

pub fn render_ui(frame: &mut Frame, state: &TuiState<'_>) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Length(3), // Market Tabs
            Constraint::Min(14),   // Main body
            Constraint::Length(3), // Footer
        ])
        .split(frame.area());

    render_header(frame, chunks[0], state);
    render_tabs(frame, chunks[1], state);
    render_body(frame, chunks[2], state);
    render_footer(frame, chunks[3], state);
}

fn render_header(frame: &mut Frame, area: Rect, state: &TuiState<'_>) {
    let conn_badge = if state.metrics.connected {
        if state.metrics.in_gap_state {
            Span::styled(
                " [FEED GAP / STALE] ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                " [WS LIVE] ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            )
        }
    } else {
        Span::styled(
            " [RECONNECTING] ",
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(Modifier::BOLD),
        )
    };

    let line = Line::from(vec![
        Span::styled(
            " VAULTBOOK LITE v0.1.0 ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("| "),
        Span::styled(
            "PURE RUST · ZERO-KEY · READ-ONLY · SHADOW MODE ",
            Style::default().fg(Color::Gray),
        ),
        conn_badge,
        Span::raw(" "),
        Span::styled(
            format!(
                "ALLOWLIST: {} HTTPS / {} WSS",
                ALLOWED_HTTPS_HOSTS.len(),
                ALLOWED_WSS_HOSTS.len()
            ),
            Style::default().fg(Color::DarkGray),
        ),
    ]);

    let header = Paragraph::new(line).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" FranVault Security Telemetry — Polymarket CLOB V2 "),
    );
    frame.render_widget(header, area);
}

fn render_tabs(frame: &mut Frame, area: Rect, state: &TuiState<'_>) {
    let titles: Vec<Line> = state
        .books
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let short_q: String = b.market_question.chars().take(38).collect();
            Line::from(format!("[{}] {}", i + 1, short_q))
        })
        .collect();

    let tabs = Tabs::new(titles)
        .select(state.selected_idx)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Active Markets (Tab / 1-9 to switch) "),
        )
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_widget(tabs, area);
}

fn render_body(frame: &mut Frame, area: Rect, state: &TuiState<'_>) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .split(area);

    let Some(book) = state.books.get(state.selected_idx) else {
        return;
    };

    render_orderbook_pane(frame, cols[0], book);

    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(cols[1]);

    render_telemetry_pane(frame, right_rows[0], book, state.metrics);
    render_shadow_pane(
        frame,
        right_rows[1],
        book,
        state.shadow_notional_usd,
        state.sqlite_rows,
    );
}

fn render_orderbook_pane(frame: &mut Frame, area: Rect, book: &OrderBook) {
    let depth = 8usize;
    let mut asks = book.top_asks(depth);
    asks.reverse(); // Display highest ask at top, lowest ask right above spread
    let bids = book.top_bids(depth);

    let max_size = asks
        .iter()
        .chain(bids.iter())
        .map(|l| l.size)
        .fold(1.0_f64, f64::max);

    let mut rows: Vec<Row> = Vec::new();

    for lvl in &asks {
        let notional = lvl.price * lvl.size;
        let bar = ascii_bar(lvl.size, max_size, 10);
        rows.push(Row::new(vec![
            Cell::from("ASK").style(Style::default().fg(Color::Red)),
            Cell::from(format!("{:.4}", lvl.price)).style(Style::default().fg(Color::Red)),
            Cell::from(format!("{:>10.2}", lvl.size)),
            Cell::from(format!("${:>9.2}", notional)),
            Cell::from(bar).style(Style::default().fg(Color::Red)),
        ]));
    }

    let (mid_cell, sp_cell, bps_cell) = match (book.mid_price(), book.spread(), book.spread_bps()) {
        (Some(mid), Some(sp), Some(bps)) => (
            format!("{mid:.4}"),
            format!("SPR {sp:.4}"),
            format!("{bps:.1} bps"),
        ),
        _ => ("---".to_string(), "WAITING".to_string(), "".to_string()),
    };
    let spread_style = Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD);
    rows.push(Row::new(vec![
        Cell::from("MID").style(spread_style),
        Cell::from(mid_cell).style(spread_style),
        Cell::from(sp_cell).style(spread_style),
        Cell::from(bps_cell).style(spread_style),
        Cell::from("----------").style(Style::default().fg(Color::DarkGray)),
    ]));

    for lvl in &bids {
        let notional = lvl.price * lvl.size;
        let bar = ascii_bar(lvl.size, max_size, 10);
        rows.push(Row::new(vec![
            Cell::from("BID").style(Style::default().fg(Color::Green)),
            Cell::from(format!("{:.4}", lvl.price)).style(Style::default().fg(Color::Green)),
            Cell::from(format!("{:>10.2}", lvl.size)),
            Cell::from(format!("${:>9.2}", notional)),
            Cell::from(bar).style(Style::default().fg(Color::Green)),
        ]));
    }

    let header = Row::new(vec!["SIDE", "PRICE", "SHARES", "NOTIONAL", "DEPTH"]).style(
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    );

    let short_id: String = book.asset_id.chars().take(16).collect();
    let title = format!(
        " L2 Orderbook ({}... | {} bids / {} asks | updates: {}) ",
        short_id,
        book.bid_levels_count(),
        book.ask_levels_count(),
        book.update_count
    );

    let table = Table::new(
        rows,
        [
            Constraint::Length(5),
            Constraint::Length(10),
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Min(10),
        ],
    )
    .header(header)
    .block(Block::default().borders(Borders::ALL).title(title));

    frame.render_widget(table, area);
}

fn render_telemetry_pane(frame: &mut Frame, area: Rect, book: &OrderBook, metrics: &FeedMetrics) {
    let lat = metrics.latency_summary();
    let since_last = metrics
        .seconds_since_last_msg()
        .map(|s| format!("{s:.1}s ago"))
        .unwrap_or_else(|| "n/a".to_string());
    let pong_rtt = metrics
        .last_pong_rtt_ms
        .map(|ms| format!("{ms:.1} ms"))
        .unwrap_or_else(|| "pending".to_string());
    let last_trade = book
        .last_trade_price
        .map(|p| format!("{p:.4}"))
        .unwrap_or_else(|| "n/a".to_string());

    let lines = vec![
        Line::from(vec![
            Span::styled("Latency p50/95/99: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("{:.1}/{:.1}/{:.1} ms", lat.p50_ms, lat.p95_ms, lat.p99_ms),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(" (n={})", lat.sample_count)),
        ]),
        Line::from(vec![
            Span::styled("Messages / Rate:   ", Style::default().fg(Color::Gray)),
            Span::raw(format!(
                "{} ({:.1}/s) | last {}",
                metrics.total_messages,
                metrics.messages_per_sec(),
                since_last
            )),
        ]),
        Line::from(vec![
            Span::styled("Health / Drops:    ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!(
                    "reconn={} gaps={} pong={} ({})",
                    metrics.reconnect_count, metrics.feed_gap_count, metrics.pong_count, pong_rtt
                ),
                if metrics.feed_gap_count > 0 || metrics.reconnect_count > 0 {
                    Style::default().fg(Color::Yellow)
                } else {
                    Style::default().fg(Color::Green)
                },
            ),
        ]),
        Line::from(vec![
            Span::styled("Top-8 Depth (USD): ", Style::default().fg(Color::Gray)),
            Span::raw(format!(
                "Bid ${:.0} | Ask ${:.0}",
                book.bid_depth_usd(8),
                book.ask_depth_usd(8)
            )),
        ]),
        Line::from(vec![
            Span::styled("Microstructure:    ", Style::default().fg(Color::Gray)),
            Span::raw(format!(
                "tick={} | last_trade={}",
                book.tick_size, last_trade
            )),
        ]),
    ];

    let panel = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Feed Telemetry & Gap Detection "),
    );
    frame.render_widget(panel, area);
}

fn render_shadow_pane(
    frame: &mut Frame,
    area: Rect,
    book: &OrderBook,
    notional: f64,
    sqlite_rows: u64,
) {
    let buy_sim = book.simulate_shadow(Side::Buy, notional);
    let sell_sim = book.simulate_shadow(Side::Sell, notional);

    let fmt_sim = |sim: &crate::orderbook::ShadowSimulation| -> String {
        match (sim.vwap_price, sim.slippage_bps) {
            (Some(v), Some(bps)) => format!(
                "VWAP {:.4} | {:+.1} bps | {} lvls | ${:.0}",
                v, bps, sim.levels_consumed, sim.filled_notional_usd
            ),
            _ => "insufficient book depth".to_string(),
        }
    };

    let lines = vec![
        Line::from(vec![
            Span::styled(
                "MODE: SHADOW / DRY-RUN ",
                Style::default()
                    .fg(Color::Magenta)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "(0 keys loaded · 0 orders signed)",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                format!("SIM BUY  ${:.0}: ", notional),
                Style::default().fg(Color::Green),
            ),
            Span::raw(fmt_sim(&buy_sim)),
        ]),
        Line::from(vec![
            Span::styled(
                format!("SIM SELL ${:.0}: ", notional),
                Style::default().fg(Color::Red),
            ),
            Span::raw(fmt_sim(&sell_sim)),
        ]),
        Line::from(vec![
            Span::styled("SQLite Audit Log:      ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("{sqlite_rows} rows persisted locally"),
                Style::default().fg(Color::Cyan),
            ),
        ]),
    ];

    let panel = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Deterministic Shadow Execution Simulator "),
    );
    frame.render_widget(panel, area);
}

fn render_footer(frame: &mut Frame, area: Rect, state: &TuiState<'_>) {
    let line = Line::from(vec![
        Span::styled(" [q] Quit  ", Style::default().fg(Color::Yellow)),
        Span::styled(
            "[Tab / 1-9] Switch Market  ",
            Style::default().fg(Color::Yellow),
        ),
        Span::styled(
            "[s] Save Shadow Snapshot  ",
            Style::default().fg(Color::Yellow),
        ),
        Span::raw("| DB: "),
        Span::styled(state.db_path_display, Style::default().fg(Color::Cyan)),
        Span::raw(" | "),
        Span::styled(state.status_banner, Style::default().fg(Color::Gray)),
    ]);

    let footer = Paragraph::new(line).block(Block::default().borders(Borders::ALL));
    frame.render_widget(footer, area);
}

fn ascii_bar(val: f64, max: f64, width: usize) -> String {
    let ratio = (val / max.max(1e-9)).clamp(0.0, 1.0);
    let filled = (ratio * width as f64).round() as usize;
    "#".repeat(filled)
}
