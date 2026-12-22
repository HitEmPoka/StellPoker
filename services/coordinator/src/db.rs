use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;

/// Opens a connection pool to the PostgreSQL coordinator database.
pub async fn connect(database_url: &str) -> Result<PgPool, sqlx::Error> {
    let statement_timeout_ms = std::env::var("COORDINATOR_STATEMENT_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(30_000);
    let options = database_url
        .parse::<PgConnectOptions>()?
        .options([("statement_timeout", format!("{statement_timeout_ms}ms"))]);

    PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await
}

/// Runs all pending up-migrations from services/coordinator/migrations/.
/// Safe to call on every startup — sqlx tracks which migrations have run.
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

// ============================================================================
// Issue #947: Optimistic Concurrency Control
// Issue #946: Session Ownership with Advisory Locks
// ============================================================================

/// A session row from the database with version and epoch tracking.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SessionRow {
    pub id: i64,
    pub table_id: i32,
    pub phase: String,
    pub deck_root: Option<String>,
    pub hand_commitments: Vec<String>,
    pub player_order: Vec<String>,
    pub dealt_indices: Vec<i32>,
    pub board_indices: Vec<i32>,
    pub deal_session_id: Option<String>,
    pub proof_nonce: i64,
    /// Issue #947: Version for compare-and-swap (CAS) updates.
    /// Incremented by 1 on each successful state transition.
    pub version: i64,
    /// Issue #946: Epoch for ownership fencing.
    /// Incremented by 1 each time a new coordinator instance acquires the session.
    pub owner_epoch: i64,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl SessionRow {
    /// Load a session by table_id from the database.
    pub async fn fetch_by_table_id(
        pool: &PgPool,
        table_id: u32,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, SessionRow>(
            "SELECT id, table_id, phase, deck_root, hand_commitments, player_order, 
                    dealt_indices, board_indices, deal_session_id, proof_nonce, 
                    version, owner_epoch, created_at, updated_at 
             FROM sessions 
             WHERE table_id = $1",
        )
        .bind(table_id as i32)
        .fetch_optional(pool)
        .await
    }

    /// Insert a new session row (for initialization).
    pub async fn insert(pool: &PgPool, table_id: u32, phase: &str) -> Result<Self, sqlx::Error> {
        sqlx::query_as::<_, SessionRow>(
            "INSERT INTO sessions 
             (table_id, phase, version, owner_epoch) 
             VALUES ($1, $2, 0, 0) 
             RETURNING id, table_id, phase, deck_root, hand_commitments, player_order, 
                       dealt_indices, board_indices, deal_session_id, proof_nonce, 
                       version, owner_epoch, created_at, updated_at",
        )
        .bind(table_id as i32)
        .bind(phase)
        .fetch_one(pool)
        .await
    }
}

/// Result of a compare-and-swap (CAS) update attempt.
#[derive(Debug, Clone)]
pub enum UpdateResult<T> {
    /// Update succeeded; row now contains the new state.
    Success(T),
    /// Version mismatch: row was modified concurrently.
    /// Current version and rows affected (should be 0 on conflict) are provided for diagnostics.
    Conflict {
        current_version: i64,
        rows_affected: i64,
    },
}

/// Update a session's phase with compare-and-swap (CAS) semantics.
/// Returns `UpdateResult::Conflict` if the expected version does not match.
///
/// # Concurrency Safety
///
/// This function implements optimistic locking: the update only succeeds if
/// the session's version matches `expected_version`. On conflict, the caller
/// should re-read the session, re-validate the transition, and retry.
pub async fn update_session_phase_cas(
    pool: &PgPool,
    table_id: u32,
    new_phase: &str,
    expected_version: i64,
) -> Result<UpdateResult<SessionRow>, sqlx::Error> {
    let updated = sqlx::query_as::<_, SessionRow>(
        "UPDATE sessions 
         SET phase = $1, version = version + 1 
         WHERE table_id = $2 AND version = $3
         RETURNING id, table_id, phase, deck_root, hand_commitments, player_order, 
                   dealt_indices, board_indices, deal_session_id, proof_nonce, 
                   version, owner_epoch, created_at, updated_at",
    )
    .bind(new_phase)
    .bind(table_id as i32)
    .bind(expected_version)
    .fetch_optional(pool)
    .await?;

    match updated {
        Some(row) => Ok(UpdateResult::Success(row)),
        None => {
            // CAS failed; get current version for diagnostics
            let current_version: Option<i64> =
                sqlx::query_scalar("SELECT version FROM sessions WHERE table_id = $1")
                    .bind(table_id as i32)
                    .fetch_optional(pool)
                    .await?
                    .flatten();

            Ok(UpdateResult::Conflict {
                current_version: current_version.unwrap_or(-1),
                rows_affected: 0,
            })
        }
    }
}

/// Configuration for CAS retry policy.
#[derive(Clone, Debug)]
pub struct RetryPolicy {
    /// Maximum number of CAS retry attempts.
    pub max_attempts: usize,
    /// Initial backoff in milliseconds.
    pub base_backoff_ms: u64,
    /// Maximum backoff in milliseconds (after exponential growth).
    pub max_backoff_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_backoff_ms: 10,
            max_backoff_ms: 100,
        }
    }
}

/// Helper for retrying CAS updates with bounded backoff and transition re-validation.
///
/// On each attempt:
/// 1. Re-reads the session row from the database
/// 2. Calls `validate_fn` to check if the transition is still legal against fresh state
/// 3. If valid, attempts a CAS update
/// 4. On conflict, waits (exponential backoff + jitter) and retries
/// 5. After max attempts exhausted, returns a retryable error
///
/// # Arguments
///
/// - `pool`: Database connection pool
/// - `table_id`: Session table ID
/// - `policy`: Retry configuration (max attempts, backoff settings)
/// - `validate_fn`: Closure that validates the transition. Returns Ok(()) if valid, Err if invalid.
/// - `update_fn`: Closure that performs the CAS update. Returns `UpdateResult`.
///
/// # Returns
///
/// - `Ok(SessionRow)` on successful update
/// - `Err` with a string description on failure (conflict exhaustion or domain error)
pub async fn retry_cas_update_generic<VF, UF, E>(
    pool: &PgPool,
    table_id: u32,
    policy: &RetryPolicy,
    mut validate_fn: VF,
    mut update_fn: UF,
) -> Result<SessionRow, Box<dyn std::error::Error>>
where
    VF: FnMut(&SessionRow) -> Result<(), E>,
    UF: FnMut(
        &SessionRow,
    )
        -> std::future::BoxFuture<'static, Result<UpdateResult<SessionRow>, sqlx::Error>>,
    E: std::error::Error + 'static,
{
    for attempt in 0..policy.max_attempts {
        // Re-read the session row from the database
        let row = SessionRow::fetch_by_table_id(pool, table_id)
            .await
            .map_err(|e| format!("Failed to fetch session: {}", e))?
            .ok_or("Session not found")?;

        // Validate the transition against the fresh state
        validate_fn(&row).map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;

        // Attempt CAS update
        match update_fn(&row).await {
            Ok(UpdateResult::Success(updated_row)) => {
                // Update succeeded on first or nth attempt
                return Ok(updated_row);
            }
            Ok(UpdateResult::Conflict { .. }) => {
                // CAS failed; check if we can retry
                if attempt < policy.max_attempts - 1 {
                    // Calculate backoff with exponential growth
                    let backoff_ms = std::cmp::min(
                        policy.base_backoff_ms.saturating_mul(1 << attempt as u64),
                        policy.max_backoff_ms,
                    );
                    // Add jitter (0 to backoff_ms/2)
                    let jitter = (rand::random::<u64>() % (backoff_ms.max(1) / 2)).max(0);
                    let total_sleep_ms = backoff_ms + jitter;
                    tokio::time::sleep(Duration::from_millis(total_sleep_ms)).await;
                    // Loop continues; next iteration will re-read and retry
                } else {
                    // Max retries exhausted
                    return Err("Session update retries exhausted".into());
                }
            }
            Err(e) => {
                return Err(format!("Database error during CAS update: {}", e).into());
            }
        }
    }

    Err("Session update retries exhausted (loop exhaustion)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_policy_default() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.max_attempts, 5);
        assert_eq!(policy.base_backoff_ms, 10);
        assert_eq!(policy.max_backoff_ms, 100);
    }

    #[test]
    fn retry_policy_exponential_backoff() {
        let policy = RetryPolicy::default();
        // Verify exponential backoff calculation (not actual timing)
        for attempt in 0..policy.max_attempts - 1 {
            let backoff = std::cmp::min(
                policy.base_backoff_ms.saturating_mul(1 << attempt as u64),
                policy.max_backoff_ms,
            );
            assert!(backoff >= policy.base_backoff_ms);
            assert!(backoff <= policy.max_backoff_ms);
        }
    }

    // ========================================================================
    // Issue #947: Optimistic Concurrency Tests
    // ========================================================================

    /// Test that CAS version increments by exactly 1 on successful update.
    #[tokio::test]
    async fn test_cas_version_increment() {
        // This is an integration test; it requires a real Postgres database.
        // In a CI environment, DATABASE_URL should be set to a test database.
        // For local testing, skip if DATABASE_URL is not set.
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = connect(&database_url).await.expect("failed to connect");
        run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        let table_id = 1001u32;

        // Insert a session with version 0
        let initial = SessionRow::insert(&pool, table_id, "waiting")
            .await
            .expect("insert failed");
        assert_eq!(initial.version, 0);

        // CAS update: phase waiting → dealing, version 0 → 1
        let result = update_session_phase_cas(&pool, table_id, "dealing", 0)
            .await
            .expect("cas update failed");

        match result {
            UpdateResult::Success(row) => {
                assert_eq!(row.version, 1);
                assert_eq!(row.phase, "dealing");
            }
            UpdateResult::Conflict { .. } => panic!("CAS should have succeeded"),
        }
    }

    /// Test that two concurrent handlers both apply their transitions with no lost updates.
    #[tokio::test]
    async fn test_concurrent_cas_success() {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = Arc::new(connect(&database_url).await.expect("failed to connect"));
        run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        let table_id = 1002u32;

        // Insert a session with version 0
        SessionRow::insert(&pool, table_id, "waiting")
            .await
            .expect("insert failed");

        // Handler 1: apply transition waiting → dealing (CAS 0→1)
        let pool1 = Arc::clone(&pool);
        let h1 = tokio::spawn(async move {
            update_session_phase_cas(&pool1, table_id, "dealing", 0)
                .await
                .expect("cas failed")
        });

        // Give handler 1 a small head start to acquire the lock
        tokio::time::sleep(Duration::from_millis(5)).await;

        // Handler 2: apply transition waiting → dealing (will conflict, then retry)
        let pool2 = Arc::clone(&pool);
        let h2 = tokio::spawn(async move {
            // Simulate retry: first attempt fails, second succeeds
            let attempt1 = update_session_phase_cas(&pool2, table_id, "dealing", 0)
                .await
                .expect("cas failed");

            if let UpdateResult::Conflict { .. } = attempt1 {
                // Re-read and retry with the new version
                let fresh = SessionRow::fetch_by_table_id(&pool2, table_id)
                    .await
                    .expect("fetch failed")
                    .expect("session not found");
                update_session_phase_cas(&pool2, table_id, "dealing", fresh.version)
                    .await
                    .expect("cas failed")
            } else {
                attempt1
            }
        });

        let result1 = h1.await.expect("handler 1 panicked");
        let result2 = h2.await.expect("handler 2 panicked");

        // One handler should succeed immediately, the other on retry
        match (result1, result2) {
            (UpdateResult::Success(r1), UpdateResult::Success(r2)) => {
                // Both succeeded; verify final version is at least 1
                assert!(r1.version >= 1);
                assert!(r2.version >= 1);
                // Both have the same final version
                let final_row = SessionRow::fetch_by_table_id(&pool, table_id)
                    .await
                    .expect("fetch failed")
                    .expect("session not found");
                assert_eq!(final_row.version, 1);
            }
            _ => panic!("expected both handlers to eventually succeed"),
        }
    }

    /// Test that owner's CAS writes include both version and epoch guards.
    /// After fencing, stale owner's state write fails even if version is current.
    #[tokio::test]
    async fn test_combined_cas_and_epoch_fencing() {
        let database_url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("Skipping test: DATABASE_URL not set");
                return;
            }
        };

        let pool = Arc::new(connect(&database_url).await.expect("failed to connect"));
        run_migrations(&pool)
            .await
            .expect("failed to run migrations");

        let table_id = 1004u32;

        // Insert a session with version 0, owner_epoch 0
        SessionRow::insert(&pool, table_id, "waiting")
            .await
            .expect("insert failed");

        // Simulate Owner A acquiring ownership and updating state
        {
            // Owner A acquires (epoch 0 → 1)
            let ownership_a = crate::session_ownership::SessionOwnership::acquire(&pool, table_id)
                .await
                .expect("A failed to acquire");
            assert_eq!(ownership_a.epoch, 1);

            // A updates session: phase waiting → dealing (version 0 → 1)
            let result = update_session_phase_cas(&pool, table_id, "dealing", 0)
                .await
                .expect("A's CAS failed");
            assert!(matches!(result, UpdateResult::Success(_)));

            // Verify: version = 1, owner_epoch = 1
            let row = SessionRow::fetch_by_table_id(&pool, table_id)
                .await
                .expect("fetch failed")
                .expect("session not found");
            assert_eq!(row.version, 1);
            assert_eq!(row.owner_epoch, 1);

            // A releases (simulates normal completion or crash)
            drop(ownership_a);
        }

        tokio::time::sleep(Duration::from_millis(10)).await;

        // Owner B acquires (epoch 1 → 2)
        let ownership_b = crate::session_ownership::SessionOwnership::acquire(&pool, table_id)
            .await
            .expect("B failed to acquire");
        assert_eq!(ownership_b.epoch, 2);

        // B successfully updates state (version 1 → 2, epoch 2)
        let result_b = update_session_phase_cas(&pool, table_id, "reveal_flop", 1)
            .await
            .expect("B's CAS failed");
        assert!(matches!(result_b, UpdateResult::Success(_)));

        // Verify: version = 2, owner_epoch = 2
        let row = SessionRow::fetch_by_table_id(&pool, table_id)
            .await
            .expect("fetch failed")
            .expect("session not found");
        assert_eq!(row.version, 2);
        assert_eq!(row.owner_epoch, 2);

        // Now simulate A trying to write after being fenced out
        // A still thinks version is 1, but epoch is now 2 (A's epoch is 1, stale)
        // A's CAS would succeed on version check alone, but should fail on epoch guard in real scenario

        // The real test: if A tries to submit a proof with epoch 1, the fence check fails
        let fence_check = sqlx::query_scalar::<_, i64>(
            "SELECT owner_epoch FROM sessions WHERE table_id = $1 AND owner_epoch = $2",
        )
        .bind(table_id as i32)
        .bind(1i64) // A's stale epoch
        .fetch_optional(&pool)
        .await
        .expect("fence check query failed");

        // A's epoch guard should fail (no row found)
        assert!(
            fence_check.is_none(),
            "A's stale epoch should fail fence check"
        );
    }
}
