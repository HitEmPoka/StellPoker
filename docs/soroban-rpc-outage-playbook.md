# Soroban RPC Provider Outage Playbook

This playbook defines how StellPoker operators detect, triage, and recover from Soroban RPC provider incidents across degraded, partial, and total outages.

## Outage Severity Tiers

| Tier | Symptoms | Gameplay & Settlement Impact | Immediate Stance |
|---|---|---|---|
| **Degraded** | p95/p99 latency > 2s, intermittent `429`s, `latestLedger` lagging > 10 ledgers behind network | Slow wallet prompts and delayed `sendTransaction` confirmations | Throttle non-critical polling; prepare secondary RPC |
| **Partial** | `5xx` spikes on `simulateTransaction` / `sendTransaction`, `getEvents` timeouts | Intermittent move failures and stalled table settlement | Fail over `SOROBAN_RPC` to secondary provider |
| **Total** | Connection refused, DNS failure, or 100% `5xx` from primary RPC | All onchain actions (join, act, settle) blocked | Pause new tables/settlements; execute immediate failover |

## Health Signals & Copy-Pasteable Diagnostics

Run these checks from an operator host with access to the coordinator and RPC endpoints:

```bash
# 1. Check coordinator health and logs
curl -fsS http://localhost:8080/api/health
docker compose logs coordinator --tail 100 | grep -iE "rpc|soroban|timeout|503|429"

# 2. Query Soroban RPC health and latest ledger
curl -fsS -X POST "${SOROBAN_RPC:-http://localhost:8000/soroban/rpc}" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}'

curl -fsS -X POST "${SOROBAN_RPC:-http://localhost:8000/soroban/rpc}" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":2,"method":"getLatestLedger"}'

# 3. Verify secondary/backup RPC readiness before failing over
curl -fsS -X POST "${SOROBAN_RPC_BACKUP:?Set SOROBAN_RPC_BACKUP}" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":3,"method":"getHealth"}'
```

## Error Code to Action Matrix

| Signal / Error | Likely Cause | Action | Operator Step |
|---|---|---|---|
| `HTTP 429` / rate-limited | Provider quota exceeded | **Retry** | Confirm client backoff; isolate analytics/event polling from gameplay RPC |
| `HTTP 502` / `503` / `504` | Upstream RPC overload or crash | **Failover** | Switch `SOROBAN_RPC` / `COORDINATOR_RPC_URL` to healthy backup endpoint |
| `TRY_AGAIN_LATER` (`sendTransaction`) | Core submission queue saturated | **Retry** | Wait 1–2 ledgers (~5–10s) and re-submit with the same signed XDR |
| JSON-RPC `-32603` / `-32000` | Internal RPC or simulation error | **Failover** | Compare `simulateTransaction` against backup RPC; fail over if reproducible |
| `ECONNREFUSED` / TLS / DNS error | Total provider or network outage | **Pause** | Pause new table creation and failover immediately to backup RPC |
| `latestLedger` stale (> 30s old) | RPC node stalled / out of sync | **Failover** | Drain affected RPC instance and route traffic to a synced node |

## Failover Procedure

### 1. Degraded Outage (Mitigate in Place)
1. Verify whether latency is isolated to `getEvents` polling or affects `simulateTransaction` / `sendTransaction`.
2. Stop or rate-limit background indexers/analytics workers sharing the RPC key.
3. Pre-warm and verify `SOROBAN_RPC_BACKUP` using `getHealth` and `getLatestLedger`.

### 2. Partial or Total Outage (Switch RPC Provider)
1. Update the coordinator RPC target in `.env.local` (or your deployment secret/config):
   ```bash
   export SOROBAN_RPC="$SOROBAN_RPC_BACKUP"
   export COORDINATOR_RPC_URL="$SOROBAN_RPC_BACKUP"
   ```
2. Restart the coordinator so it picks up the new endpoint:
   ```bash
   docker compose up -d --force-recreate coordinator
   ```
3. Confirm the coordinator is healthy and serving requests against the backup RPC:
   ```bash
   curl -fsS http://localhost:8080/api/health
   ```
4. If both primary and backup RPC providers are unreachable, keep settlement paused and post an incident status update until a healthy Stellar/Soroban RPC endpoint is restored.

## Safe Settlement Resumption Checklist

Complete every item before resuming normal table creation and onchain settlement:

- [ ] **RPC Health:** `getHealth` returns `"status": "healthy"` on the active RPC endpoint.
- [ ] **Ledger Freshness:** `getLatestLedger` advances every ~5 seconds and matches network height.
- [ ] **Simulation Check:** `simulateTransaction` succeeds without `-32603` or timeout errors.
- [ ] **In-Flight Transactions:** Reconcile pending hand settlements with `getTransaction` before re-submitting to avoid duplicate or out-of-order state transitions.
- [ ] **MPC Committee Ready:** Confirm all three MPC nodes (`mpc-node-0`, `mpc-node-1`, `mpc-node-2`) report healthy on `/health`.
- [ ] **Smoke Test:** Run one low-stakes table hand end-to-end (join, deal, settle) and verify logs are clean.
