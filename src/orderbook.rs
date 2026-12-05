use std::collections::BTreeMap;

/// Fixed-point scaling factor: 1.000000 USD = 1_000_000 ticks.
/// Guarantees deterministic BTreeMap ordering without floating-point key drift.
pub const PRICE_SCALE: f64 = 1_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn as_str(&self) -> &'static str {
        match self {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PriceLevel {
    pub price: f64,
    pub size: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShadowSimulation {
    pub side: Side,
    pub requested_notional_usd: f64,
    pub filled_notional_usd: f64,
    pub filled_shares: f64,
    pub vwap_price: Option<f64>,
    pub mid_price: Option<f64>,
    pub slippage_bps: Option<f64>,
    pub levels_consumed: usize,
    pub fully_filled: bool,
}

#[derive(Debug, Clone)]
pub struct OrderBook {
    pub asset_id: String,
    pub market_question: String,
    pub tick_size: f64,
    pub last_trade_price: Option<f64>,
    pub last_update_ms: Option<i64>,
    pub update_count: u64,
    /// Price ticks -> share size
    bids: BTreeMap<i64, f64>,
    asks: BTreeMap<i64, f64>,
}

impl OrderBook {
    pub fn new(asset_id: String, market_question: String) -> Self {
        Self {
            asset_id,
            market_question,
            tick_size: 0.01,
            last_trade_price: None,
            last_update_ms: None,
            update_count: 0,
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
        }
    }

    pub fn price_to_ticks(price: f64) -> Option<i64> {
        if !price.is_finite() || price < 0.0 || price > 1.000_001 {
            return None;
        }
        Some((price * PRICE_SCALE).round() as i64)
    }

    pub fn ticks_to_price(ticks: i64) -> f64 {
        (ticks as f64) / PRICE_SCALE
    }

    /// Replaces the entire orderbook from a REST or WS `book` snapshot.
    pub fn apply_snapshot(
        &mut self,
        bids: &[(f64, f64)],
        asks: &[(f64, f64)],
        timestamp_ms: Option<i64>,
    ) {
        self.bids.clear();
        self.asks.clear();

        for &(price, size) in bids {
            if size > 0.0 {
                if let Some(ticks) = Self::price_to_ticks(price) {
                    self.bids.insert(ticks, size);
                }
            }
        }
        for &(price, size) in asks {
            if size > 0.0 {
                if let Some(ticks) = Self::price_to_ticks(price) {
                    self.asks.insert(ticks, size);
                }
            }
        }
        self.last_update_ms = timestamp_ms;
        self.update_count = self.update_count.saturating_add(1);
    }

    /// Applies an incremental `price_change` level delta.
    /// Size <= 0.0 removes the level from the book.
    pub fn apply_level_delta(
        &mut self,
        side: Side,
        price: f64,
        size: f64,
        timestamp_ms: Option<i64>,
    ) {
        if let Some(ticks) = Self::price_to_ticks(price) {
            let book = match side {
                Side::Buy => &mut self.bids,
                Side::Sell => &mut self.asks,
            };
            if size <= 0.0 || !size.is_finite() {
                book.remove(&ticks);
            } else {
                book.insert(ticks, size);
            }
            if timestamp_ms.is_some() {
                self.last_update_ms = timestamp_ms;
            }
            self.update_count = self.update_count.saturating_add(1);
        }
    }

    pub fn best_bid(&self) -> Option<PriceLevel> {
        self.bids.iter().next_back().map(|(&t, &size)| PriceLevel {
            price: Self::ticks_to_price(t),
            size,
        })
    }

    pub fn best_ask(&self) -> Option<PriceLevel> {
        self.asks.iter().next().map(|(&t, &size)| PriceLevel {
            price: Self::ticks_to_price(t),
            size,
        })
    }

    pub fn mid_price(&self) -> Option<f64> {
        match (self.best_bid(), self.best_ask()) {
            (Some(b), Some(a)) => Some((b.price + a.price) * 0.5),
            _ => None,
        }
    }

    pub fn spread(&self) -> Option<f64> {
        match (self.best_bid(), self.best_ask()) {
            (Some(b), Some(a)) => Some((a.price - b.price).max(0.0)),
            _ => None,
        }
    }

    pub fn spread_bps(&self) -> Option<f64> {
        match (self.spread(), self.mid_price()) {
            (Some(sp), Some(mid)) if mid > 0.0 => Some((sp / mid) * 10_000.0),
            _ => None,
        }
    }

    /// Top `depth` bid levels sorted highest price first.
    pub fn top_bids(&self, depth: usize) -> Vec<PriceLevel> {
        self.bids
            .iter()
            .rev()
            .take(depth)
            .map(|(&t, &size)| PriceLevel {
                price: Self::ticks_to_price(t),
                size,
            })
            .collect()
    }

    /// Top `depth` ask levels sorted lowest price first.
    pub fn top_asks(&self, depth: usize) -> Vec<PriceLevel> {
        self.asks
            .iter()
            .take(depth)
            .map(|(&t, &size)| PriceLevel {
                price: Self::ticks_to_price(t),
                size,
            })
            .collect()
    }

    pub fn bid_depth_usd(&self, depth: usize) -> f64 {
        self.top_bids(depth)
            .iter()
            .map(|l| l.price * l.size)
            .sum()
    }

    pub fn ask_depth_usd(&self, depth: usize) -> f64 {
        self.top_asks(depth)
            .iter()
            .map(|l| l.price * l.size)
            .sum()
    }

    pub fn bid_levels_count(&self) -> usize {
        self.bids.len()
    }

    pub fn ask_levels_count(&self) -> usize {
        self.asks.len()
    }

    /// Deterministic Shadow / Dry-Run order execution simulator.
    /// Walks the live L2 orderbook for `notional_usd` without touching keys or sending orders.
    /// - `Side::Buy` consumes asks from lowest price upward.
    /// - `Side::Sell` consumes bids from highest price downward.
    pub fn simulate_shadow(&self, side: Side, notional_usd: f64) -> ShadowSimulation {
        let mid = self.mid_price();
        if notional_usd <= 0.0 || !notional_usd.is_finite() {
            return ShadowSimulation {
                side,
                requested_notional_usd: notional_usd,
                filled_notional_usd: 0.0,
                filled_shares: 0.0,
                vwap_price: None,
                mid_price: mid,
                slippage_bps: None,
                levels_consumed: 0,
                fully_filled: false,
            };
        }

        let levels: Vec<PriceLevel> = match side {
            Side::Buy => self
                .asks
                .iter()
                .map(|(&t, &size)| PriceLevel {
                    price: Self::ticks_to_price(t),
                    size,
                })
                .collect(),
            Side::Sell => self
                .bids
                .iter()
                .rev()
                .map(|(&t, &size)| PriceLevel {
                    price: Self::ticks_to_price(t),
                    size,
                })
                .collect(),
        };

        let mut remaining_usd = notional_usd;
        let mut filled_usd = 0.0;
        let mut filled_shares = 0.0;
        let mut levels_consumed = 0;

        for level in levels {
            if remaining_usd <= 1e-9 {
                break;
            }
            if level.price <= 0.0 || level.size <= 0.0 {
                continue;
            }
            let level_notional = level.price * level.size;
            let take_usd = remaining_usd.min(level_notional);
            let take_shares = take_usd / level.price;

            filled_usd += take_usd;
            filled_shares += take_shares;
            remaining_usd -= take_usd;
            levels_consumed += 1;
        }

        let vwap = if filled_shares > 0.0 {
            Some(filled_usd / filled_shares)
        } else {
            None
        };

        let slippage_bps = match (vwap, mid) {
            (Some(v), Some(m)) if m > 0.0 => {
                let adverse = match side {
                    Side::Buy => (v - m) / m,
                    Side::Sell => (m - v) / m,
                };
                Some(adverse * 10_000.0)
            }
            _ => None,
        };

        ShadowSimulation {
            side,
            requested_notional_usd: notional_usd,
            filled_notional_usd: filled_usd,
            filled_shares,
            vwap_price: vwap,
            mid_price: mid,
            slippage_bps,
            levels_consumed,
            fully_filled: remaining_usd <= 1e-6 && filled_usd > 0.0,
        }
    }
}
