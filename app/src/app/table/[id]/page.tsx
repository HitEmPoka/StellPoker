"use client";

import { use } from "react";
import { useSearchParams } from "next/navigation";
import { Table } from "@/components/Table";
import { PixelWorld } from "@/components/PixelWorld";
import dynamic from "next/dynamic";

// Only `?spectate=1` renders the spectator view, so players never download it
// with the table (Issue #937).
const SpectatorTable = dynamic(
  () => import("@/components/SpectatorTable").then((m) => m.SpectatorTable),
  { loading: () => <PixelWorld><div className="min-h-screen" aria-busy="true" /></PixelWorld> }
);

/** Default.
 * @param props(object) - props(object).
 */
export default function TablePage({
  params,
}: {
  params: Promise<{ id: string }>;
}) {
  const { id } = use(params);
  const searchParams = useSearchParams();
  const tableId = parseInt(id, 10);
  const mode = searchParams.get("mode");
  const initialPlayMode =
    mode === "single" || mode === "headsup" || mode === "multi"
      ? mode
      : undefined;

  if (isNaN(tableId) || tableId < 0) {
    return (
      <PixelWorld>
        <div className="min-h-screen flex items-center justify-center p-6">
          <div
            className="pixel-border-thin px-4 py-3 text-[10px]"
            style={{
              background: "rgba(12, 10, 24, 0.88)",
              color: "#ff7675",
              borderColor: "#c47d2e",
            }}
          >
            INVALID TABLE ID
          </div>
        </div>
      </PixelWorld>
    );
  }

  // `?spectate=1`: anonymous, wallet-less read-only view (Issue #171).
  const spectate = searchParams.get("spectate");
  if (spectate === "1" || spectate === "true") {
    return <SpectatorTable tableId={tableId} />;
  }

  return <Table tableId={tableId} initialPlayMode={initialPlayMode} autoJoin={searchParams.get("join") === "1"} />;
}
