const TIMEZONE_STORAGE_KEY = "stellpoker.timezone";

export const COMMON_TIMEZONES = [
  "UTC",
  "America/New_York",
  "America/Chicago",
  "America/Los_Angeles",
  "Europe/London",
  "Europe/Berlin",
  "Africa/Lagos",
  "Asia/Tokyo",
  "Asia/Shanghai",
  "Australia/Sydney",
] as const;

export function detectPlayerTimeZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  } catch {
    return "UTC";
  }
}

export function loadStoredTimeZone(): string | null {
  if (typeof window === "undefined") return null;
  try {
    const tz = window.localStorage.getItem(TIMEZONE_STORAGE_KEY);
    return tz && tz.trim() ? tz : null;
  } catch {
    return null;
  }
}

export function storeTimeZone(timeZone: string | null): void {
  if (typeof window === "undefined") return;
  try {
    if (!timeZone) {
      window.localStorage.removeItem(TIMEZONE_STORAGE_KEY);
    } else {
      window.localStorage.setItem(TIMEZONE_STORAGE_KEY, timeZone);
    }
  } catch {
    /* ignore */
  }
}

export function resolveTimeZone(override?: string | null): string {
  if (override && override.trim()) return override;
  return loadStoredTimeZone() ?? detectPlayerTimeZone();
}
