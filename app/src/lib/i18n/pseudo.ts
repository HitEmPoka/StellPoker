/**
 * Pseudo-locale QA mode for i18n coverage (#945).
 *
 * Wraps resolved strings with marker characters so manual QA can spot
 * three failure modes at a glance:
 *   - missing translations (no markers → the key fell through to raw)
 *   - truncated UI (markers get clipped by a too-narrow container)
 *   - hard-coded English (no markers around a visible English word)
 *
 * Pure helpers — the host app opts in by calling `pseudoize` around
 * the return value of `translate(...)` when a `?locale=qa-pseudo`
 * query arg or equivalent dev flag is active. Interpolation vars
 * (surrounded by `{…}`) are left unwrapped so they still substitute.
 */

/** Sentinel tag recognised by the QA dashboard. */
export const PSEUDO_LOCALE = "qa-pseudo" as const;

/** Opening/closing markers. Deliberately asymmetric so a half-clipped
 *  string is obvious at a glance. */
export const PSEUDO_OPEN = "⟦!! ";
export const PSEUDO_CLOSE = " !!⟧";

/** Characters we fold Latin letters onto. The map is intentionally
 *  partial — we only need enough variance that visually-similar locales
 *  (German, French) do not blend into the English source. */
const LATIN_FOLD: Record<string, string> = {
  a: "á", e: "é", i: "í", o: "ó", u: "ú",
  A: "Á", E: "É", I: "Í", O: "Ó", U: "Ú",
  n: "ñ", N: "Ñ", c: "ç", C: "Ç",
};

/** Expansion factor: the Common Locale Data Repository recommends
 *  ≥40% padding for German/Finnish worst-case. 1.4 matches that. */
export const PSEUDO_EXPANSION = 1.4;

/** Interpolation placeholders this helper must not mangle. */
const PLACEHOLDER = /\{[^}]+\}/g;

/**
 * Wrap `source` with QA markers, fold Latin letters, and pad the
 * middle so a tight CSS box clips visibly. Placeholders (`{name}`,
 * `{count}`) survive untouched so `translate()` interpolation still
 * substitutes correctly downstream.
 */
export function pseudoize(source: string): string {
  if (!source) return source;

  const placeholders: string[] = [];
  const masked = source.replace(PLACEHOLDER, (m) => {
    placeholders.push(m);
    return `\u0000${placeholders.length - 1}\u0000`;
  });

  const folded = Array.from(masked)
    .map((ch) => LATIN_FOLD[ch] ?? ch)
    .join("");

  const padLen = Math.max(0, Math.round(folded.length * (PSEUDO_EXPANSION - 1)));
  const pad = "·".repeat(padLen);

  const restored = `${folded}${pad}`.replace(/\u0000(\d+)\u0000/g, (_m, i) =>
    placeholders[Number(i)] ?? "",
  );

  return `${PSEUDO_OPEN}${restored}${PSEUDO_CLOSE}`;
}

/** Strip markers from a pseudo-string, for assertions in tests. */
export function stripPseudo(s: string): string {
  if (!s.startsWith(PSEUDO_OPEN) || !s.endsWith(PSEUDO_CLOSE)) return s;
  return s.slice(PSEUDO_OPEN.length, s.length - PSEUDO_CLOSE.length);
}
