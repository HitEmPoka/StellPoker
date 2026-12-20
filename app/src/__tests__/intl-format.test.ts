import { describe, expect, it } from "vitest";
import { formatChips, formatCount, formatDateTime, formatXlm } from "../lib/i18n/format";

describe("Intl locale-aware formatting (#934)", () => {
  it("formats chip amounts with locale-specific grouping for en, es, de, and ja", () => {
    expect(formatChips(1234567, "en")).toBe("1,234,567");
    expect(formatChips(1234567, "ja")).toBe("1,234,567");
    expect(formatChips(1234567, "de")).toBe("1.234.567");
    expect(formatChips(1234567, "es")).toMatch(/1\.?234\.?567/);
  });

  it("formats counts and XLM amounts with locale-aware separators", () => {
    expect(formatCount(4200, "en")).toBe("4,200");
    expect(formatCount(4200, "de")).toBe("4.200");
    expect(formatXlm(12.5, "en")).toBe("12.5");
    expect(formatXlm(12.5, "de")).toBe("12,5");
  });

  it("formats UTC dates in the requested timezone and locale", () => {
    const utc = "2026-06-15T18:30:00.000Z";
    const tokyo = formatDateTime(utc, "en", "Asia/Tokyo", {
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
      day: "2-digit",
      month: "short",
    });
    const newYork = formatDateTime(utc, "en", "America/New_York", {
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
      day: "2-digit",
      month: "short",
    });
    expect(tokyo).toContain("03:30");
    expect(newYork).toContain("14:30");
  });
});
