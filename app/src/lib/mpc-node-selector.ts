/**
 * MPC node selector (#949).
 *
 * The coordinator picks a committee of MPC nodes for each hand. The
 * previous selector was a uniform random over the healthy set, which
 * meant a slow-but-healthy node could still be seated next to a
 * fast one and drag the whole round to its latency.
 *
 * This selector scores each candidate on
 *   0.5 * reliability + 0.3 * latencyScore + 0.2 * stakeScore
 * (all normalised to [0,1], higher is better) and takes the top-K.
 * The weights come from last quarter's post-mortem: reliability
 * drove the biggest failure modes (dropped shares), latency drove
 * median hand time, stake is tie-breaker and sybil pressure.
 *
 * Deterministic — the caller injects an RNG only to break ties
 * among equally-scored nodes, so tests can pin behavior.
 */

export interface MpcNodeMeasurement {
  id: string;
  /** Rolling reliability ratio in [0, 1]. 1 means every recent
   *  participation was completed on time. */
  reliability: number;
  /** p50 round-trip latency in milliseconds. */
  latencyMs: number;
  /** Staked collateral; units are caller-defined, only the
   *  relative size matters here. */
  stake: number;
  /** `false` nodes are excluded from the result unconditionally. */
  healthy: boolean;
}

export interface ScoredNode {
  node: MpcNodeMeasurement;
  score: number;
}

/** Latency reference for the normalisation curve. Nodes at or below
 *  this get full latency credit; above it the curve decays linearly
 *  to zero at 10× the reference. */
export const LATENCY_REFERENCE_MS = 50;
export const LATENCY_CEILING_MS = LATENCY_REFERENCE_MS * 10;

export const WEIGHTS = {
  reliability: 0.5,
  latency: 0.3,
  stake: 0.2,
} as const;

function latencyScore(ms: number): number {
  if (ms <= LATENCY_REFERENCE_MS) return 1;
  if (ms >= LATENCY_CEILING_MS) return 0;
  return 1 - (ms - LATENCY_REFERENCE_MS) / (LATENCY_CEILING_MS - LATENCY_REFERENCE_MS);
}

function stakeScore(stake: number, maxStake: number): number {
  if (maxStake <= 0) return 0;
  return Math.min(1, Math.max(0, stake / maxStake));
}

/** Score every healthy candidate. Exported so monitoring can emit
 *  the raw per-node scores for an operator dashboard. */
export function scoreNodes(candidates: readonly MpcNodeMeasurement[]): ScoredNode[] {
  const healthy = candidates.filter((c) => c.healthy);
  if (healthy.length === 0) return [];
  const maxStake = healthy.reduce((m, c) => (c.stake > m ? c.stake : m), 0);
  return healthy.map((node) => {
    const score =
      WEIGHTS.reliability * clamp01(node.reliability) +
      WEIGHTS.latency * latencyScore(node.latencyMs) +
      WEIGHTS.stake * stakeScore(node.stake, maxStake);
    return { node, score };
  });
}

/** Pick the top-K scoring nodes. Ties are broken by `tieBreaker`
 *  (default: lexicographic node id, so the function stays pure). */
export function selectCommittee(
  candidates: readonly MpcNodeMeasurement[],
  k: number,
  tieBreaker: (a: MpcNodeMeasurement, b: MpcNodeMeasurement) => number = defaultTieBreaker,
): MpcNodeMeasurement[] {
  if (k <= 0) return [];
  const scored = scoreNodes(candidates);
  scored.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    return tieBreaker(a.node, b.node);
  });
  return scored.slice(0, k).map((s) => s.node);
}

function defaultTieBreaker(a: MpcNodeMeasurement, b: MpcNodeMeasurement): number {
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

function clamp01(x: number): number {
  if (!Number.isFinite(x)) return 0;
  if (x < 0) return 0;
  if (x > 1) return 1;
  return x;
}
