//! Durable cross-replica transaction-sequence coordination (Issue #954).
//!
//! Stellar's CLI reads an account sequence immediately before submission. A
//! shared SQLite lease serializes that read/submit window across replicas and
//! expires abandoned leases after a ledger-based TTL.

use rusqlite::{params, Connection, Result as SqliteResult};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_LEASE_LEDGERS: u32 = 8;

pub struct SequenceAllocator {
    conn: Connection,
    replica_id: String,
}

#[derive(Clone, Debug)]
pub struct SequenceLease {
    pub account: String,
    pub start_sequence: i64,
    pub count: u32,
    pub expires_at_ledger: u32,
}

impl SequenceAllocator {
    pub fn open(path: &str, replica_id: impl Into<String>) -> SqliteResult<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS stellar_sequence_reservations (
                account TEXT NOT NULL,
                start_sequence INTEGER NOT NULL,
                count INTEGER NOT NULL,
                replica_id TEXT NOT NULL,
                expires_at_ledger INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (account, start_sequence)
            );
            CREATE INDEX IF NOT EXISTS idx_sequence_reservations_expiry
                ON stellar_sequence_reservations (account, expires_at_ledger);",
        )?;
        Ok(Self { conn, replica_id: replica_id.into() })
    }

    /// Reserve a non-overlapping range. Expired reservations are reclaimed
    /// before allocating the next range, so a crashed replica cannot strand
    /// sequence numbers forever.
    pub fn reserve(
        &mut self,
        account: &str,
        current_sequence: i64,
        current_ledger: u32,
        count: u32,
    ) -> SqliteResult<SequenceLease> {
        let count = count.max(1);
        let expiry = current_ledger.saturating_add(
            std::env::var("STELLAR_SEQUENCE_LEASE_LEDGERS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(DEFAULT_LEASE_LEDGERS),
        );
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM stellar_sequence_reservations
              WHERE account = ? AND expires_at_ledger <= ?",
            params![account, current_ledger],
        )?;
        let high_water: Option<i64> = tx
            .query_row(
                "SELECT MAX(start_sequence + count) FROM stellar_sequence_reservations WHERE account = ?",
                params![account],
                |row| row.get(0),
            )?;
        let start = current_sequence.max(high_water.unwrap_or(current_sequence));
        tx.execute(
            "INSERT INTO stellar_sequence_reservations
                (account, start_sequence, count, replica_id, expires_at_ledger, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
            params![account, start, count, self.replica_id, expiry, unix_now()],
        )?;
        tx.commit()?;
        Ok(SequenceLease { account: account.to_string(), start_sequence: start, count, expires_at_ledger: expiry })
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}
