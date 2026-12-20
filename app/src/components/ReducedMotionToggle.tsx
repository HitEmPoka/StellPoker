"use client";

import { useReducedMotion } from "@/lib/reduced-motion";

/** Toggle reduced-motion mode immediately without reloading the page. */
export function ReducedMotionToggle() {
  const { reduced, toggle } = useReducedMotion();

  return (
    <button
      type="button"
      onClick={toggle}
      title="Toggle reduced motion"
      aria-pressed={reduced}
      className="pixel-btn pixel-btn-dark text-[8px]"
      style={{ padding: "6px 10px" }}
    >
      {reduced ? "MOTION OFF" : "MOTION ON"}
    </button>
  );
}
