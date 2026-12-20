import { describe, expect, it } from "vitest";
import {
  appendHistory,
  buildReport,
  evaluateBudgets,
  firstLoadFiles,
  layoutKeysFor,
  renderMarkdown,
  routeFromPageKey,
} from "../../scripts/bundle-budget-lib.mjs";

const appManifest = {
  pages: {
    "/layout": ["static/chunks/app/layout.js", "static/css/app.css"],
    "/page": ["static/chunks/app/page.js"],
    "/table/[id]/page": ["static/chunks/app/table/page.js", "static/chunks/shared-ui.js"],
    "/api/health/route": ["static/chunks/api.js"],
  },
};
const buildManifest = { rootMainFiles: ["static/chunks/webpack.js", "static/chunks/main-app.js"] };

// Random bytes so gzip cannot shrink files of different length to the same size.
function bytes(length: number, seed: number) {
  const out = new Uint8Array(length);
  let x = seed;
  for (let i = 0; i < length; i++) {
    x = (x * 1103515245 + 12345) & 0x7fffffff;
    out[i] = x & 0xff;
  }
  return Buffer.from(out);
}
const files: Record<string, Buffer> = {
  "static/chunks/webpack.js": bytes(2000, 1),
  "static/chunks/main-app.js": bytes(3000, 2),
  "static/chunks/app/layout.js": bytes(1000, 3),
  "static/chunks/app/page.js": bytes(500, 4),
  "static/chunks/app/table/page.js": bytes(8000, 5),
  "static/chunks/shared-ui.js": bytes(1000, 6),
};
const readFile = (file: string) => files[file];

describe("route helpers", () => {
  it("maps manifest keys to routes", () => {
    expect(routeFromPageKey("/page")).toBe("/");
    expect(routeFromPageKey("/table/[id]/page")).toBe("/table/[id]");
  });

  it("lists every layout that wraps a page", () => {
    expect(layoutKeysFor("/table/[id]/page")).toEqual(["/layout", "/table/layout", "/table/[id]/layout"]);
  });

  it("counts shared, layout and page JS but not CSS", () => {
    expect(firstLoadFiles("/table/[id]/page", appManifest, buildManifest)).toEqual([
      "static/chunks/app/layout.js",
      "static/chunks/app/table/page.js",
      "static/chunks/main-app.js",
      "static/chunks/shared-ui.js",
      "static/chunks/webpack.js",
    ]);
  });
});

describe("buildReport", () => {
  it("reports gzipped first-load bytes for pages only", () => {
    const report = buildReport(appManifest, buildManifest, readFile);
    expect(Object.keys(report.routes)).toEqual(["/", "/table/[id]"]);
    expect(report.routes["/table/[id]"].files).toBe(5);
    expect(report.routes["/table/[id]"].firstLoadBytes).toBeGreaterThan(report.routes["/"].firstLoadBytes);
    expect(report.routes["/"].firstLoadBytes).toBeGreaterThan(report.sharedBytes);
  });
});

describe("evaluateBudgets", () => {
  const report = {
    sharedBytes: 1000,
    routes: {
      "/": { firstLoadBytes: 100 * 1024, files: 3 },
      "/table/[id]": { firstLoadBytes: 220 * 1024, files: 5 },
    },
  };

  it("fails a route over its budget and passes the rest", () => {
    const result = evaluateBudgets(report, {
      routes: { "/table/[id]": { maxFirstLoadKb: 215 } },
      default: { maxFirstLoadKb: 400 },
    });
    expect(result.failures).toHaveLength(1);
    expect(result.failures[0]).toContain("/table/[id]");
    expect(result.rows.find((r) => r.route === "/")?.overBudget).toBe(false);
  });

  it("fails when a budgeted route disappears from the build", () => {
    const result = evaluateBudgets(report, { routes: { "/lobby": { maxFirstLoadKb: 100 } } });
    expect(result.failures).toEqual([expect.stringContaining("/lobby: budgeted route not found")]);
  });

  it("warns on growth over the limit against the baseline", () => {
    const baseline = {
      sharedBytes: 1000,
      routes: { "/": { firstLoadBytes: 99 * 1024 }, "/table/[id]": { firstLoadBytes: 200 * 1024 } },
    };
    const result = evaluateBudgets(report, { routes: {}, maxGrowthPercent: 5 }, baseline);
    expect(result.failures).toEqual([]);
    expect(result.warnings).toEqual([expect.stringContaining("/table/[id]: first-load JS grew 10.0%")]);
    expect(result.rows.find((r) => r.route === "/table/[id]")?.deltaBytes).toBe(20 * 1024);
  });

  it("renders a markdown table with breaches", () => {
    const evaluation = evaluateBudgets(report, { routes: { "/table/[id]": { maxFirstLoadKb: 215 } } });
    const md = renderMarkdown(report, evaluation);
    expect(md).toContain("| `/table/[id]` | 220.0 kB ❌ | 215.0 kB | – |");
    expect(md).toContain("### Budget breaches");
  });
});

describe("appendHistory", () => {
  it("appends a compact entry and caps the length", () => {
    const report = { sharedBytes: 10, routes: { "/": { firstLoadBytes: 20, files: 1 } } };
    const history = appendHistory([{ sha: "old" }, { sha: "older" }], report, { sha: "abc", date: "d" }, 2);
    expect(history).toEqual([{ sha: "older" }, { sha: "abc", date: "d", sharedBytes: 10, routes: { "/": 20 } }]);
  });
});
