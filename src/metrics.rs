use std::collections::VecDeque;
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct LatencySummary {
    pub sample_count: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
}

#[derive(Debug, Clone)]
pub struct FeedMetrics {
    capacity: usize,
    latencies_ms: VecDeque<f64>,
    pub total_messages: u64,
    pub reconnect_count: u64,
    pub feed_gap_count: u64,
    pub pong_count: u64,
    pub last_pong_rtt_ms: Option<f64>,
    pub last_message_at: Option<Instant>,
    pub started_at: Instant,
    pub connected: bool,
    pub in_gap_state: bool,
}

impl FeedMetrics {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(16),
            latencies_ms: VecDeque::with_capacity(capacity.max(16)),
            total_messages: 0,
            reconnect_count: 0,
            feed_gap_count: 0,
            pong_count: 0,
            last_pong_rtt_ms: None,
            last_message_at: None,
            started_at: Instant::now(),
            connected: false,
            in_gap_state: false,
        }
    }

    pub fn record_message(&mut self, latency_ms: Option<f64>) {
        self.total_messages = self.total_messages.saturating_add(1);
        self.last_message_at = Some(Instant::now());
        self.in_gap_state = false;

        if let Some(ms) = latency_ms {
            // Clamp negative clock skew to 0.0 and ignore absurd outliers (> 60s)
            if ms.is_finite() && ms >= -5_000.0 && ms <= 60_000.0 {
                let clamped = ms.max(0.0);
                if self.latencies_ms.len() >= self.capacity {
                    self.latencies_ms.pop_front();
                }
                self.latencies_ms.push_back(clamped);
            }
        }
    }

    pub fn record_reconnect(&mut self) {
        self.reconnect_count = self.reconnect_count.saturating_add(1);
        self.connected = false;
    }

    pub fn record_connected(&mut self) {
        self.connected = true;
        self.last_message_at = Some(Instant::now());
        self.in_gap_state = false;
    }

    pub fn record_pong(&mut self, rtt_ms: f64) {
        self.pong_count = self.pong_count.saturating_add(1);
        self.last_pong_rtt_ms = Some(rtt_ms.max(0.0));
        self.last_message_at = Some(Instant::now());
        self.in_gap_state = false;
    }

    /// Evaluates whether the feed has been silent longer than `threshold_secs`.
    /// Returns true on the transition into a new gap state.
    pub fn check_gap(&mut self, threshold_secs: u64) -> bool {
        if !self.connected {
            return false;
        }
        if let Some(last) = self.last_message_at {
            if last.elapsed().as_secs() >= threshold_secs {
                if !self.in_gap_state {
                    self.in_gap_state = true;
                    self.feed_gap_count = self.feed_gap_count.saturating_add(1);
                    return true;
                }
            }
        }
        false
    }

    pub fn seconds_since_last_msg(&self) -> Option<f64> {
        self.last_message_at.map(|t| t.elapsed().as_secs_f64())
    }

    pub fn messages_per_sec(&self) -> f64 {
        let elapsed = self.started_at.elapsed().as_secs_f64();
        if elapsed > 0.001 {
            (self.total_messages as f64) / elapsed
        } else {
            0.0
        }
    }

    pub fn latency_summary(&self) -> LatencySummary {
        if self.latencies_ms.is_empty() {
            return LatencySummary::default();
        }
        let mut sorted: Vec<f64> = self.latencies_ms.iter().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));

        LatencySummary {
            sample_count: sorted.len(),
            p50_ms: percentile(&sorted, 0.50),
            p95_ms: percentile(&sorted, 0.95),
            p99_ms: percentile(&sorted, 0.99),
            min_ms: sorted[0],
            max_ms: sorted[sorted.len() - 1],
        }
    }
}

pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}
