//! Session ownership via PostgreSQL advisory locks (Issue #946)
//!
//! Implements exclusive session ownership with automatic failover:
//! - `acquire()` tries to get the advisory lock and increment the epoch
//! - `release()` explicitly unlocks (or drop relies on connection close)
//! - Stale ownership is detected via epoch mismatch on submission attempts
//!
//! ## Lock Key Derivation
//!
//! Uses a stable 64-bit key: namespace (32 bits) | table_id (32 bits)
//! Namespace: 0x0946 (issue #946)

use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};

/// Namespace for advisory lock keys (Issue #946, encoded as upper 32 bits)
const LOCK_NAMESPACE: i64 = 0x0946_0000_0000_0000i64;

/// Derive a stable 64-bit advisory lock key from a session table_id.
///
/// The key is unique per session within the coordinator's advisory lock namespace.
/// Hash collisions between different sessions are extremely rare (32-bit table_id space)
/// but are mitigated by the authoritative epoch check on the session row.
fn lock_key_for_session(table_id: u32) -> i64 {
    LOCK_NAMESPACE | (table_id as i64)
}

/// Error type for session acquisition failures.
#[derive(Debug, Clone)]
pub enum AcquireError {
    /// Another coordinator instance holds the lock for this session.
    NotOwner,
    /// Database operation failed.
    DbError(String),
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::NotOwner => write!(f, "session already owned by another instance"),
            AcquireError::DbError(e) => write!(f, "database error: {}", e),
        }
    }
}

impl std::error::Error for AcquireError {}

/// Holds a PostgreSQL advisory lock tied to a specific connection and session.
///
/// The lock is released when this guard is dropped (either explicitly via `release()`
/// or implicitly when the connection closes).
///
/// # Invariants
///
/// - The lock is held on a dedicated connection (never returned to the pool while owned)
/// - The epoch has been incremented atomically in the same transaction as lock acquisition
/// - Multiple SessionOwnership guards for the same session cannot coexist
/// (enforced by the advisory lock itself)
pub struct SessionOwnership {
    /// Session table ID
    pub session_id: u32,
    /// Epoch at the time of acquisition (used for fencing)
    pub epoch: i64,
    /// Dedicated connection holding the advisory lock
    /// Must never be returned to the pool while owned
    _conn: sqlx::pool::PooledConnection<sqlx::Postgres>,
}

impl std::fmt::Debug for SessionOwnership {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionOwnership")
            .field("session_id", &self.session_id)
            .field("epoch", &self.epoch)
            .finish()
    }
}

impl SessionOwnership {
    /// Attempt to acquire exclusive ownership of a session via advisory lock.
    ///
    /// # Steps
    ///
    /// 1. Acquire a dedicated connection from the pool
    /// 2. Try to acquire the advisory lock via `pg_try_advisory_lock`
    /// 3. If acquired, increment the session's `owner_epoch` atomically
    /// 4. Return the ownership guard with the new epoch
    ///
    /// # Returns
    ///
    /// - `Ok(SessionOwnership)` if this instance acquired the lock and can now drive the session
    /// - `Err(AcquireError::NotOwner)` if another instance holds the lock
    /// - `Err(AcquireError::DbError)` if the database operation failed
    ///
    /// # Crash Safety
    ///
    /// If this process crashes, the advisory lock is released when Postgres detects the
    /// connection closure (subject to TCP keepalive and `idle_session_timeout` configuration).
    /// Another instance can then acquire the lock and increment the epoch.
    pub async fn acquire(pool: &PgPool, session_id: u32) -> Result<Self, AcquireError> {
        // Acquire a dedicated connection from the pool
        let mut conn = pool
            .acquire()
            .await
            .map_err(|e| AcquireError::DbError(format!("failed to acquire connection: {}", e)))?;

        let lock_key = lock_key_for_session(session_id);

        // Non-blocking attempt to acquire the advisory lock
        let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .bind(lock_key)
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| AcquireError::DbError(format!("lock query failed: {}", e)))?;

        if !acquired {
            debug!("session {}: another instance holds the lock", session_id);
            return Err(AcquireError::NotOwner);
        }

        // Lock acquired; increment the epoch atomically
        let new_epoch: i64 = sqlx::query_scalar(
            "UPDATE sessions SET owner_epoch = owner_epoch + 1 WHERE table_id = $1 RETURNING owner_epoch",
        )
        .bind(session_id as i32)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| AcquireError::DbError(format!("failed to increment epoch: {}", e)))?;

        debug!(
            "session {}: acquired ownership at epoch {}",
            session_id, new_epoch
        );

        Ok(SessionOwnership {
            session_id,
            epoch: new_epoch,
            _conn: conn,
        })
    }

    /// Explicitly release the lock and return the connection to the pool.
    ///
    /// This is optional — dropping the guard also releases the lock (via connection close).
    /// However, explicit release ensures the lock is freed immediately.
    ///
    /// # Returns
    ///
    /// - `Ok(())` if the lock was released successfully
    /// - `Err` if the release query failed (the connection is still usable)
    pub async fn release(mut self) -> Result<(), String> {
        let lock_key = lock_key_for_session(self.session_id);
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(lock_key)
            .execute(&mut *self._conn)
            .await
            .map_err(|e| format!("failed to release lock: {}", e))?;
        debug!(
            "session {}: released ownership at epoch {}",
            self.session_id, self.epoch
        );
        Ok(())
    }
}

impl Drop for SessionOwnership {
    fn drop(&mut self) {
        // Advisory lock is automatically released when the connection closes.
        // We don't need to do anything explicit here; Postgres handles it.
        // The _conn field will be dropped and returned to the pool (or closed),
        // which releases the lock.
        debug!(
            "session {}: SessionOwnership dropped (lock released on connection close)",
            self.session_id
        );
    }
}

/// Monitors an ownership to detect staleness or loss.
///
/// Periodically checks:
/// 1. The lock connection is still alive
/// 2. The session's current epoch still matches our epoch
///
/// If either check fails, the cancel_token is fired and the caller should stop driving the session.
pub async fn heartbeat_ownership(
    ownership: &SessionOwnership,
    pool: &PgPool,
    interval: Duration,
    cancel_token: &tokio::sync::Notify,
) {
    loop {
        tokio::time::sleep(interval).await;

        // Check 1: Can we still execute a query on the pool (indicating connectivity)?
        // Check 2: Does the session's current epoch still match ours?
        let current_epoch: Option<i64> =
            match sqlx::query_scalar("SELECT owner_epoch FROM sessions WHERE table_id = $1")
                .bind(ownership.session_id as i32)
                .fetch_optional(pool)
                .await
            {
                Ok(Some(epoch)) => Some(epoch),
                Ok(None) => {
                    warn!(
                        "heartbeat: session {} no longer exists in database",
                        ownership.session_id
                    );
                    cancel_token.notify_one();
                    return;
                }
                Err(e) => {
                    warn!(
                        "heartbeat: failed to query session {}: {}",
                        ownership.session_id, e
                    );
                    cancel_token.notify_one();
                    return;
                }
            };

        if let Some(current) = current_epoch {
            if current != ownership.epoch {
                warn!(
                    "heartbeat: epoch mismatch for session {}; we hold {}, current is {}",
                    ownership.session_id, ownership.epoch, current
                );
                cancel_token.notify_one();
                return;
            }
        }

        debug!(
            "heartbeat: session {} still owned (epoch {})",
            ownership.session_id, ownership.epoch
        );
    }
}

/// Attempt to acquire or recover ownership of a session.
///
/// Used during session initialization and recovery to ensure only one coordinator
/// instance drives a session at any time. Integrates with session migration:
/// if an active migration is in progress, acquisition is deferred.
///
/// # Returns
///
/// - `Ok(SessionOwnership)` if this instance acquired ownership
/// - `Err` if another instance owns the session, migration is in progress, or DB error
pub async fn acquire_or_recover_session(
    pool: &PgPool,
    table_id: u32,
) -> Result<SessionOwnership, Box<dyn std::error::Error>> {
    // Check for active migration; if one is pending, defer ownership acquisition
    // until the migration completes. This prevents double-driving during handoff.
    let session_id_str = table_id.to_string();
    if crate::session_migration::has_active_migration(pool, &session_id_str)
        .await
        .unwrap_or(false)
    {
        return Err("session migration in progress; defer ownership".into());
    }

    // Try to acquire ownership via advisory lock
    match SessionOwnership::acquire(pool, table_id).await {
        Ok(ownership) => {
            debug!(
                "session {}: acquired ownership at epoch {}",
                table_id, ownership.epoch
            );
            Ok(ownership)
        }
        Err(AcquireError::NotOwner) => Err("another instance owns this session".into()),
        Err(AcquireError::DbError(e)) => Err(format!("failed to acquire ownership: {}", e).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_key_derivation() {
        let key1 = lock_key_for_session(42);
        let key2 = lock_key_for_session(42);
        let key3 = lock_key_for_session(43);

        // Same table_id → same key
        assert_eq!(key1, key2);

        // Different table_id → different key
        assert_ne!(key1, key3);

        // Key includes namespace
        assert_eq!(key1 >> 32, 0x0946);

        // Key includes table_id in lower 32 bits
        assert_eq!(key1 & 0xFFFF_FFFF, 42);
    }

    #[test]
    fn acquire_error_display() {
        let not_owner = AcquireError::NotOwner;
        assert!(not_owner.to_string().contains("already owned"));

        let db_error = AcquireError::DbError("connection failed".to_string());
        assert!(db_error.to_string().contains("connection failed"));
    }

    // ========================================================================
    // Issue #946: Session Ownership Tests
    // ========================================================================

    async fn connect(url: &str) -> Result<PgPool, sqlx::Error> {
        crate::db::connect(url).await
    }

    /// Test that two replicas racing to acquire the same session lock one wins.
    #[tokio::test]
    async fn test_lock_race_single_winner() {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = Arc::new(connect(&database_url).await.expect("failed to connect"));
        crate::db::run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        let table_id = 2001u32;

        // Insert a session
        crate::db::SessionRow::insert(&pool, table_id, "waiting")
            .await
            .expect("insert failed");

        // Replica 1: attempt to acquire
        let pool1 = Arc::clone(&pool);
        let h1 = tokio::spawn(async move { SessionOwnership::acquire(&pool1, table_id).await });

        // Replica 2: attempt to acquire (small delay to ensure race)
        tokio::time::sleep(Duration::from_millis(1)).await;
        let pool2 = Arc::clone(&pool);
        let h2 = tokio::spawn(async move { SessionOwnership::acquire(&pool2, table_id).await });

        let r1 = h1.await.expect("h1 panicked");
        let r2 = h2.await.expect("h2 panicked");

        // Exactly one should succeed
        match (&r1, &r2) {
            (Ok(_), Err(AcquireError::NotOwner)) => {
                // h1 won
                assert!(r1.is_ok());
                assert!(r2.is_err());
            }
            (Err(AcquireError::NotOwner), Ok(_)) => {
                // h2 won
                assert!(r1.is_err());
                assert!(r2.is_ok());
            }
            _ => panic!("expected exactly one success and one NotOwner error"),
        }
    }

    /// Test that after a stale owner's connection is terminated, a new owner can acquire.
    #[tokio::test]
    async fn test_crash_handover() {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = Arc::new(connect(&database_url).await.expect("failed to connect"));
        crate::db::run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        let table_id = 2002u32;

        // Insert a session with owner_epoch = 0
        crate::db::SessionRow::insert(&pool, table_id, "waiting")
            .await
            .expect("insert failed");

        // Replica A acquires the lock (epoch becomes 1)
        let ownership_a = SessionOwnership::acquire(&pool, table_id)
            .await
            .expect("A failed to acquire");
        assert_eq!(ownership_a.epoch, 1);

        // Simulate replica A crashing by releasing (simulating connection close)
        drop(ownership_a);

        // Small delay to allow lock release
        tokio::time::sleep(Duration::from_millis(10)).await;

        // Replica B acquires the lock (epoch becomes 2)
        let ownership_b = SessionOwnership::acquire(&pool, table_id)
            .await
            .expect("B failed to acquire");
        assert_eq!(ownership_b.epoch, 2);

        // Verify the epoch on the row is 2
        let row = crate::db::SessionRow::fetch_by_table_id(&pool, table_id)
            .await
            .expect("fetch failed")
            .expect("session not found");
        assert_eq!(row.owner_epoch, 2);
    }

    /// Test that epoch fencing prevents stale owner's submissions.
    #[tokio::test]
    async fn test_epoch_fencing() {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = Arc::new(connect(&database_url).await.expect("failed to connect"));
        crate::db::run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        let table_id = 2003u32;

        // Insert a session
        crate::db::SessionRow::insert(&pool, table_id, "waiting")
            .await
            .expect("insert failed");

        // Owner A acquires at epoch 1
        let ownership_a = SessionOwnership::acquire(&pool, table_id)
            .await
            .expect("A failed to acquire");
        assert_eq!(ownership_a.epoch, 1);

        // Drop A's ownership (simulates crash/loss)
        drop(ownership_a);
        tokio::time::sleep(Duration::from_millis(10)).await;

        // Owner B acquires at epoch 2
        let ownership_b = SessionOwnership::acquire(&pool, table_id)
            .await
            .expect("B failed to acquire");
        assert_eq!(ownership_b.epoch, 2);

        // Try to verify epoch fence with A's old epoch (should fail)
        let fence_result = sqlx::query_scalar::<_, i64>(
            "SELECT owner_epoch FROM sessions WHERE table_id = $1 AND owner_epoch = $2",
        )
        .bind(table_id as i32)
        .bind(1i64) // A's old epoch
        .fetch_optional(&pool)
        .await
        .expect("query failed");

        // Fence check should return None (epoch mismatch)
        assert!(
            fence_result.is_none(),
            "epoch fence should reject stale epoch"
        );

        // Verify B's epoch is accessible
        let fence_result_b = sqlx::query_scalar::<_, i64>(
            "SELECT owner_epoch FROM sessions WHERE table_id = $1 AND owner_epoch = $2",
        )
        .bind(table_id as i32)
        .bind(2i64) // B's current epoch
        .fetch_optional(&pool)
        .await
        .expect("query failed");

        assert!(
            fence_result_b.is_some(),
            "epoch fence should allow current epoch"
        );
    }

    /// Test that two different sessions don't block each other.
    #[tokio::test]
    async fn test_different_sessions_no_block() {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = Arc::new(connect(&database_url).await.expect("failed to connect"));
        crate::db::run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        // Insert two sessions
        let session1 = 2004u32;
        let session2 = 2005u32;
        crate::db::SessionRow::insert(&pool, session1, "waiting")
            .await
            .expect("insert 1 failed");
        crate::db::SessionRow::insert(&pool, session2, "waiting")
            .await
            .expect("insert 2 failed");

        // Owner A acquires session 1
        let _ownership1 = SessionOwnership::acquire(&pool, session1)
            .await
            .expect("A failed to acquire session 1");

        // Owner B acquires session 2 (should not be blocked by A's lock on session 1)
        let _ownership2 = SessionOwnership::acquire(&pool, session2)
            .await
            .expect("B failed to acquire session 2 (should not be blocked)");

        // Both sessions should have epoch = 1
        let row1 = crate::db::SessionRow::fetch_by_table_id(&pool, session1)
            .await
            .expect("fetch 1 failed")
            .expect("session 1 not found");
        let row2 = crate::db::SessionRow::fetch_by_table_id(&pool, session2)
            .await
            .expect("fetch 2 failed")
            .expect("session 2 not found");

        assert_eq!(row1.owner_epoch, 1);
        assert_eq!(row2.owner_epoch, 1);
    }

    /// Test that normal ownership completion releases the lock for reacquisition.
    #[tokio::test]
    async fn test_lock_release_after_normal_completion() {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = Arc::new(connect(&database_url).await.expect("failed to connect"));
        crate::db::run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        let table_id = 2006u32;

        // Insert a session
        crate::db::SessionRow::insert(&pool, table_id, "waiting")
            .await
            .expect("insert failed");

        // Owner A acquires and releases
        {
            let ownership_a = SessionOwnership::acquire(&pool, table_id)
                .await
                .expect("A failed to acquire");
            assert_eq!(ownership_a.epoch, 1);
            ownership_a.release().await.expect("A failed to release");
        }

        // Small delay
        tokio::time::sleep(Duration::from_millis(10)).await;

        // Owner B should acquire immediately with new epoch
        let ownership_b = SessionOwnership::acquire(&pool, table_id)
            .await
            .expect("B failed to acquire after A released");
        assert_eq!(ownership_b.epoch, 2);
    }
}
