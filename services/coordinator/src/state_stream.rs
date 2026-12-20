//! Sequenced game-state stream with resume-by-replay (Issue #939).
//!
//! Every frame published on a table's `/state/ws` channel gets a per-table,
//! strictly increasing `seq` plus the stream `epoch`. The last
//! [`REPLAY_CAPACITY`] frames are kept in memory so a client that reconnects
//! with `?after_seq=<n>&epoch=<e>` receives exactly the frames it missed, in
//! order, instead of refetching full state and racing newer events.
//!
//! When the requested frames are no longer buffered (the client was away too
//! long), the epoch differs (the coordinator restarted, so sequence numbers
//! started over) or the cursor is ahead of the stream, the server answers with
//! a full snapshot frame (`"type":"snapshot"`) carrying the current `seq`;
//! the client resets its cursor to it.
//!
//! Publishing and subscribing both happen under the table's log lock, so a
//! subscriber sees every frame with `seq` greater than its replay/snapshot
//! point exactly once, and never one at or below it.

use serde_json::{Map, Value};
use std::collections::VecDeque;

/// Frames retained per table for replay on reconnect.
pub const REPLAY_CAPACITY: usize = 256;

/// What a (re)connecting client should be sent before live frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumePlan {
    /// Replay these already-framed messages (oldest first); may be empty.
    Replay(Vec<String>),
    /// The client cannot catch up from the buffer; send a snapshot at `seq`.
    Snapshot { seq: u64 },
}

/// Why a resume request fell back to a snapshot (for logs/metrics).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotReason {
    /// No cursor supplied (first connect).
    NoCursor,
    /// Cursor from a different stream epoch (coordinator restart).
    EpochMismatch,
    /// Frames after the cursor have been evicted from the buffer.
    Evicted,
    /// Cursor is ahead of anything this stream has published.
    AheadOfStream,
}

/// Per-table sequenced frame log.
#[derive(Debug)]
pub struct TableEventLog {
    epoch: String,
    last_seq: u64,
    frames: VecDeque<(u64, String)>,
    capacity: usize,
}

impl TableEventLog {
    pub fn new(epoch: impl Into<String>) -> Self {
        Self::with_capacity(epoch, REPLAY_CAPACITY)
    }

    pub fn with_capacity(epoch: impl Into<String>, capacity: usize) -> Self {
        Self {
            epoch: epoch.into(),
            last_seq: 0,
            frames: VecDeque::with_capacity(capacity.min(REPLAY_CAPACITY)),
            capacity: capacity.max(1),
        }
    }

    /// Sequence number of the most recently published frame (0 = none yet).
    #[cfg(test)]
    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    /// Assigns the next sequence number to `payload` (a JSON object), stores
    /// the framed message for replay and returns it ready to broadcast.
    /// Non-object payloads are wrapped as `{"data": …}`.
    pub fn publish(&mut self, payload: Value) -> String {
        self.last_seq += 1;
        let framed = frame(payload, self.last_seq, &self.epoch, None);
        if self.frames.len() == self.capacity {
            self.frames.pop_front();
        }
        self.frames.push_back((self.last_seq, framed.clone()));
        framed
    }

    /// Decides how to bring a client from `after_seq` (in `epoch`) up to date.
    pub fn resume(
        &self,
        after_seq: Option<u64>,
        epoch: Option<&str>,
    ) -> (ResumePlan, Option<SnapshotReason>) {
        let snapshot = |reason| (ResumePlan::Snapshot { seq: self.last_seq }, Some(reason));
        let Some(after) = after_seq else {
            return snapshot(SnapshotReason::NoCursor);
        };
        if epoch != Some(self.epoch.as_str()) {
            return snapshot(SnapshotReason::EpochMismatch);
        }
        if after > self.last_seq {
            return snapshot(SnapshotReason::AheadOfStream);
        }
        if after == self.last_seq {
            return (ResumePlan::Replay(Vec::new()), None);
        }
        // Everything after `after` must still be buffered.
        let oldest = self
            .frames
            .front()
            .map(|(seq, _)| *seq)
            .unwrap_or(self.last_seq + 1);
        if after + 1 < oldest {
            return snapshot(SnapshotReason::Evicted);
        }
        let missed = self
            .frames
            .iter()
            .filter(|(seq, _)| *seq > after)
            .map(|(_, f)| f.clone())
            .collect();
        (ResumePlan::Replay(missed), None)
    }

    /// Frames a full-state snapshot at the current sequence number.
    pub fn snapshot_frame(&self, payload: Value) -> String {
        frame(payload, self.last_seq, &self.epoch, Some("snapshot"))
    }
}

fn frame(payload: Value, seq: u64, epoch: &str, kind: Option<&str>) -> String {
    let mut object = match payload {
        Value::Object(map) => map,
        other => {
            let mut map = Map::new();
            map.insert("data".into(), other);
            map
        }
    };
    object.insert("seq".into(), Value::from(seq));
    object.insert("epoch".into(), Value::from(epoch));
    if let Some(kind) = kind {
        object.insert("type".into(), Value::from(kind));
    }
    Value::Object(object).to_string()
}

/// Parses the optional `after_seq` / `epoch` resume query parameters.
pub fn parse_resume_params(
    params: &std::collections::HashMap<String, String>,
) -> (Option<u64>, Option<String>) {
    let after_seq = params.get("after_seq").and_then(|s| s.parse::<u64>().ok());
    let epoch = params
        .get("epoch")
        .filter(|e| !e.is_empty() && e.len() <= 64)
        .cloned();
    (after_seq, epoch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn seq_of(frame: &str) -> u64 {
        serde_json::from_str::<Value>(frame).unwrap()["seq"]
            .as_u64()
            .unwrap()
    }

    #[test]
    fn publish_assigns_monotonic_sequence_numbers_and_epoch() {
        let mut log = TableEventLog::new("e1");
        let a = log.publish(json!({"phase": "preflop"}));
        let b = log.publish(json!({"phase": "flop"}));
        let va: Value = serde_json::from_str(&a).unwrap();
        assert_eq!(va["seq"], 1);
        assert_eq!(va["epoch"], "e1");
        assert_eq!(va["phase"], "preflop");
        assert_eq!(seq_of(&b), 2);
        assert_eq!(log.last_seq(), 2);
    }

    #[test]
    fn non_object_payloads_are_wrapped() {
        let mut log = TableEventLog::new("e");
        let v: Value = serde_json::from_str(&log.publish(json!(5))).unwrap();
        assert_eq!(v["data"], 5);
        assert_eq!(v["seq"], 1);
    }

    #[test]
    fn resume_replays_exactly_the_missed_frames_in_order() {
        let mut log = TableEventLog::new("e");
        for i in 0..5 {
            log.publish(json!({ "i": i }));
        }
        let (plan, reason) = log.resume(Some(2), Some("e"));
        assert_eq!(reason, None);
        let ResumePlan::Replay(frames) = plan else {
            panic!("expected replay")
        };
        assert_eq!(
            frames.iter().map(|f| seq_of(f)).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
    }

    #[test]
    fn resume_at_head_replays_nothing() {
        let mut log = TableEventLog::new("e");
        log.publish(json!({}));
        assert_eq!(
            log.resume(Some(1), Some("e")),
            (ResumePlan::Replay(vec![]), None)
        );
    }

    #[test]
    fn evicted_frames_fall_back_to_a_snapshot() {
        let mut log = TableEventLog::with_capacity("e", 3);
        for _ in 0..10 {
            log.publish(json!({}));
        }
        // Buffer holds 8, 9, 10: a client at 7 can still catch up, one at 6 cannot.
        assert!(
            matches!(log.resume(Some(7), Some("e")).0, ResumePlan::Replay(ref f) if f.len() == 3)
        );
        assert_eq!(
            log.resume(Some(6), Some("e")),
            (
                ResumePlan::Snapshot { seq: 10 },
                Some(SnapshotReason::Evicted)
            )
        );
    }

    #[test]
    fn epoch_mismatch_missing_cursor_and_future_cursor_get_snapshots() {
        let mut log = TableEventLog::new("current");
        log.publish(json!({}));
        assert_eq!(
            log.resume(Some(1), Some("old")).1,
            Some(SnapshotReason::EpochMismatch)
        );
        assert_eq!(
            log.resume(Some(1), None).1,
            Some(SnapshotReason::EpochMismatch)
        );
        assert_eq!(
            log.resume(None, Some("current")).1,
            Some(SnapshotReason::NoCursor)
        );
        assert_eq!(
            log.resume(Some(9), Some("current")).1,
            Some(SnapshotReason::AheadOfStream)
        );
    }

    #[test]
    fn snapshot_frame_carries_type_and_current_seq() {
        let mut log = TableEventLog::new("e");
        log.publish(json!({}));
        log.publish(json!({}));
        let v: Value = serde_json::from_str(&log.snapshot_frame(json!({"phase": "turn"}))).unwrap();
        assert_eq!(v["type"], "snapshot");
        assert_eq!(v["seq"], 2);
        assert_eq!(v["epoch"], "e");
        assert_eq!(v["phase"], "turn");
    }

    #[test]
    fn parses_resume_params_defensively() {
        let mut p = std::collections::HashMap::new();
        p.insert("after_seq".to_string(), "42".to_string());
        p.insert("epoch".to_string(), "abc".to_string());
        assert_eq!(parse_resume_params(&p), (Some(42), Some("abc".to_string())));
        p.insert("after_seq".to_string(), "-1".to_string());
        p.insert("epoch".to_string(), "x".repeat(65));
        assert_eq!(parse_resume_params(&p), (None, None));
    }
}
