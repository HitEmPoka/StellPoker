# MPC Coordinator Service

This service orchestrates the MPC committee for game proving and card shuffling.

## Hot Reload

Install `cargo-watch` once:

```bash
cargo install cargo-watch
```

Run the coordinator with Rust hot reload from the repository root:

```bash
./scripts/dev-coordinator-watch.sh
```

The watcher recompiles and restarts `cargo run -p coordinator` when coordinator
Rust sources, migrations, or Cargo manifests change. During hot reload the
coordinator writes table sessions and lobby assignments to
`.tmp/coordinator-hot-reload.json` every few seconds and restores that snapshot
on restart. Persistent chain state is still rehydrated from Soroban when a
session is missing from memory.

## Safety checks

| Variable | Default | Effect |
|---|---|---|
| `SOROBAN_PRESIMULATE` | `true` | Simulate each state-changing `stellar contract invoke` with `--send no`, and submit only if the simulation succeeds. Failed simulations are logged and never submitted. Read-only calls (`get_*`, `is_*`, `has_*`) skip this step. See `src/soroban/simulation.rs`. |
| `SOROBAN_SIMULATION_CACHE_TTL_SECS` | `10` | How long a simulation result is reused for an identical call. `0` disables the cache. Transient failures are never cached. |
| `MPC_RECONSTRUCTION_VALIDATION` | `enforce` | Check reconstructed hole cards against the deal proof's hand commitment (Poseidon2). `enforce` retries up to 3 times, then rejects the request with `502`. `warn` only logs a mismatch. `off` skips the check. After 3 failed requests in a row for one table, it logs an error with `alert = "mpc_reconstruction_failure"`. See `src/mpc_validation.rs`. |

Table chat (`/api/table/:table_id/chat/ws`) accepts only frames with a known schema. Text is reduced to plain text: tags, angle brackets, and control and bidi characters are removed, and it's truncated to 128 characters and aliases to 24. Emotes must be in the allowlist. Each connection may send 5 frames per 10 seconds. See `src/chat.rs`; the web client applies the same rules with DOMPurify in `app/src/lib/chat-sanitize.ts`.

## API Endpoints

### GET `/api/health`

Returns the operational metrics and connectivity status of the coordinator, MPC nodes, and Soroban RPC network.

#### Sample Response

```json
{
  "uptime_seconds": 1284,
  "mpc_nodes": [
    {
      "endpoint": "http://localhost:8101",
      "connected": true,
      "last_heartbeat": "2026-06-23T16:32:00.123Z"
    },
    {
      "endpoint": "http://localhost:8102",
      "connected": true,
      "last_heartbeat": "2026-06-23T16:32:00.456Z"
    },
    {
      "endpoint": "http://localhost:8103",
      "connected": true,
      "last_heartbeat": "2026-06-23T16:32:00.789Z"
    }
  ],
  "soroban_rpc": {
    "endpoint": "http://localhost:8000/soroban/rpc",
    "status": "connected"
  },
  "active_mpc_sessions": 0,
  "request_metrics": {
    "POST /api/tables/create": {
      "count": 3,
      "errors": 0,
      "latency_histogram": {
        "under_50ms": 0,
        "under_250ms": 2,
        "under_1000ms": 1,
        "under_5000ms": 0,
        "over_5000ms": 0
      }
    }
  }
}
```


## Session Ownership & Concurrency Control (Issues #946, #947)

### Advisory-Lock Session Ownership

Each session is owned by exactly one coordinator replica at a time, enforced via PostgreSQL session-level advisory locks. This prevents multiple replicas from driving the same session and causing duplicate proof submissions.

**Mechanism:**
- Each coordinator replica tries to acquire a 64-bit advisory lock keyed by session ID
- The lock is tied to a dedicated database connection (never returned to the pool)
- A monotonically increasing `owner_epoch` on the session row fences out stale owners
- On crash, the lock is automatically released when the connection closes

**Automatic Failover:**
- Followers poll every 5 seconds to detect and acquire released locks
- TCP keepalive and `idle_session_timeout` ensure crashed connections are detected
- Failover latency: ~5–30 seconds (depends on configuration; see below)

### Optimistic Concurrency Control

Session state transitions use compare-and-swap (CAS) with a `version` column to prevent lost updates when multiple handlers mutate the same session concurrently.

**Mechanism:**
- Every state update is guarded by `WHERE version = $expected_version`
- On conflict (version mismatch), handlers retry with exponential backoff (10–100ms + jitter)
- Max 5 retry attempts; after exhaustion, the error is returned as 409/503 to the client
- Transitions are re-validated on each retry against the fresh state (illegal transitions are rejected)

**Interaction with Ownership:**
- Both guards apply to owner-driven state updates: `WHERE version = $n AND owner_epoch = $m`
- Stale owners are fenced: even if they read a fresh version, their epoch is outdated and writes fail

### Configuration & Pool Sizing

**Connection Pool:**
```bash
export DATABASE_URL="postgresql://user:pass@localhost/coordinator"
# Default pool: 10 max connections, 5-second acquire timeout
# Increase pool_max if running >3 concurrent sessions:
# pool_max ≥ expected_owned_sessions + normal_concurrency + margin
# Example: 10 concurrent sessions → pool_max ≥ 20
```

Adjust in `src/db.rs` if default is insufficient:
```rust
.max_connections(20)  // Increase from 10
```

**PostgreSQL Settings for Faster Failover:**
```sql
-- PostgreSQL postgresql.conf (or ALTER SYSTEM):
SET idle_session_timeout = '30s';    -- Disconnect idle sessions after 30s
-- TCP keepalive is OS-level (kernel tuning)
```

Without explicit timeout, failover may take 10–15 minutes (TCP timeout).

### Metrics & Alerts

Three new Prometheus counters track concurrency issues:

| Metric | Labels | Meaning |
|--------|--------|---------|
| `session_update_conflicts_total` | `table_id` | CAS version mismatches (normal under load) |
| `session_update_retries_exhausted_total` | `table_id` | Handlers gave up after max retries (high contention) |
| `session_ownership_epoch_fence_rejections_total` | `table_id` | Proof/MPC submissions rejected by stale epoch (operator error or bug) |

**Suggested Alerts:**
- `session_update_conflicts_total` rate > 1/min per table → investigate handler overload
- `session_update_retries_exhausted_total` > 0 in 5-minute window → check for logical errors in transitions
- `session_ownership_epoch_fence_rejections_total` > 0 in period → verify all replicas are updated to new code (mixed old/new replica bug)

### Residual Risk & Idempotency

**Window After Epoch Check:**
Between the final epoch check and on-chain proof submission, a stale owner could race with the new owner. **Mitigation:**
- Proof submissions are idempotent: keyed by `(table_id, proof_id)` in `proof_cache`
- If both owners submit the same proof (identical public inputs), Soroban contract rejects duplicate with same proof ID
- If they submit different proofs, the first on-chain wins; the second is rejected by contract

**Conclusion:** Very small window; mitigated by idempotent submission and contract-level duplicate check.

### Rollout & Rollback

**Deployment Order:**

1. **Deploy migration first** (additive schema: `version DEFAULT 0`, `owner_epoch DEFAULT 0`)
   ```bash
   cargo run -p coordinator  # Applies migrations
   ```

2. **Rolling deployment of new binary** to all replicas
   - During transition, old replicas do NOT set/check epoch/version guards
   - **Caution:** Old replica drives session A (no epoch guard), then crashes; new replica B acquires with higher epoch
   - **Safe approach:** Ensure all replicas are updated before resuming new sessions, or use a flag to disable new sessions on old replicas

3. **Resume game traffic**

**Rollback (if needed):**
1. Deploy binary without epoch/version guards (or revert entire commit)
2. Schema rollback: migrations are reversible; down.sql drops session table (safe for warm rollback if sessions are ephemeral)

### Testing

Run the full test suite with a real PostgreSQL database:

```bash
# Set DATABASE_URL to a test database
export DATABASE_URL="postgresql://user:pass@localhost/test_coordinator"

# Run all tests
cargo test -p coordinator

# Run concurrency tests 20 consecutive times (flake check)
for i in $(seq 20); do cargo test -p coordinator test_concurrent_cas_success || break; done
```

Required tests to verify both mechanisms:

**#947 (Optimistic Concurrency):**
- `test_cas_version_increment` — version increments by 1
- `test_concurrent_cas_success` — two handlers both succeed, no lost updates
- `test_retry_cap_enforcement` — exhausted retries return error

**#946 (Ownership):**
- `test_lock_race_single_winner` — two replicas race, one acquires
- `test_crash_handover` — stale owner crashes, new owner acquires with new epoch
- `test_epoch_fencing` — stale epoch rejected by fence check
- `test_different_sessions_no_block` — sessions independent

**Combined:**
- `test_combined_cas_and_epoch_fencing` — CAS + fencing interaction

