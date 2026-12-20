"use client";

import { useCallback, useEffect, useState } from "react";

const REDUCED_MOTION_KEY = "stellpoker-reduced-motion";
const REDUCED_MOTION_EVENT = "stellpoker:reduced-motion-change";

export type ReducedMotionOverride = "system" | "reduce" | "full";

export function prefersReducedMotionMedia(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  try {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

export function getReducedMotionOverride(): ReducedMotionOverride {
  if (typeof window === "undefined") return "system";
  try {
    const stored = window.localStorage.getItem(REDUCED_MOTION_KEY);
    if (stored === "reduce" || stored === "full" || stored === "system") {
      return stored;
    }
    if (stored === "true") return "reduce";
    if (stored === "false") return "full";
  } catch {
    // Ignore storage access errors and fall back to media query.
  }
  return "system";
}

export function isReducedMotion(): boolean {
  const override = getReducedMotionOverride();
  if (override === "reduce") return true;
  if (override === "full") return false;
  return prefersReducedMotionMedia();
}

export function syncReducedMotionAttribute(): boolean {
  const override = getReducedMotionOverride();
  const reduced = override === "reduce" || (override === "system" && prefersReducedMotionMedia());
  if (typeof document !== "undefined" && document.documentElement) {
    if (override === "reduce") {
      document.documentElement.setAttribute("data-reduced-motion", "true");
    } else if (override === "full") {
      document.documentElement.setAttribute("data-reduced-motion", "false");
    } else {
      document.documentElement.removeAttribute("data-reduced-motion");
    }
  }
  return reduced;
}

export function setReducedMotionOverride(override: ReducedMotionOverride): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(REDUCED_MOTION_KEY, override);
  } catch {
    // Still apply in-memory for the active session.
  }
  syncReducedMotionAttribute();
  try {
    window.dispatchEvent(new CustomEvent(REDUCED_MOTION_EVENT, { detail: { override } }));
  } catch {
    // Ignore environments without CustomEvent dispatch support.
  }
}

export function useReducedMotion(): {
  reduced: boolean;
  override: ReducedMotionOverride;
  setOverride: (next: ReducedMotionOverride) => void;
  toggle: () => void;
} {
  const [override, setOverrideState] = useState<ReducedMotionOverride>(() => getReducedMotionOverride());
  const [reduced, setReduced] = useState<boolean>(() => isReducedMotion());

  useEffect(() => {
    const sync = () => {
      setOverrideState(getReducedMotionOverride());
      setReduced(syncReducedMotionAttribute());
    };
    sync();

    const mql =
      typeof window !== "undefined" && typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-reduced-motion: reduce)")
        : null;

    const onMediaChange = () => sync();
    const onCustomChange = () => sync();
    const onStorage = (e: StorageEvent) => {
      if (e.key === null || e.key === REDUCED_MOTION_KEY) sync();
    };

    mql?.addEventListener?.("change", onMediaChange);
    window.addEventListener(REDUCED_MOTION_EVENT, onCustomChange);
    window.addEventListener("storage", onStorage);

    return () => {
      mql?.removeEventListener?.("change", onMediaChange);
      window.removeEventListener(REDUCED_MOTION_EVENT, onCustomChange);
      window.removeEventListener("storage", onStorage);
    };
  }, []);

  const setOverride = useCallback((next: ReducedMotionOverride) => {
    setReducedMotionOverride(next);
  }, []);

  const toggle = useCallback(() => {
    const next: ReducedMotionOverride = isReducedMotion() ? "full" : "reduce";
    setReducedMotionOverride(next);
  }, []);

  return { reduced, override, setOverride, toggle };
}
