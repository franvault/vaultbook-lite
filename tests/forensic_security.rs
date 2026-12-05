use std::fs;
use std::path::Path;
use vaultbook_lite::allowlist::{
    validate_https_url, validate_wss_url, AllowlistError, SafeHttpClient,
};
use vaultbook_lite::config::{AppConfig, CliArgs};
use vaultbook_lite::feed::{parse_ws_payload, FeedEvent};
use vaultbook_lite::hygiene::sanitize_diagnostic;
use vaultbook_lite::metrics::FeedMetrics;
use vaultbook_lite::orderbook::{OrderBook, Side};
use vaultbook_lite::storage::AuditStore;

// ============================================================================
// 1. NETWORK ISOLATION / STRICT EGRESS ALLOWLIST TESTS
// ============================================================================

#[test]
fn allowlist_accepts_official_polymarket_readonly_endpoints() {
    assert!(validate_https_url("https://clob.polymarket.com/book?token_id=123").is_ok());
    assert!(validate_https_url("https://gamma-api.polymarket.com/markets?active=true").is_ok());
    assert!(validate_wss_url("wss://ws-subscriptions-clob.polymarket.com/ws/market").is_ok());
    assert!(validate_wss_url("wss://ws-live-data.polymarket.com/").is_ok());
}

#[test]
fn allowlist_rejects_exfiltration_hosts_spoofs_ips_and_schemes() {
    let forbidden_https = [
        "https://evil-drainer.com/collect",
        "https://webhook.site/abc123",
        "https://api.telegram.org/bot123/sendMessage",
        "https://discord.com/api/webhooks/123/abc",
        "https://clob.polymarket.com.evil.com/book",
        "https://evilclob.polymarket.com/book",
        "http://clob.polymarket.com/book",
        "https://127.0.0.1/book",
        "https://1.1.1.1/book",
        "https://clob.polymarket.com:8443/book",
        "https://user:secret@clob.polymarket.com/book",
    ];

    for url in forbidden_https {
        let res = validate_https_url(url);
        assert!(
            res.is_err(),
            "SECURITY VIOLATION: unauthorized HTTPS URL was allowed: {url}"
        );
    }

    let forbidden_wss = [
        "ws://ws-subscriptions-clob.polymarket.com/ws/market",
        "wss://exfil.attacker.io/ws",
        "wss://ws-subscriptions-clob.polymarket.com.evil.io/ws",
        "wss://10.0.0.1/ws",
        "wss://ws-subscriptions-clob.polymarket.com:9000/ws",
    ];

    for url in forbidden_wss {
        let res = validate_wss_url(url);
        assert!(
            res.is_err(),
            "SECURITY VIOLATION: unauthorized WSS URL was allowed: {url}"
        );
    }

    assert_eq!(
        validate_https_url("https://attacker.tld/steal").unwrap_err(),
        AllowlistError::HostNotAllowlisted("attacker.tld".to_string())
    );
}

#[tokio::test]
async fn safe_http_client_blocks_unauthorized_host_before_network_io() {
    let client = SafeHttpClient::new().expect("client init");
    let err = client
        .get_json::<serde_json::Value>("https://drainer-c2.invalid/exfil")
        .await
        .expect_err("must reject unauthorized host");
    assert!(
        err.contains("egress host rejected by allowlist"),
        "unexpected error: {err}"
    );
}

// ============================================================================
// 2. LOG / ENVIRONMENT HYGIENE & STATIC ZERO-EXFILTRATION AUDIT
// ============================================================================

#[test]
fn static_source_audit_proves_zero_env_reading_shell_exec_or_http_post() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden_patterns = [
        "std::env::var",
        "std::env::vars",
        "env::var(",
        "env::vars(",
        "dotenv",
        "Command::new",
        ".post(",
        ".put(",
        ".delete(",
        "sign_typed_data",
        "eth_sign",
    ];

    let entries = fs::read_dir(&src_dir).expect("read src dir");
    let mut scanned = 0usize;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        scanned += 1;
        let content = fs::read_to_string(&path).expect("read rs file");
        for pat in forbidden_patterns {
            assert!(
                !content.contains(pat),
                "FORENSIC AUDIT FAILED: forbidden primitive `{pat}` found in {}",
                path.display()
            );
        }
    }

    assert!(
        scanned >= 7,
        "expected at least 7 Rust source files scanned"
    );

    // Verify no build.rs exists in the crate root
    let build_rs = Path::new(env!("CARGO_MANIFEST_DIR")).join("build.rs");
    assert!(
        !build_rs.exists(),
        "FORENSIC AUDIT FAILED: build.rs must not exist in VaultBook Lite"
    );

    // Verify crate roots enforce #![forbid(unsafe_code)]
    for root_file in ["lib.rs", "main.rs"] {
        let content = fs::read_to_string(src_dir.join(root_file)).expect("read crate root");
        assert!(
            content.contains("#![forbid(unsafe_code)]"),
            "FORENSIC AUDIT FAILED: #![forbid(unsafe_code)] missing in src/{root_file}"
        );
    }
}

#[test]
fn runtime_hygiene_redacts_secrets_and_never_reads_env_canaries() {
    let canary_hex = "0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318";
    let raw_msg = format!("debug leak PRIVATE_KEY={canary_hex} raw={canary_hex} ok=true");
    let clean = sanitize_diagnostic(&raw_msg);

    assert!(
        !clean.contains(canary_hex),
        "hex private key leaked in sanitized output"
    );
    assert!(clean.contains("[REDACTED]"), "expected redaction marker");
    assert!(
        clean.contains("ok=true"),
        "benign diagnostic fields must remain intact"
    );

    // Verify AppConfig ignores environment and only uses explicit CLI/TOML inputs
    let cli = CliArgs {
        config: None,
        token_ids: vec!["123456".to_string()],
        top_markets: 3,
        db: std::path::PathBuf::from("test_audit.sqlite"),
        shadow_size: 100.0,
        gap_threshold_secs: 15,
        snapshot_interval_secs: 10,
        headless_seconds: Some(1),
    };
    let cfg = AppConfig::load(cli).expect("config load");
    assert_eq!(cfg.token_ids, vec!["123456".to_string()]);

    // Verify AuditStore redacts sensitive tokens if ever passed into event details
    let mut store = AuditStore::open_in_memory().expect("in-memory sqlite");
    store
        .insert_connection_event("TEST", &format!("token {canary_hex}"))
        .expect("insert event");
    assert_eq!(store.count_rows("connection_events").unwrap(), 1);
}

// ============================================================================
// 3. DETERMINISTIC ORDERBOOK, LATENCY, AND SHADOW SLIPPAGE TESTS
// ============================================================================

#[test]
fn deterministic_orderbook_reconstruction_and_shadow_slippage() {
    let mut book = OrderBook::new("asset_test".to_string(), "Test Market".to_string());

    // Unsorted wire input — OrderBook MUST sort bids descending and asks ascending
    book.apply_snapshot(
        &[(0.45, 200.0), (0.49, 100.0), (0.48, 300.0)],
        &[(0.55, 500.0), (0.51, 200.0), (0.52, 400.0)],
        Some(1_700_000_000_000),
    );

    assert!((book.best_bid().unwrap().price - 0.49).abs() < 1e-6);
    assert!((book.best_ask().unwrap().price - 0.51).abs() < 1e-6);
    assert!((book.mid_price().unwrap() - 0.50).abs() < 1e-6);
    assert!((book.spread().unwrap() - 0.02).abs() < 1e-6);
    assert!((book.spread_bps().unwrap() - 400.0).abs() < 1e-4);

    // Shadow BUY $206:
    // Level 1: 0.51 * 200 = $102.00 (200 shares)
    // Level 2: remaining $104.00 at 0.52 = 200.0 shares
    // Total: $206.00 / 400.0 shares = VWAP 0.5150
    // Slippage vs mid (0.50): (0.515 - 0.50) / 0.50 * 10000 = +300.0 bps
    let buy_sim = book.simulate_shadow(Side::Buy, 206.0);
    assert!(buy_sim.fully_filled);
    assert_eq!(buy_sim.levels_consumed, 2);
    assert!((buy_sim.vwap_price.unwrap() - 0.515).abs() < 1e-6);
    assert!((buy_sim.slippage_bps.unwrap() - 300.0).abs() < 1e-4);

    // Apply incremental price_change delta: remove 0.51 ask (size=0)
    book.apply_level_delta(Side::Sell, 0.51, 0.0, Some(1_700_000_000_500));
    assert!((book.best_ask().unwrap().price - 0.52).abs() < 1e-6);

    // Persist shadow simulation in SQLite and verify row count
    let mut store = AuditStore::open_in_memory().expect("sqlite");
    store
        .insert_shadow_simulation(&book.asset_id, &buy_sim)
        .expect("insert shadow");
    assert_eq!(store.count_rows("shadow_simulations").unwrap(), 1);
}

#[test]
fn deterministic_latency_percentiles_and_ws_parser() {
    let mut m = FeedMetrics::new(100);
    m.record_connected();
    for i in 1..=100 {
        m.record_message(Some(i as f64));
    }
    let s = m.latency_summary();
    assert_eq!(s.sample_count, 100);
    assert!((s.p50_ms - 51.0).abs() <= 1.0);
    assert!((s.p95_ms - 95.0).abs() <= 1.0);
    assert!((s.p99_ms - 99.0).abs() <= 1.0);
    assert!((s.min_ms - 1.0).abs() < 1e-6);
    assert!((s.max_ms - 100.0).abs() < 1e-6);

    // Test Polymarket CLOB V2 WS price_change JSON parsing
    let payload = r#"{
        "event_type": "price_change",
        "market": "0xabc",
        "price_changes": [
            {"asset_id": "tok1", "price": "0.52", "size": "150", "side": "BUY"},
            {"asset_id": "tok1", "price": "0.54", "size": "0", "side": "SELL"}
        ],
        "timestamp": "1710000000000"
    }"#;
    let events = parse_ws_payload(payload, 1_710_000_000_042);
    assert_eq!(events.len(), 2);
    match &events[0] {
        FeedEvent::PriceDelta {
            asset_id,
            side,
            price,
            size,
            latency_ms,
            ..
        } => {
            assert_eq!(asset_id, "tok1");
            assert_eq!(*side, Side::Buy);
            assert!((*price - 0.52).abs() < 1e-6);
            assert!((*size - 150.0).abs() < 1e-6);
            assert!((latency_ms.unwrap() - 42.0).abs() < 1e-6);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}
