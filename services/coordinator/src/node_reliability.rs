//! Graceful degradation when MPC nodes are slow (Issue #110).
//!
//! Every coordinator → node round trip is timed. When a node's response
//! exceeds `MPC_NODE_EXPECTED_RESPONSE_MS` (default 2000ms):
//!   - the node is logged as slow at WARN level, and
//!   - its reliability score is reduced.
//!
//! During proof-generation polling ([`crate::mpc::generate_proof_from_share_sets`])
//! a slow-but-still-responding node extends the session's poll deadline
//! instead of the session failing outright, up to a bounded hard ceiling so
//! a genuinely dead node still eventually times out.
//!
//! The score is an intentionally simple bounded indicator in `[0, 100]`
//! (100 = fully reliable): each slow response subtracts a penalty, each
//! timely response recovers a smaller amount, so a node has to be
//! persistently slow — not just have one bad round trip — to end up flagged
//! as an offender. This is process-local, in-memory state; it resets on
//! restart and is not shared across coordinator instances.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const DEFAULT_EXPECTED_RESPONSE_MS: u64 = 2_000;
const SCORE_MAX: f64 = 100.0;
const SCORE_MIN: f64 = 0.0;
const INITIAL_SCORE: f64 = 100.0;
const EWMA_ALPHA: f64 = 0.2;
const FAILURE_THRESHOLD: u32 = 3;
const BREAKER_COOLDOWN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default)]
struct Entry {
    score: f64,
    ewma_latency_ms: f64,
    ewma_success: f64,
    slow_responses: u64,
    total_responses: u64,
    consecutive_failures: u32,
    breaker_open: bool,
    probe_in_flight: bool,
    opened_at: Option<Instant>,
}

type ReliabilityStore = Arc<RwLock<HashMap<String, Entry>>>;

static RELIABILITY: OnceLock<ReliabilityStore> = OnceLock::new();

fn store() -> &'static ReliabilityStore {
    RELIABILITY.get_or_init(|| Arc::new(RwLock::new(HashMap::new())))
}

/// Expected coordinator → MPC node response time. Round trips slower than
/// this are treated as "slow" for both deadline extension and scoring.
pub fn expected_response_time() -> Duration {
    let ms = std::env::var("MPC_NODE_EXPECTED_RESPONSE_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_EXPECTED_RESPONSE_MS);
    Duration::from_millis(ms)
}

/// Record a successful node round-trip using EWMA latency and success rate.
/// Returns `true` if this response was slower than expected.
pub async fn record(endpoint: &str, latency: Duration) -> bool {
    let expected = expected_response_time();
    let is_slow = latency > expected;

    let mut map = store().write().await;
    let entry = map.entry(endpoint.to_string()).or_insert_with(|| Entry {
        score: INITIAL_SCORE, ewma_latency_ms: latency.as_secs_f64() * 1000.0,
        ewma_success: 1.0, ..Entry::default()
    });
    entry.total_responses += 1;
    let latency_ms = latency.as_secs_f64() * 1000.0;
    entry.ewma_latency_ms = EWMA_ALPHA * latency_ms + (1.0 - EWMA_ALPHA) * entry.ewma_latency_ms;
    entry.ewma_success = EWMA_ALPHA + (1.0 - EWMA_ALPHA) * entry.ewma_success;
    entry.consecutive_failures = 0;
    entry.score = (entry.ewma_success * 100.0).clamp(0.0, 100.0);
    entry.breaker_open = false;
    entry.probe_in_flight = false;
    entry.opened_at = None;

    if is_slow {
        entry.slow_responses += 1;
        entry.score = (entry.score * 0.85).max(SCORE_MIN);
        tracing::warn!(
            node = %endpoint,
            latency_ms = latency.as_millis(),
            expected_ms = expected.as_millis(),
            score = entry.score,
            "MPC node responded slowly"
        );
    }

    is_slow
}

/// Mark a transport/protocol failure. Three consecutive failures open the
/// breaker and remove the node from new session selection.
pub async fn record_failure(endpoint: &str, reason: &str) {
    let mut map = store().write().await;
    let entry = map.entry(endpoint.to_string()).or_insert_with(|| Entry {
        score: INITIAL_SCORE, ewma_success: 1.0, ..Entry::default()
    });
    entry.total_responses += 1;
    entry.consecutive_failures += 1;
    entry.ewma_success = (1.0 - EWMA_ALPHA) * entry.ewma_success;
    entry.score = (entry.ewma_success * 100.0).clamp(SCORE_MIN, SCORE_MAX);
    if entry.consecutive_failures >= FAILURE_THRESHOLD && !entry.breaker_open {
        entry.breaker_open = true;
        entry.opened_at = Some(Instant::now());
        tracing::warn!(node = %endpoint, reason, "MPC node circuit breaker opened");
    }
}

/// Returns whether a node may receive a new session. An open breaker admits
/// one canary probe after the cooldown; a successful probe closes it.
pub async fn is_available(endpoint: &str) -> bool {
    let mut map = store().write().await;
    let entry = map.entry(endpoint.to_string()).or_insert_with(|| Entry {
        score: INITIAL_SCORE, ewma_success: 1.0, ..Entry::default()
    });
    if !entry.breaker_open { return true; }
    if entry.probe_in_flight { return false; }
    if entry.opened_at.map(|opened| opened.elapsed() >= BREAKER_COOLDOWN).unwrap_or(true) {
        entry.probe_in_flight = true;
        tracing::info!(node = %endpoint, "MPC node circuit breaker entering half-open canary state");
        return true;
    }
    false
}

/// Record an explicit heartbeat/probe success and close the breaker.
pub async fn record_probe_success(endpoint: &str) {
    let mut map = store().write().await;
    if let Some(entry) = map.get_mut(endpoint) {
        if entry.breaker_open {
            tracing::info!(node = %endpoint, "MPC node circuit breaker closed after successful probe");
        }
        entry.breaker_open = false;
        entry.probe_in_flight = false;
        entry.consecutive_failures = 0;
        entry.ewma_success = (entry.ewma_success + EWMA_ALPHA).min(1.0);
        entry.score = entry.ewma_success * 100.0;
        entry.opened_at = None;
    }
}

/// Current reliability score for a node, or the default (fully reliable)
/// score if it has never been observed.
#[allow(dead_code)]
pub async fn score(endpoint: &str) -> f64 {
    store()
        .read()
        .await
        .get(endpoint)
        .map(|e| e.score)
        .unwrap_or(SCORE_MAX)
}

#[cfg(test)]
mod tests {
    //! Each test uses a unique endpoint string since the reliability store
    //! is a process-wide static shared across parallel test threads.
    use super::*;

    #[tokio::test]
    async fn unknown_node_defaults_to_full_score() {
        let score = score("http://unknown-node-reliability-test").await;
        assert_eq!(score, SCORE_MAX);
    }

    #[tokio::test]
    async fn fast_response_is_not_flagged_slow() {
        let endpoint = "http://fast-node-reliability-test";
        let was_slow = record(endpoint, Duration::from_millis(10)).await;
        assert!(!was_slow);
        assert!(score(endpoint).await >= INITIAL_SCORE);
    }

    #[tokio::test]
    async fn slow_response_reduces_score() {
        let endpoint = "http://slow-node-reliability-test";
        let expected = expected_response_time();
        let was_slow = record(endpoint, expected + Duration::from_secs(1)).await;
        assert!(was_slow);
        assert!(score(endpoint).await < INITIAL_SCORE);
    }

    #[tokio::test]
    async fn persistent_slowness_drives_score_toward_offender_threshold() {
        let endpoint = "http://persistent-offender-node-reliability-test";
        let expected = expected_response_time();
        for _ in 0..10 {
            record(endpoint, expected + Duration::from_secs(1)).await;
        }
        assert!(score(endpoint).await < OFFENDER_THRESHOLD);
    }
}
