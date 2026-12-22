# Coordinator hot query plans

The migration `20261222000000_hot_coordinator_query_indexes` adds indexes for
the audit-log filters and ordering, rate-limit lookups, session table lookups,
and API-key lookups used by coordinator hot paths.

In an environment with representative data, verify index use with
`EXPLAIN (ANALYZE, BUFFERS)`:

```sql
EXPLAIN (ANALYZE, BUFFERS)
SELECT id, timestamp, requester_address, action, table_id
FROM audit_logs
WHERE requester_address = 'wallet'
ORDER BY timestamp DESC
LIMIT 100;

EXPLAIN (ANALYZE, BUFFERS)
SELECT id, config_type, endpoint, wallet_address
FROM rate_limit_configs
WHERE config_type = 'endpoint_wallet'
  AND endpoint = '/api/example'
  AND wallet_address = 'wallet'
  AND enabled = true
LIMIT 1;

EXPLAIN (ANALYZE, BUFFERS)
SELECT table_id, phase FROM sessions WHERE table_id = 1;

EXPLAIN (ANALYZE, BUFFERS)
SELECT * FROM api_keys
WHERE key_hash = 'representative-hash' AND is_active = true;
```

The plans should include index scans or bitmap index scans for these queries
rather than sequential scans. Planner choices may differ for tiny test tables,
so verify with production-scale representative data.

Coordinator PostgreSQL connections apply a 30-second statement timeout by
default (`COORDINATOR_STATEMENT_TIMEOUT_MS=30000`). Operators may override it
with a positive millisecond value. Session-cache SQLite hot paths should also
be checked with `EXPLAIN QUERY PLAN` in a database containing representative
session volume.
