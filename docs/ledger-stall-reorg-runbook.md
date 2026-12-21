# Ledger Stall and Reorg On-Call Runbook

> **Severity & paging:** See [`incident-response.md`](incident-response.md) for P0/P1 definitions. For pure RPC provider outages, see [`soroban-rpc-outage-playbook.md`](soroban-rpc-outage-playbook.md).

## 1. Detection Signals

| Incident | Primary Signals | Verification Command |
|---|---|---|
| **Ledger Stall** | `latestLedger` sequence unchanged > 30s; `sendTransaction` returns `TRY_AGAIN_LATER` across all providers | `getLatestLedger` on primary & `SOROBAN_RPC_BACKUP` |
| **RPC Disagreement** | Primary and backup RPCs report different `latestLedger` heights (> 2 ledgers) or `getTransaction` returns `NOT_FOUND` on one node | Compare `getLatestLedger` & `getTransaction` across endpoints |
| **Reorg / Invalidated Settlement** | DB records `showdown_tx_hash` or `deal_tx_hash`, but `getTransaction` reports `NOT_FOUND` or `FAILED` after ledger convergence | Cross-check `game_tables` tx hashes against active RPC |

## 2. First-Response Steps

1. **Declare incident** in `#inc-YYYYMMDD-<slug>` (`P0` if funds/settlements are diverged; `P1` if new hands are blocked without fund risk).
2. **Verify chain state** against both primary and backup RPC endpoints:
   ```bash
   curl -fsS -X POST "$SOROBAN_RPC" -H "Content-Type: application/json" \
     -d '{"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}'
   curl -fsS -X POST "$SOROBAN_RPC_BACKUP" -H "Content-Type: application/json" \
     -d '{"jsonrpc":"2.0","id":2,"method":"getLatestLedger"}'
   ```
3. **Stop automated retries** on the coordinator if RPCs disagree, preventing duplicate nonces or split-brain state transitions.

## 3. Pause New Hands While Allowing Withdrawals

Do **not** call `pause(table_id)` unless an exploit is suspected, as full pause blocks player exits. Instead, pause betting (and settlement if reorged) per active table in `contracts/poker-table/src/lib.rs` so `withdraw(table_id, player)` remains operational:

```bash
# Block new hands/actions while keeping withdraw() open
stellar contract invoke --id "$POKER_TABLE_CONTRACT_ID" --source "$ADMIN_KEY" \
  --network "$STELLAR_NETWORK" -- pause_betting --table_id "$TABLE_ID"

# Optional: if settlement finality is uncertain, also pause settlement
stellar contract invoke --id "$POKER_TABLE_CONTRACT_ID" --source "$ADMIN_KEY" \
  --network "$STELLAR_NETWORK" -- pause_settlement --table_id "$TABLE_ID"
```

## 4. Reconciliation Queries & Steps

Identify all active tables and MPC sessions with in-flight or recently settled transactions:

```sql
-- 1. Active tables with deal or showdown transactions to verify on-chain
SELECT table_id, phase, deal_session_id, deal_tx_hash, showdown_tx_hash, updated_at
FROM game_tables
WHERE phase <> 'Waiting'
   OR updated_at > NOW() - INTERVAL '30 minutes'
ORDER BY updated_at DESC;

-- 2. MPC sessions whose tx_hash may have been dropped or invalidated
SELECT id, table_id, session_type, phase, status, tx_hash, created_at, completed_at
FROM mpc_sessions
WHERE status IN ('pending', 'active', 'submitted', 'completed')
  AND created_at > NOW() - INTERVAL '30 minutes'
ORDER BY created_at DESC;

-- 3. Failed or errored coordinator actions during the stall/reorg window
SELECT timestamp, action, endpoint, response_status, error_message, table_id, session_id
FROM audit_logs
WHERE timestamp > NOW() - INTERVAL '30 minutes'
  AND (response_status >= 500 OR error_message IS NOT NULL)
ORDER BY timestamp DESC;
```

For each returned `deal_tx_hash`, `showdown_tx_hash`, or `tx_hash`:
1. Query `getTransaction` on the converged RPC endpoint.
2. If `SUCCESS`: confirm on-chain table state matches `game_tables.phase`.
3. If `NOT_FOUND` or `FAILED`: record the `table_id` and `session_id` in the incident channel, halt settlement for that table, and reconcile DB state before re-submitting or refunding.

## 5. Resumption & Tabletop Drill Checklist

- [ ] **Chain Converged:** Primary and backup RPCs agree on `latestLedger` and advance normally.
- [ ] **Zero Diverged Tables:** Every `game_tables` and `mpc_sessions` row from the incident window is verified against `getTransaction`.
- [ ] **Unpause:** Invoke `unpause_settlement` (if paused) and `unpause_betting` for each table.
- [ ] **Comms & Post-Mortem:** Post status-page resolution and open a post-mortem using [`postmortem-template.md`](postmortem-template.md) within the SLO in [`incident-response.md`](incident-response.md).
- [ ] **Tabletop Drill:** Rehearse detection, `pause_betting`, SQL reconciliation, and `postmortem-template.md` filing quarterly, recording drill notes in `#inc-YYYYMMDD-<slug>` or a post-mortem draft.
