use crate::allowlist::{validate_wss_url, SafeHttpClient};
use crate::orderbook::Side;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time;
use tokio_tungstenite::tungstenite::Message;

pub const GAMMA_MARKETS_BASE: &str = "https://gamma-api.polymarket.com/markets";
pub const CLOB_BOOK_BASE: &str = "https://clob.polymarket.com/book";
pub const CLOB_WS_MARKET_URL: &str = "wss://ws-subscriptions-clob.polymarket.com/ws/market";

#[derive(Debug, Clone)]
pub struct DiscoveredMarket {
    pub asset_id: String,
    pub question: String,
    pub volume_24h: f64,
}

#[derive(Debug, Clone)]
pub enum FeedEvent {
    Connected,
    Disconnected(String),
    Pong {
        rtt_ms: f64,
    },
    BookSnapshot {
        asset_id: String,
        bids: Vec<(f64, f64)>,
        asks: Vec<(f64, f64)>,
        timestamp_ms: Option<i64>,
        latency_ms: Option<f64>,
        tick_size: Option<f64>,
        last_trade_price: Option<f64>,
    },
    PriceDelta {
        asset_id: String,
        side: Side,
        price: f64,
        size: f64,
        timestamp_ms: Option<i64>,
        latency_ms: Option<f64>,
    },
    LastTrade {
        asset_id: String,
        price: f64,
        latency_ms: Option<f64>,
    },
    TickSizeChange {
        asset_id: String,
        new_tick_size: f64,
    },
}

#[derive(Debug, Deserialize)]
struct GammaMarketRaw {
    question: Option<String>,
    #[serde(rename = "clobTokenIds")]
    clob_token_ids: Option<String>,
    #[serde(rename = "volume24hr")]
    volume_24hr: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct RestBookRaw {
    asset_id: Option<String>,
    timestamp: Option<String>,
    bids: Option<Vec<RawLevel>>,
    asks: Option<Vec<RawLevel>>,
    tick_size: Option<String>,
    last_trade_price: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawLevel {
    price: String,
    size: String,
}

/// Auto-discovers the highest 24h-volume active CLOB markets from Gamma API (read-only).
pub async fn discover_top_markets(
    http: &SafeHttpClient,
    limit: usize,
) -> Result<Vec<DiscoveredMarket>, String> {
    let url = format!(
        "{GAMMA_MARKETS_BASE}?active=true&closed=false&order=volume24hr&ascending=false&limit={}",
        limit.saturating_mul(2).clamp(3, 20)
    );
    let raw: Vec<GammaMarketRaw> = http.get_json(&url).await?;
    let mut out = Vec::new();

    for m in raw {
        if out.len() >= limit {
            break;
        }
        let Some(tokens_json) = m.clob_token_ids else {
            continue;
        };
        let tokens: Vec<String> = match serde_json::from_str(&tokens_json) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(yes_token) = tokens.into_iter().next() {
            if !yes_token.is_empty() {
                out.push(DiscoveredMarket {
                    asset_id: yes_token,
                    question: m
                        .question
                        .unwrap_or_else(|| "Polymarket Active Market".to_string()),
                    volume_24h: m.volume_24hr.unwrap_or(0.0),
                });
            }
        }
    }

    if out.is_empty() {
        return Err("Gamma API returned zero active CLOB markets".to_string());
    }
    Ok(out)
}

/// Fetches an initial L2 orderbook snapshot via CLOB REST API (read-only).
pub async fn fetch_rest_snapshot(
    http: &SafeHttpClient,
    asset_id: &str,
) -> Result<FeedEvent, String> {
    let url = format!("{CLOB_BOOK_BASE}?token_id={asset_id}");
    let t0 = Instant::now();
    let raw: RestBookRaw = http.get_json(&url).await?;
    let rtt_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let bids = parse_raw_levels(raw.bids.unwrap_or_default());
    let asks = parse_raw_levels(raw.asks.unwrap_or_default());
    let ts_ms = raw.timestamp.as_deref().and_then(parse_i64);
    let tick_size = raw.tick_size.as_deref().and_then(|s| s.parse::<f64>().ok());
    let last_trade_price = raw
        .last_trade_price
        .as_deref()
        .and_then(|s| s.parse::<f64>().ok());

    Ok(FeedEvent::BookSnapshot {
        asset_id: raw.asset_id.unwrap_or_else(|| asset_id.to_string()),
        bids,
        asks,
        timestamp_ms: ts_ms,
        latency_ms: Some(rtt_ms),
        tick_size,
        last_trade_price,
    })
}

fn parse_raw_levels(levels: Vec<RawLevel>) -> Vec<(f64, f64)> {
    levels
        .into_iter()
        .filter_map(|l| {
            let p = l.price.parse::<f64>().ok()?;
            let s = l.size.parse::<f64>().ok()?;
            Some((p, s))
        })
        .collect()
}

fn parse_i64(s: &str) -> Option<i64> {
    s.trim().parse::<i64>().ok()
}

/// Spawns the resilient Polymarket CLOB V2 WebSocket ingestion loop.
/// Enforces strict WSS host allowlisting, 10s PING/PONG heartbeat, and exponential backoff.
pub async fn run_ws_loop(asset_ids: Vec<String>, tx: mpsc::Sender<FeedEvent>) {
    let mut backoff_secs: u64 = 1;

    loop {
        let validated_url = match validate_wss_url(CLOB_WS_MARKET_URL) {
            Ok(u) => u,
            Err(e) => {
                let _ = tx
                    .send(FeedEvent::Disconnected(format!("allowlist error: {e}")))
                    .await;
                return;
            }
        };

        let connect_res = tokio_tungstenite::connect_async(validated_url.as_str()).await;
        let (ws_stream, _) = match connect_res {
            Ok(pair) => {
                backoff_secs = 1;
                pair
            }
            Err(e) => {
                let _ = tx
                    .send(FeedEvent::Disconnected(format!("WS connect failed: {e}")))
                    .await;
                time::sleep(Duration::from_secs(backoff_secs)).await;
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }
        };

        let (mut write, mut read) = ws_stream.split();

        let sub_payload = json!({
            "assets_ids": asset_ids,
            "type": "market",
            "custom_feature_enabled": true
        })
        .to_string();

        if let Err(e) = write.send(Message::Text(sub_payload)).await {
            let _ = tx
                .send(FeedEvent::Disconnected(format!("WS subscribe error: {e}")))
                .await;
            time::sleep(Duration::from_secs(backoff_secs)).await;
            backoff_secs = (backoff_secs * 2).min(30);
            continue;
        }

        if tx.send(FeedEvent::Connected).await.is_err() {
            return;
        }

        // Polymarket CLOB V2 requires plain text "PING" every 10 seconds.
        let mut ping_interval = time::interval(Duration::from_secs(10));
        ping_interval.tick().await; // consume immediate first tick
        let mut last_ping_sent: Option<Instant> = None;

        loop {
            tokio::select! {
                _ = ping_interval.tick() => {
                    last_ping_sent = Some(Instant::now());
                    if let Err(e) = write.send(Message::Text("PING".to_string())).await {
                        let _ = tx.send(FeedEvent::Disconnected(format!("PING send failed: {e}"))).await;
                        break;
                    }
                }
                msg_opt = read.next() => {
                    match msg_opt {
                        Some(Ok(Message::Text(text))) => {
                            let trimmed = text.trim();
                            if trimmed == "PONG" {
                                let rtt = last_ping_sent
                                    .map(|t| t.elapsed().as_secs_f64() * 1000.0)
                                    .unwrap_or(0.0);
                                if tx.send(FeedEvent::Pong { rtt_ms: rtt }).await.is_err() {
                                    return;
                                }
                                continue;
                            }
                            let now_ms = Utc::now().timestamp_millis();
                            for ev in parse_ws_payload(trimmed, now_ms) {
                                if tx.send(ev).await.is_err() {
                                    return;
                                }
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            let _ = write.send(Message::Pong(payload)).await;
                        }
                        Some(Ok(Message::Close(frame))) => {
                            let _ = tx.send(FeedEvent::Disconnected(format!("WS closed: {frame:?}"))).await;
                            break;
                        }
                        Some(Ok(_)) => {}
                        Some(Err(e)) => {
                            let _ = tx.send(FeedEvent::Disconnected(format!("WS read error: {e}"))).await;
                            break;
                        }
                        None => {
                            let _ = tx.send(FeedEvent::Disconnected("WS stream EOF".to_string())).await;
                            break;
                        }
                    }
                }
            }
        }

        time::sleep(Duration::from_secs(backoff_secs)).await;
        backoff_secs = (backoff_secs * 2).min(30);
    }
}

/// Parses Polymarket CLOB V2 market channel JSON payloads (single object or array of objects).
pub fn parse_ws_payload(raw: &str, now_ms: i64) -> Vec<FeedEvent> {
    let val: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    let mut out = Vec::new();
    match val {
        Value::Array(items) => {
            for item in items {
                parse_single_event(&item, now_ms, &mut out);
            }
        }
        Value::Object(_) => {
            parse_single_event(&val, now_ms, &mut out);
        }
        _ => {}
    }
    out
}

fn parse_single_event(v: &Value, now_ms: i64, out: &mut Vec<FeedEvent>) {
    let event_type = v.get("event_type").and_then(Value::as_str).unwrap_or("");
    let ts_ms = v
        .get("timestamp")
        .and_then(|t| t.as_str().and_then(parse_i64).or_else(|| t.as_i64()));
    let latency_ms = ts_ms.map(|ts| (now_ms - ts) as f64);

    match event_type {
        "book" => {
            let Some(asset_id) = v.get("asset_id").and_then(Value::as_str) else {
                return;
            };
            let bids = extract_levels(v.get("bids"));
            let asks = extract_levels(v.get("asks"));
            out.push(FeedEvent::BookSnapshot {
                asset_id: asset_id.to_string(),
                bids,
                asks,
                timestamp_ms: ts_ms,
                latency_ms,
                tick_size: None,
                last_trade_price: None,
            });
        }
        "price_change" => {
            if let Some(changes) = v.get("price_changes").and_then(Value::as_array) {
                for ch in changes {
                    let Some(asset_id) = ch
                        .get("asset_id")
                        .and_then(Value::as_str)
                        .or_else(|| v.get("asset_id").and_then(Value::as_str))
                    else {
                        continue;
                    };
                    let Some(price) = parse_f64_field(ch, "price") else {
                        continue;
                    };
                    let Some(size) = parse_f64_field(ch, "size") else {
                        continue;
                    };
                    let side = match ch.get("side").and_then(Value::as_str).unwrap_or("") {
                        "BUY" | "buy" => Side::Buy,
                        "SELL" | "sell" => Side::Sell,
                        _ => continue,
                    };
                    out.push(FeedEvent::PriceDelta {
                        asset_id: asset_id.to_string(),
                        side,
                        price,
                        size,
                        timestamp_ms: ts_ms,
                        latency_ms,
                    });
                }
            }
        }
        "last_trade_price" => {
            if let (Some(asset_id), Some(price)) = (
                v.get("asset_id").and_then(Value::as_str),
                parse_f64_field(v, "price"),
            ) {
                out.push(FeedEvent::LastTrade {
                    asset_id: asset_id.to_string(),
                    price,
                    latency_ms,
                });
            }
        }
        "tick_size_change" => {
            if let (Some(asset_id), Some(new_tick)) = (
                v.get("asset_id").and_then(Value::as_str),
                parse_f64_field(v, "new_tick_size"),
            ) {
                out.push(FeedEvent::TickSizeChange {
                    asset_id: asset_id.to_string(),
                    new_tick_size: new_tick,
                });
            }
        }
        _ => {}
    }
}

fn extract_levels(val: Option<&Value>) -> Vec<(f64, f64)> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let p = parse_f64_field(item, "price")?;
            let s = parse_f64_field(item, "size")?;
            Some((p, s))
        })
        .collect()
}

fn parse_f64_field(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| {
        x.as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| x.as_f64())
    })
}
