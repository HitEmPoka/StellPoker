/**
 * Version-based table-state diff (#940).
 *
 * The coordinator stamps a monotonically-increasing version on the
 * table as a whole, plus one on each seat. A consumer cached the
 * previous snapshot's versions; this helper tells it which seats
 * actually changed between ticks so React can memoize the rest.
 *
 * Pure function, no React dependency — unit-testable in isolation.
 * The React memo layer that consumes this diff ships in a follow-up
 * PR; keeping the primitive separate keeps the shape reviewable.
 */

/** Minimal table snapshot this helper reasons about. Real snapshots
 *  carry more, but the diff only needs versions. */
export interface VersionedTableSnapshot {
  tableVersion: number;
  seatVersions: readonly number[];
}

export interface TableDiff {
  /** `true` when the whole table changed (dealer button moved, pot
   *  settled, street advanced). Consumers should re-render the
   *  shared chrome even when individual seats are unchanged. */
  tableChanged: boolean;
  /** Seat indices whose own version bumped since `prev`. Seats that
   *  exist in `next` but not `prev` (new sit-in) are included. */
  changedSeats: number[];
  /** Seat indices present in `prev` but gone in `next` (stood up). */
  removedSeats: number[];
}

/** Diff a new snapshot against the previous. `prev === null` is the
 *  initial-mount case; everything is reported as changed. */
export function diffTableState(
  prev: VersionedTableSnapshot | null,
  next: VersionedTableSnapshot,
): TableDiff {
  if (prev === null) {
    return {
      tableChanged: true,
      changedSeats: next.seatVersions.map((_, i) => i),
      removedSeats: [],
    };
  }

  const tableChanged = prev.tableVersion !== next.tableVersion;
  const changed: number[] = [];
  const limit = Math.max(prev.seatVersions.length, next.seatVersions.length);
  const removed: number[] = [];
  for (let i = 0; i < limit; i++) {
    const p = prev.seatVersions[i];
    const n = next.seatVersions[i];
    if (n === undefined) {
      if (p !== undefined) removed.push(i);
      continue;
    }
    if (p === undefined || p !== n) changed.push(i);
  }
  return { tableChanged, changedSeats: changed, removedSeats: removed };
}

/** `true` when a diff reports no work to do. React consumers can
 *  skip reconciliation entirely in this case. */
export function isEmptyDiff(d: TableDiff): boolean {
  return (
    !d.tableChanged && d.changedSeats.length === 0 && d.removedSeats.length === 0
  );
}
