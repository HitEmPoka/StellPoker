// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import { formatCountdown, formatDateTime } from "../lib/i18n/format";
import { loadStoredTimeZone, resolveTimeZone, storeTimeZone } from "../lib/i18n/timezone";

describe("Tournament timezone & DST-safe countdown (#935)", () => {
  beforeEach(() => {
    const store = new Map<string, string>();
    Object.defineProperty(window, "localStorage", {
      value: {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => store.set(k, v),
        removeItem: (k: string) => store.delete(k),
        clear: () => store.clear(),
      },
      configurable: true,
    });
  });

  it("persists and resolves timezone overrides", () => {
    expect(loadStoredTimeZone()).toBeNull();
    storeTimeZone("Asia/Tokyo");
    expect(loadStoredTimeZone()).toBe("Asia/Tokyo");
    expect(resolveTimeZone()).toBe("Asia/Tokyo");
    expect(resolveTimeZone("Europe/Berlin")).toBe("Europe/Berlin");
  });

  it("computes countdown accurately across DST transitions using UTC instants", () => {
    // 2026-03-08 02:00 America/New_York is US spring-forward DST (23h day in local wall time)
    const beforeDst = Date.UTC(2026, 2, 8, 6, 0, 0); // 01:00 EST
    const afterDst = Date.UTC(2026, 2, 8, 8, 0, 0); // 04:00 EDT (2 real hours later)
    expect(formatCountdown(afterDst, beforeDst)).toBe("2h 0m 0s");
  });

  it("renders UTC instants in the selected timezone", () => {
    const utc = "2026-03-08T12:00:00Z";
    const berlin = formatDateTime(utc, "en", "Europe/Berlin", {
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    });
    const utcStr = formatDateTime(utc, "en", "UTC", {
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    });
    expect(berlin).toContain("13:00");
    expect(utcStr).toContain("12:00");
  });
});
