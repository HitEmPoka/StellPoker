import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { StreamCursor, shouldApply, withResumeParams } from "@/lib/event-sequence";
import { subscribeGameState, type GameStateSocketMessage } from "@/lib/api";

describe("StreamCursor (#939)", () => {
  it("applies in-order frames and ignores duplicates", () => {
    const cursor = new StreamCursor();
    expect(cursor.accept({ type: "snapshot", seq: 4, epoch: "e" })).toBe("snapshot");
    expect(cursor.accept({ seq: 5, epoch: "e" })).toBe("apply");
    expect(cursor.accept({ seq: 5, epoch: "e" })).toBe("duplicate");
    expect(cursor.accept({ seq: 3, epoch: "e" })).toBe("duplicate");
    expect(cursor.accept({ seq: 6, epoch: "e" })).toBe("apply");
    expect(cursor.position).toEqual({ seq: 6, epoch: "e" });
  });

  it("detects a gap without advancing", () => {
    const cursor = new StreamCursor();
    cursor.accept({ type: "snapshot", seq: 1, epoch: "e" });
    expect(cursor.accept({ seq: 3, epoch: "e" })).toBe("gap");
    expect(cursor.position.seq).toBe(1);
  });

  it("treats a new epoch (coordinator restart) as a gap", () => {
    const cursor = new StreamCursor();
    cursor.accept({ type: "snapshot", seq: 10, epoch: "old" });
    expect(cursor.accept({ seq: 1, epoch: "new" })).toBe("gap");
  });

  it("a snapshot resets the cursor, even backwards into a new epoch", () => {
    const cursor = new StreamCursor();
    cursor.accept({ type: "snapshot", seq: 10, epoch: "old" });
    expect(cursor.accept({ type: "snapshot", seq: 2, epoch: "new" })).toBe("snapshot");
    expect(cursor.accept({ seq: 3, epoch: "new" })).toBe("apply");
  });

  it("applies legacy frames that carry no seq", () => {
    const cursor = new StreamCursor();
    expect(cursor.accept({})).toBe("unsequenced");
    expect(cursor.accept({ seq: -1 })).toBe("unsequenced");
    expect(shouldApply("unsequenced")).toBe(true);
    expect(shouldApply("duplicate")).toBe(false);
    expect(shouldApply("gap")).toBe(false);
  });

  it("builds resume params only once it has a position", () => {
    const cursor = new StreamCursor();
    expect(cursor.resumeParams()).toBeNull();
    cursor.accept({ type: "snapshot", seq: 7, epoch: "a b" });
    expect(cursor.resumeParams()).toEqual({ after_seq: 7, epoch: "a b" });
    expect(withResumeParams("ws://x/state/ws", cursor.resumeParams())).toBe(
      "ws://x/state/ws?after_seq=7&epoch=a%20b"
    );
    expect(withResumeParams("ws://x/ws?session=s", { after_seq: 1, epoch: "e" })).toBe(
      "ws://x/ws?session=s&after_seq=1&epoch=e"
    );
    cursor.reset();
    expect(cursor.resumeParams()).toBeNull();
  });
});

class FakeWebSocket {
  static instances: FakeWebSocket[] = [];
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;

  constructor(public url: string) {
    FakeWebSocket.instances.push(this);
  }

  emit(frame: object) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.onclose?.();
  }

  /** Simulates the network dropping the connection. */
  drop() {
    this.close();
  }
}

describe("subscribeGameState resume (#939)", () => {
  const originalWebSocket = globalThis.WebSocket;

  beforeEach(() => {
    vi.useFakeTimers();
    FakeWebSocket.instances = [];
    (globalThis as { WebSocket?: unknown }).WebSocket = FakeWebSocket;
  });

  afterEach(() => {
    vi.useRealTimers();
    (globalThis as { WebSocket?: unknown }).WebSocket = originalWebSocket;
  });

  const frame = (seq: number, epoch = "e1", phase = `p${seq}`) => ({
    table_id: 1,
    phase,
    seq,
    epoch,
  });

  it("resumes after the last applied seq and applies missed events exactly once", () => {
    const seen: number[] = [];
    const handle = subscribeGameState(1, (m: GameStateSocketMessage) => seen.push(m.seq ?? -1), {
      reconnectDelayMs: 10,
    })!;

    const first = FakeWebSocket.instances[0]!;
    expect(first.url).toMatch(/\/api\/table\/1\/state\/ws$/);
    first.emit({ ...frame(3), type: "snapshot" });
    first.emit(frame(4));
    first.drop();

    vi.advanceTimersByTime(10);
    const second = FakeWebSocket.instances[1]!;
    expect(second.url).toMatch(/state\/ws\?after_seq=4&epoch=e1$/);

    // Server replays 5–6; a stale duplicate of 4 and a repeat of 6 are ignored.
    second.emit(frame(4));
    second.emit(frame(5));
    second.emit(frame(6));
    second.emit(frame(6));
    second.emit(frame(7));

    expect(seen).toEqual([3, 4, 5, 6, 7]);
    handle.stop();
  });

  it("resubscribes for a snapshot when a gap is detected", () => {
    const seen: number[] = [];
    const onResync = vi.fn();
    const handle = subscribeGameState(2, (m) => seen.push(m.seq ?? -1), { onResync })!;

    const first = FakeWebSocket.instances[0]!;
    first.emit({ ...frame(1), type: "snapshot" });
    first.emit(frame(3)); // seq 2 was lost

    expect(onResync).toHaveBeenCalledTimes(1);
    expect(first.closed).toBe(true);
    const second = FakeWebSocket.instances[1]!;
    // No cursor: the server will greet with a snapshot.
    expect(second.url).toMatch(/state\/ws$/);
    second.emit({ ...frame(3), type: "snapshot" });
    second.emit(frame(4));

    expect(seen).toEqual([1, 3, 4]);
    // Only one reconnect: closing on purpose does not schedule another.
    vi.advanceTimersByTime(10_000);
    expect(FakeWebSocket.instances).toHaveLength(2);
    handle.stop();
  });

  it("a coordinator restart (new epoch) triggers a snapshot resync", () => {
    const onResync = vi.fn();
    const handle = subscribeGameState(3, () => {}, { onResync, reconnectDelayMs: 5 })!;
    FakeWebSocket.instances[0]!.emit({ ...frame(9), type: "snapshot" });
    FakeWebSocket.instances[0]!.drop();
    vi.advanceTimersByTime(5);
    FakeWebSocket.instances[1]!.emit(frame(1, "e2"));
    expect(onResync).toHaveBeenCalledTimes(1);
    expect(FakeWebSocket.instances[2]!.url).toMatch(/state\/ws$/);
    handle.stop();
  });

  it("still delivers frames from a coordinator without sequence numbers", () => {
    const seen: string[] = [];
    const handle = subscribeGameState(4, (m) => seen.push((m as { phase: string }).phase))!;
    FakeWebSocket.instances[0]!.emit({ table_id: 4, phase: "flop" });
    FakeWebSocket.instances[0]!.emit({ table_id: 4, phase: "flop" });
    expect(seen).toEqual(["flop", "flop"]);
    handle.stop();
  });

  it("stop() prevents reconnects", () => {
    const handle = subscribeGameState(5, () => {}, { reconnectDelayMs: 5 })!;
    handle.stop();
    vi.advanceTimersByTime(100);
    expect(FakeWebSocket.instances).toHaveLength(1);
  });
});
