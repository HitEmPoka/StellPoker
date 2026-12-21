# Disaster Recovery Plan - StellPoker

> **Severities and paging:** see [`incident-response.md`](incident-response.md)
> for P0–P3 definitions and who gets paged. This runbook covers the mitigation
> steps once an incident is declared. For chain-level stalls or reorgs, see
> [`ledger-stall-reorg-runbook.md`](ledger-stall-reorg-runbook.md).

## Incident Recovery Workflow
The following steps outline the order of operations for system recovery:
1. **Contract Pause**: Halt movement.
2. **Coordinator/MPC Shift**: Route around failure.
3. **DB Restore**: Validate state.
4. **Frontend Rollback**: Normalize user experience.



## 1. Emergency Pause (Contract)
- **Trigger**: Detected abnormal transaction volume.
- **Action**: Execute pause() on core contracts via emergency multi-sig.

## 2. Coordinator Failover
- **Process**: Switch traffic to standby instances if primary becomes unresponsive.

## 3. MPC Node Replacement
- **Process**: Revoke keys, provision fresh node, and resync threshold shard set.

## 4. Database Restore (PITR)
- **Process**: Initiate Point-in-Time Recovery (PITR) to last stable state (RPO < 5 minutes).
- **Backup encryption keys**: Keys are versioned and stored separately from backup objects (`BACKUP_KEYRING_DIR`, not in backup storage).
  Backups record `key_version`/`data_key_envelope` in metadata. Rotate with `scripts/rotate-backup-key.sh` (re-wraps envelopes only; no full re-upload).
  After rotation, run `scripts/test-backup-restore.sh` or `scripts/restore-coordinator-db.sh --dry-run` against a rotated backup to verify restores with the current key.

## 5. Frontend Rollback
- **Process**: Revert to previous known-good deployment environment.

## 6. Communication Template
- **Subject**: Urgent Service Update
- **Body**: StellPoker is under emergency maintenance. All funds are secure. Restoration in progress. Follow our status page.
