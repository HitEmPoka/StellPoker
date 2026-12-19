/**
 * Haptic feedback for betting actions on mobile (#943).
 *
 * Thin wrapper over `navigator.vibrate`. Fires only on positive user
 * actions (bet/raise/call/fold confirm) so that error paths never
 * buzz — unexpected vibration reads as "something is wrong" and
 * would be more alarming than useful.
 *
 * Opt-in: callers check `isHapticsEnabled()` which honors both an
 * explicit user preference (localStorage) and a best-effort check
 * that the device actually exposes `vibrate`. If either is false,
 * this module is a no-op and burns no cycles.
 */

const PREF_KEY = "stellpoker.haptics.enabled";

/** Short pulses, in milliseconds. Kept well below the 50ms threshold
 *  where WebKit will throttle rapid calls. */
export const HAPTIC_PATTERNS = {
  bet: 15,
  raise: [12, 40, 20] as number[],
  call: 10,
  fold: 8,
  confirm: 20,
} as const;

export type HapticAction = keyof typeof HAPTIC_PATTERNS;

/** Whether the current environment can vibrate. Does not read the
 *  user preference — use `isHapticsEnabled()` for the full check. */
export function isHapticsSupported(): boolean {
  if (typeof navigator === "undefined") return false;
  return typeof navigator.vibrate === "function";
}

/** Reads the user preference. Defaults to `true` on supported
 *  devices because the pulses are short and non-disruptive. */
export function isHapticsEnabled(): boolean {
  if (!isHapticsSupported()) return false;
  if (typeof window === "undefined") return false;
  try {
    const v = window.localStorage.getItem(PREF_KEY);
    if (v === null) return true;
    return v === "1" || v === "true";
  } catch {
    return true;
  }
}

/** Opt the user in or out. Persists to localStorage. */
export function setHapticsEnabled(enabled: boolean): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(PREF_KEY, enabled ? "1" : "0");
  } catch {
    /* storage disabled, treat as transient */
  }
}

/**
 * Trigger the haptic pattern for a betting action. Silent no-op if
 * the device does not support vibration or the user opted out.
 * Returns true only when a vibration was actually dispatched, so
 * tests can assert against the gate without mocking the DOM API.
 */
export function triggerHaptic(action: HapticAction): boolean {
  if (!isHapticsEnabled()) return false;
  const pattern = HAPTIC_PATTERNS[action];
  try {
    return navigator.vibrate(pattern as number | number[]);
  } catch {
    return false;
  }
}
