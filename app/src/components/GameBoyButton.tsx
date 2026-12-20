"use client";

/* Header button that opens the Game Boy settings modal. Kept apart from
 * GameBoyModal so the table route can render it without pulling the modal
 * (mini-games, proof explorer, settings) into its initial chunk (Issue #937). */

export function GameBoyIcon({ size = 3 }: { size?: number }) {
  const px = size;
  // 8×12 pixel Game Boy shape
  const pixels: [number, number, string][] = [
    // Shell outline (light grey)
    [1,0,"#b0b0b0"],[2,0,"#b0b0b0"],[3,0,"#b0b0b0"],[4,0,"#b0b0b0"],[5,0,"#b0b0b0"],[6,0,"#b0b0b0"],
    [0,1,"#b0b0b0"],[1,1,"#c8c8c8"],[2,1,"#c8c8c8"],[3,1,"#c8c8c8"],[4,1,"#c8c8c8"],[5,1,"#c8c8c8"],[6,1,"#c8c8c8"],[7,1,"#b0b0b0"],
    // Screen area (dark green)
    [0,2,"#b0b0b0"],[1,2,"#2a2a2a"],[2,2,"#2a2a2a"],[3,2,"#2a2a2a"],[4,2,"#2a2a2a"],[5,2,"#2a2a2a"],[6,2,"#2a2a2a"],[7,2,"#b0b0b0"],
    [0,3,"#b0b0b0"],[1,3,"#2a2a2a"],[2,3,"#6b7a60"],[3,3,"#b8c4a0"],[4,3,"#b8c4a0"],[5,3,"#6b7a60"],[6,3,"#2a2a2a"],[7,3,"#b0b0b0"],
    [0,4,"#b0b0b0"],[1,4,"#2a2a2a"],[2,4,"#6b7a60"],[3,4,"#b8c4a0"],[4,4,"#b8c4a0"],[5,4,"#6b7a60"],[6,4,"#2a2a2a"],[7,4,"#b0b0b0"],
    [0,5,"#b0b0b0"],[1,5,"#2a2a2a"],[2,5,"#2a2a2a"],[3,5,"#2a2a2a"],[4,5,"#2a2a2a"],[5,5,"#2a2a2a"],[6,5,"#2a2a2a"],[7,5,"#b0b0b0"],
    // Body
    [0,6,"#b0b0b0"],[1,6,"#c8c8c8"],[2,6,"#c8c8c8"],[3,6,"#c8c8c8"],[4,6,"#c8c8c8"],[5,6,"#c8c8c8"],[6,6,"#c8c8c8"],[7,6,"#b0b0b0"],
    // D-pad & buttons
    [0,7,"#b0b0b0"],[1,7,"#c8c8c8"],[2,7,"#555"],[3,7,"#c8c8c8"],[4,7,"#c8c8c8"],[5,7,"#8b2252"],[6,7,"#c8c8c8"],[7,7,"#b0b0b0"],
    [0,8,"#b0b0b0"],[1,8,"#555"],[2,8,"#555"],[3,8,"#555"],[4,8,"#c8c8c8"],[5,8,"#c8c8c8"],[6,8,"#8b2252"],[7,8,"#b0b0b0"],
    [0,9,"#b0b0b0"],[1,9,"#c8c8c8"],[2,9,"#555"],[3,9,"#c8c8c8"],[4,9,"#c8c8c8"],[5,9,"#c8c8c8"],[6,9,"#c8c8c8"],[7,9,"#b0b0b0"],
    // Bottom
    [0,10,"#b0b0b0"],[1,10,"#c8c8c8"],[2,10,"#c8c8c8"],[3,10,"#888"],[4,10,"#888"],[5,10,"#c8c8c8"],[6,10,"#c8c8c8"],[7,10,"#b0b0b0"],
    [1,11,"#b0b0b0"],[2,11,"#b0b0b0"],[3,11,"#b0b0b0"],[4,11,"#b0b0b0"],[5,11,"#b0b0b0"],[6,11,"#b0b0b0"],
  ];

  const shadows = pixels.map(([x, y, c]) => `${x * px}px ${y * px}px 0 ${c}`).join(", ");

  return (
    <div style={{
      width: `${8 * px}px`,
      height: `${12 * px}px`,
      position: "relative",
    }}>
      <div style={{
        position: "absolute",
        width: `${px}px`,
        height: `${px}px`,
        boxShadow: shadows,
      }} />
    </div>
  );
}

/** Renders Game Boy Button.
 * @param props(object) - props(object).
 */
export function GameBoyButton({ onClick }: { onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      title="Settings"
      aria-label="Settings"
      style={{
        background: "none",
        border: "none",
        cursor: "pointer",
        padding: "4px",
        transition: "transform 0.15s ease",
      }}
      onMouseEnter={(e) => (e.currentTarget.style.transform = "scale(1.15)")}
      onMouseLeave={(e) => (e.currentTarget.style.transform = "scale(1)")}
    >
      <GameBoyIcon size={3} />
    </button>
  );
}
