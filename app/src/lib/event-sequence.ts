/**
 * Client side of the coordinator's sequenced game-state stream (Issue #939).
 *
 * Every frame on `/state/ws` and `/spectate/ws` carries a per-table `seq`
 * (strictly increasing by one) and the stream `epoch`. The cursor remembers
 * the last frame it applied so that:
 *
 * - a reconnect asks for `?after_seq=<last>&epoch=<epoch>` and the server
 *   replays only what was missed, instead of the client refetching full state
 *   and racing newer events;
 * - a frame at or below the cursor (a replay overlapping a live push) is
 *   ignored, so each event is applied exactly once;
 * - a jump past `last + 1`, or a different epoch (the coordinator restarted),
 *   is a gap: the client drops its cursor and resubscribes, and the server
 *   answers with a full `snapshot` frame.
 *
 * Frames without a numeric `seq` come from a coordinator that predates the
 * sequenced stream and are always applied.
 */

export interface SequencedFrame {
  seq?: number;
  epoch?: string;
  type?: string;
}

export type FrameDecision =
  /** In-order frame: apply it. */
  | "apply"
  /** Full snapshot: apply it and reset the cursor to its seq. */
  | "snapshot"
  /** Already applied (seq at or below the cursor): ignore it. */
  | "duplicate"
  /** Frames are missing or the stream restarted: resync from a snapshot. */
  | "gap"
  /** Legacy frame without a sequence number: apply it. */
  | "unsequenced";

/** Decisions whose frame should be handed to the UI. */
export function shouldApply(decision: FrameDecision): boolean {
  return decision === "apply" || decision === "snapshot" || decision === "unsequenced";
}

export interface ResumeParams {
  after_seq: number;
  epoch: string;
}

export class StreamCursor {
  private lastSeq: number | null = null;
  private epoch: string | null = null;

  /** Sequence number of the last applied frame, or `null` before the first. */
  get position(): { seq: number | null; epoch: string | null } {
    return { seq: this.lastSeq, epoch: this.epoch };
  }

  /** Classifies `frame` and advances the cursor when it is applied. */
  accept(frame: SequencedFrame): FrameDecision {
    const { seq, epoch } = frame;
    if (typeof seq !== "number" || !Number.isSafeInteger(seq) || seq < 0) {
      return "unsequenced";
    }

    if (frame.type === "snapshot") {
      this.lastSeq = seq;
      this.epoch = typeof epoch === "string" ? epoch : null;
      return "snapshot";
    }

    if (this.epoch !== null && epoch !== this.epoch) return "gap";

    if (this.lastSeq === null) {
      // First frame of a fresh subscription without a snapshot (e.g. the table
      // had no session yet): take it as the baseline.
      this.lastSeq = seq;
      this.epoch = typeof epoch === "string" ? epoch : null;
      return "apply";
    }

    if (seq <= this.lastSeq) return "duplicate";
    if (seq !== this.lastSeq + 1) return "gap";

    this.lastSeq = seq;
    return "apply";
  }

  /** Query parameters for resuming after a reconnect, or `null` to ask for a snapshot. */
  resumeParams(): ResumeParams | null {
    if (this.lastSeq === null || this.epoch === null) return null;
    return { after_seq: this.lastSeq, epoch: this.epoch };
  }

  /** Forgets the position so the next connection starts from a snapshot. */
  reset(): void {
    this.lastSeq = null;
    this.epoch = null;
  }
}

/** Appends resume parameters to a stream URL. */
export function withResumeParams(url: string, params: ResumeParams | null): string {
  if (!params) return url;
  const separator = url.includes("?") ? "&" : "?";
  return `${url}${separator}after_seq=${params.after_seq}&epoch=${encodeURIComponent(params.epoch)}`;
}
