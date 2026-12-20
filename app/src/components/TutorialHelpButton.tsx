"use client";

/* ── Help trigger icon ──────────────────────────────────────────────────── */

/**
 * Small "?" button that reopens the tutorial from anywhere in the header.
 */
export function TutorialHelpButton({ onClick }: { onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      aria-label="Open tutorial walkthrough"
      title="Help / Tutorial"
      style={{
        background: "rgba(196,125,46,0.15)",
        border: "2px solid #c47d2e",
        borderRadius: "3px",
        cursor: "pointer",
        fontFamily: "'Press Start 2P', monospace",
        fontSize: "9px",
        color: "#ffc078",
        padding: "3px 7px",
        lineHeight: 1,
        transition: "background 0.15s, color 0.15s",
      }}
      onMouseEnter={(e) => {
        e.currentTarget.style.background = "rgba(196,125,46,0.30)";
        e.currentTarget.style.color = "#f1c40f";
      }}
      onMouseLeave={(e) => {
        e.currentTarget.style.background = "rgba(196,125,46,0.15)";
        e.currentTarget.style.color = "#ffc078";
      }}
    >
      ? HELP
    </button>
  );
}
