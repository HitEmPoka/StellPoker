import { detectBrowserLocale, loadStoredLocale, type Locale } from "./index";

const DEFAULT_TIMEZONE = "UTC";

function getActiveLocale(locale?: Locale): Locale {
  return locale ?? loadStoredLocale() ?? detectBrowserLocale();
}

function getActiveTimeZone(timeZone?: string): string {
  if (timeZone) return timeZone;
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || DEFAULT_TIMEZONE;
  } catch {
    return DEFAULT_TIMEZONE;
  }
}

/** Format a chip or numeric count using locale-aware grouping. */
export function formatChips(amount: number, locale?: Locale): string {
  const activeLocale = getActiveLocale(locale);
  return new Intl.NumberFormat(activeLocale, {
    maximumFractionDigits: 0,
  }).format(Number.isFinite(amount) ? amount : 0);
}

/** Format a generic integer count using locale-aware grouping. */
export function formatCount(count: number, locale?: Locale): string {
  const activeLocale = getActiveLocale(locale);
  return new Intl.NumberFormat(activeLocale, {
    maximumFractionDigits: 0,
  }).format(Number.isFinite(count) ? count : 0);
}

/** Format an XLM amount with locale-aware decimal & grouping separators. */
export function formatXlm(
  xlm: number,
  locale?: Locale,
  maximumFractionDigits = 2
): string {
  const activeLocale = getActiveLocale(locale);
  return new Intl.NumberFormat(activeLocale, {
    maximumFractionDigits,
  }).format(Number.isFinite(xlm) ? xlm : 0);
}

/** Format a date/timestamp using Intl.DateTimeFormat in the active locale & timezone. */
export function formatDateTime(
  value: Date | number | string,
  locale?: Locale,
  timeZone?: string,
  options?: Intl.DateTimeFormatOptions
): string {
  const date = value instanceof Date ? value : new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const activeLocale = getActiveLocale(locale);
  const activeTz = getActiveTimeZone(timeZone);
  return new Intl.DateTimeFormat(activeLocale, {
    timeZone: activeTz,
    ...(options ?? { dateStyle: "medium", timeStyle: "short" }),
  }).format(date);
}

/** Format a UTC timestamp into a DST-safe countdown string (`Xd Xh Xm Xs` or `0m 0s`). */
export function formatCountdown(targetUtcMs: number, nowUtcMs = Date.now()): string {
  const diffMs = Math.max(0, targetUtcMs - nowUtcMs);
  const totalSeconds = Math.floor(diffMs / 1000);
  const days = Math.floor(totalSeconds / 86_400);
  const hours = Math.floor((totalSeconds % 86_400) / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;

  if (days > 0) return `${days}d ${hours}h ${minutes}m`;
  if (hours > 0) return `${hours}h ${minutes}m ${seconds}s`;
  return `${minutes}m ${seconds}s`;
}
