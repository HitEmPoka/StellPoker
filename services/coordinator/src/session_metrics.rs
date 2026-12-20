//! Metrics for session state management (Issues #946, #947)
//!
//! Tracks:
//! - CAS conflicts (optimistic concurrency failures)
//! - Retry exhaustion (CAS retry cap exceeded)
//! - Epoch fence rejections (stale ownership detected)

use prometheus::{IntCounterVec, Opts, Registry};

#[derive(Clone, Debug)]
pub struct SessionUpdateMetrics {
    /// Counter: CAS conflicts per session.
    /// Labels: ["table_id"]
    /// Incremented each time a CAS update fails due to version mismatch.
    pub conflicts_total: IntCounterVec,

    /// Counter: CAS retry exhaustion per session.
    /// Labels: ["table_id"]
    /// Incremented when a handler gives up after max retry attempts.
    pub retries_exhausted_total: IntCounterVec,

    /// Counter: Epoch fence rejections per session.
    /// Labels: ["table_id"]
    /// Incremented when a proof/MPC message is rejected due to stale ownership.
    pub epoch_fence_rejections_total: IntCounterVec,
}

impl SessionUpdateMetrics {
    /// Create and register session metrics with the given Prometheus registry.
    pub fn new(registry: &Registry) -> Result<Self, Box<dyn std::error::Error>> {
        let conflicts = IntCounterVec::new(
            Opts::new(
                "session_update_conflicts_total",
                "Total CAS conflicts in session state updates",
            ),
            &["table_id"],
        )?;

        let retries_exhausted = IntCounterVec::new(
            Opts::new(
                "session_update_retries_exhausted_total",
                "Total times session update retries were exhausted",
            ),
            &["table_id"],
        )?;

        let epoch_fence_rejections = IntCounterVec::new(
            Opts::new(
                "session_ownership_epoch_fence_rejections_total",
                "Total proof/MPC submissions rejected by epoch fence check",
            ),
            &["table_id"],
        )?;

        registry.register(Box::new(conflicts.clone()))?;
        registry.register(Box::new(retries_exhausted.clone()))?;
        registry.register(Box::new(epoch_fence_rejections.clone()))?;

        Ok(Self {
            conflicts_total: conflicts,
            retries_exhausted_total: retries_exhausted,
            epoch_fence_rejections_total: epoch_fence_rejections,
        })
    }

    /// Record a CAS conflict for a session.
    pub fn record_conflict(&self, table_id: u32) {
        self.conflicts_total
            .with_label_values(&[&table_id.to_string()])
            .inc();
    }

    /// Record retry exhaustion for a session.
    pub fn record_retries_exhausted(&self, table_id: u32) {
        self.retries_exhausted_total
            .with_label_values(&[&table_id.to_string()])
            .inc();
    }

    /// Record an epoch fence rejection for a session.
    pub fn record_epoch_fence_rejection(&self, table_id: u32) {
        self.epoch_fence_rejections_total
            .with_label_values(&[&table_id.to_string()])
            .inc();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_creation() {
        let registry = Registry::new();
        let metrics = SessionUpdateMetrics::new(&registry).expect("failed to create metrics");

        // Record some events
        metrics.record_conflict(42);
        metrics.record_conflict(42);
        metrics.record_retries_exhausted(42);
        metrics.record_epoch_fence_rejection(99);

        // Verify counters (we don't have direct access to values, but creation succeeds)
        assert!(!metrics.conflicts_total.collect().is_empty());
        assert!(!metrics.retries_exhausted_total.collect().is_empty());
        assert!(!metrics.epoch_fence_rejections_total.collect().is_empty());
    }
}
