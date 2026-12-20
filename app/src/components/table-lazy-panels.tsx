"use client";

/**
 * Secondary table panels, split out of the table route's initial chunk
 * (Issue #937).
 *
 * Replay, hand history, proof explorer, tutorial, settings, the Game Boy
 * minigame, the transaction preview and the multi-table minimap are only
 * needed once a player opens them, so each is a `next/dynamic` chunk. The
 * table renders them only while open, which is when the chunk is fetched;
 * a skeleton fills the gap on a slow connection. Betting controls
 * (`ActionPanel`, `MobileActionBar`), seats and the board stay in the
 * initial chunk so the first hand is playable without waiting.
 */

import dynamic from "next/dynamic";
import { Skeleton } from "./Skeleton";

/** Placeholder shown in a modal-sized frame while a panel chunk downloads. */
export function PanelSkeleton({ label }: { label: string }) {
  return (
    <div
      role="status"
      aria-live="polite"
      aria-label={`Loading ${label}`}
      data-testid="panel-skeleton"
      className="fixed inset-0 z-[1000] flex items-center justify-center bg-black/60 p-4"
    >
      <div className="pixel-border w-full max-w-md space-y-3 p-5" style={{ background: "rgba(12, 10, 24, 0.95)" }}>
        <Skeleton height="14px" width="40%" />
        <Skeleton height="10px" />
        <Skeleton height="10px" width="85%" />
        <Skeleton height="10px" width="70%" />
        <span className="sr-only">Loading {label}…</span>
      </div>
    </div>
  );
}

/** Inline placeholder for panels that sit in the page flow. */
function InlineSkeleton() {
  return <Skeleton height="28px" className="my-2" />;
}

export const LazyHandHistoryPanel = dynamic(
  () => import("./HandHistoryPanel").then((m) => m.HandHistoryPanel),
  { loading: () => <PanelSkeleton label="hand history" /> }
);

export const LazyProofExplorerPanel = dynamic(
  () => import("./ProofExplorerPanel").then((m) => m.ProofExplorerPanel),
  { loading: () => <PanelSkeleton label="proof explorer" /> }
);

export const LazyHandReplayer = dynamic(
  () => import("./HandReplayer").then((m) => m.HandReplayer),
  { loading: () => <PanelSkeleton label="hand replay" /> }
);

export const LazyTutorialOverlay = dynamic(
  () => import("./TutorialOverlay").then((m) => m.TutorialOverlay),
  { loading: () => <PanelSkeleton label="tutorial" /> }
);

export const LazyAutoRebuySettings = dynamic(
  () => import("./AutoRebuySettings").then((m) => m.AutoRebuySettings),
  { loading: () => <PanelSkeleton label="auto-rebuy settings" /> }
);

export const LazyGameBoyModal = dynamic(
  () => import("./GameBoyModal").then((m) => m.GameBoyModal),
  { loading: () => <PanelSkeleton label="mini-games" /> }
);

export const LazyTransactionSimulation = dynamic(
  () => import("./TransactionSimulation").then((m) => m.TransactionSimulation),
  { loading: () => <PanelSkeleton label="transaction preview" /> }
);

export const LazyEmoteRadialMenu = dynamic(
  () => import("./EmoteRadialMenu").then((m) => m.EmoteRadialMenu),
  { loading: () => null }
);

export const LazyHandTimeline = dynamic(
  () => import("./HandTimeline").then((m) => m.HandTimeline),
  { loading: InlineSkeleton }
);

export const LazyTableMiniMap = dynamic(
  () => import("./TableMiniMap").then((m) => m.TableMiniMap),
  { loading: () => null }
);
