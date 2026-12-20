// Bundle-size budget core (Issue #936). Pure functions; the CLI wrapper is
// scripts/bundle-budget.mjs.
//
// First-load JS for an App Router route is what the browser must download
// before the route is interactive: the root main files every page shares
// (webpack runtime, framework, main-app) plus the chunks of the route's
// layouts and of the page itself. This mirrors the "First Load JS" column of
// `next build`, measured gzipped, and works on `--experimental-build-mode=compile`
// output, which `next build` does not print sizes for.

import { gzipSync } from "node:zlib";

/** Route key in app-build-manifest.json -> public route ("/table/[id]/page" -> "/table/[id]"). */
export function routeFromPageKey(key) {
  const trimmed = key.replace(/\/page$/, "");
  return trimmed === "" ? "/" : trimmed;
}

/** Layout keys that wrap a page: "/layout", "/table/layout", "/table/[id]/layout". */
export function layoutKeysFor(pageKey) {
  const segments = pageKey.replace(/\/page$/, "").split("/").filter(Boolean);
  const keys = ["/layout"];
  let prefix = "";
  for (const segment of segments) {
    prefix += `/${segment}`;
    keys.push(`${prefix}/layout`);
  }
  return keys;
}

/**
 * Files making up a route's first load. `appManifest` is app-build-manifest.json,
 * `buildManifest` is build-manifest.json. Only `.js` counts (CSS is reported by
 * Next separately and is not part of this budget).
 */
export function firstLoadFiles(pageKey, appManifest, buildManifest) {
  const pages = appManifest.pages ?? {};
  const files = new Set(buildManifest.rootMainFiles ?? []);
  for (const layout of layoutKeysFor(pageKey)) {
    for (const file of pages[layout] ?? []) files.add(file);
  }
  for (const file of pages[pageKey] ?? []) files.add(file);
  return [...files].filter((file) => file.endsWith(".js")).sort();
}

export function gzipSize(buffer) {
  return gzipSync(buffer, { level: 9 }).length;
}

/**
 * Builds the per-route report. `readFile(relativePath)` returns the bytes of a
 * file under `.next/`, so tests can pass an in-memory map.
 */
export function buildReport(appManifest, buildManifest, readFile) {
  const sizes = new Map();
  const sizeOf = (file) => {
    if (!sizes.has(file)) sizes.set(file, gzipSize(readFile(file)));
    return sizes.get(file);
  };
  const routes = {};
  for (const key of Object.keys(appManifest.pages ?? {}).sort()) {
    if (!key.endsWith("/page")) continue; // layouts, route handlers, metadata routes
    const files = firstLoadFiles(key, appManifest, buildManifest);
    routes[routeFromPageKey(key)] = {
      firstLoadBytes: files.reduce((total, file) => total + sizeOf(file), 0),
      files: files.length,
    };
  }
  const shared = (buildManifest.rootMainFiles ?? []).filter((f) => f.endsWith(".js"));
  return {
    sharedBytes: shared.reduce((total, file) => total + sizeOf(file), 0),
    routes,
  };
}

/**
 * Checks a report against budgets and an optional baseline report.
 * budgets: { routes: { "/table/[id]": { maxFirstLoadKb, rationale } }, default?: {...},
 *            maxGrowthPercent?: number }
 * Returns { rows, failures, warnings }.
 */
export function evaluateBudgets(report, budgets, baseline) {
  const rows = [];
  const failures = [];
  const warnings = [];
  const growthLimit = budgets.maxGrowthPercent;

  for (const [route, { firstLoadBytes }] of Object.entries(report.routes)) {
    const budget = budgets.routes?.[route] ?? budgets.default ?? null;
    const limitBytes = budget ? Math.round(budget.maxFirstLoadKb * 1024) : null;
    const before = baseline?.routes?.[route]?.firstLoadBytes;
    const deltaBytes = typeof before === "number" ? firstLoadBytes - before : null;
    const overBudget = limitBytes !== null && firstLoadBytes > limitBytes;

    rows.push({ route, firstLoadBytes, limitBytes, deltaBytes, overBudget });
    if (overBudget) {
      failures.push(
        `${route}: first-load JS ${formatKb(firstLoadBytes)} exceeds its ${formatKb(limitBytes)} budget`
      );
    }
    if (typeof growthLimit === "number" && typeof before === "number" && before > 0) {
      const growth = ((firstLoadBytes - before) / before) * 100;
      if (growth > growthLimit) {
        warnings.push(
          `${route}: first-load JS grew ${growth.toFixed(1)}% (${formatKb(before)} -> ${formatKb(firstLoadBytes)}) against main`
        );
      }
    }
  }

  for (const route of Object.keys(budgets.routes ?? {})) {
    if (!(route in report.routes)) {
      failures.push(`${route}: budgeted route not found in the build (renamed or removed?)`);
    }
  }
  return { rows, failures, warnings };
}

export function formatKb(bytes) {
  return `${(bytes / 1024).toFixed(1)} kB`;
}

function formatDelta(deltaBytes) {
  if (deltaBytes === null) return "–";
  if (deltaBytes === 0) return "±0";
  const sign = deltaBytes > 0 ? "+" : "−";
  return `${sign}${formatKb(Math.abs(deltaBytes))}`;
}

/** Markdown report for the job summary and the PR comment. */
export function renderMarkdown(report, evaluation, { baselineLabel } = {}) {
  const lines = [
    "## Bundle size: first-load JS per route (gzip)",
    "",
    `Shared by all routes: **${formatKb(report.sharedBytes)}**`,
    "",
    `| Route | First-load JS | Budget | Δ vs ${baselineLabel ?? "main"} |`,
    "| --- | ---: | ---: | ---: |",
  ];
  for (const row of [...evaluation.rows].sort((a, b) => b.firstLoadBytes - a.firstLoadBytes)) {
    const status = row.overBudget ? " ❌" : "";
    lines.push(
      `| \`${row.route}\` | ${formatKb(row.firstLoadBytes)}${status} | ${
        row.limitBytes === null ? "–" : formatKb(row.limitBytes)
      } | ${formatDelta(row.deltaBytes)} |`
    );
  }
  if (evaluation.failures.length > 0) {
    lines.push("", "### Budget breaches", "", ...evaluation.failures.map((f) => `- ${f}`));
  }
  if (evaluation.warnings.length > 0) {
    lines.push("", "### Growth warnings", "", ...evaluation.warnings.map((w) => `- ${w}`));
  }
  lines.push("", "Budgets and their rationale: `app/bundle-budget.json`, `docs/bundle-budget.md`.");
  return lines.join("\n");
}

/** Appends a report to the size history, keeping the newest `limit` entries. */
export function appendHistory(history, report, meta, limit = 200) {
  const entry = {
    sha: meta.sha ?? null,
    date: meta.date ?? new Date().toISOString(),
    sharedBytes: report.sharedBytes,
    routes: Object.fromEntries(
      Object.entries(report.routes).map(([route, { firstLoadBytes }]) => [route, firstLoadBytes])
    ),
  };
  return [...(Array.isArray(history) ? history : []), entry].slice(-limit);
}
