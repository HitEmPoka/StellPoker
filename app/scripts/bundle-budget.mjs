#!/usr/bin/env node
// Bundle-size budget check (Issue #936).
//
//   node scripts/bundle-budget.mjs [--next-dir .next] [--budgets bundle-budget.json]
//     [--baseline report.json] [--out report.json] [--markdown report.md]
//     [--history history.json --sha <commit>]
//
// Exits 1 when any route breaches its budget. Run after
// `next build` (or `next build --experimental-build-mode=compile`).

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import {
  appendHistory,
  buildReport,
  evaluateBudgets,
  renderMarkdown,
} from "./bundle-budget-lib.mjs";

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (!arg.startsWith("--")) continue;
    const next = argv[i + 1];
    if (next === undefined || next.startsWith("--")) {
      args[arg.slice(2)] = true;
    } else {
      args[arg.slice(2)] = next;
      i++;
    }
  }
  return args;
}

const readJson = (file) => JSON.parse(readFileSync(file, "utf8"));

const args = parseArgs(process.argv.slice(2));
const nextDir = path.resolve(args["next-dir"] ?? ".next");
const budgetsPath = path.resolve(args.budgets ?? "bundle-budget.json");

for (const file of ["app-build-manifest.json", "build-manifest.json"]) {
  if (!existsSync(path.join(nextDir, file))) {
    console.error(`bundle-budget: ${path.join(nextDir, file)} not found; run \`next build\` first.`);
    process.exit(2);
  }
}

const report = buildReport(
  readJson(path.join(nextDir, "app-build-manifest.json")),
  readJson(path.join(nextDir, "build-manifest.json")),
  (file) => readFileSync(path.join(nextDir, file))
);
const budgets = readJson(budgetsPath);
const baseline = args.baseline && existsSync(args.baseline) ? readJson(args.baseline) : null;
const evaluation = evaluateBudgets(report, budgets, baseline);
const markdown = renderMarkdown(report, evaluation, {
  baselineLabel: baseline ? "main" : "main (no baseline yet)",
});

if (args.out) writeFileSync(args.out, `${JSON.stringify(report, null, 2)}\n`);
if (args.markdown) writeFileSync(args.markdown, `${markdown}\n`);
if (args.history) {
  const history = existsSync(args.history) ? readJson(args.history) : [];
  const sha = typeof args.sha === "string" ? args.sha : process.env.GITHUB_SHA;
  writeFileSync(args.history, `${JSON.stringify(appendHistory(history, report, { sha }), null, 2)}\n`);
}

console.log(markdown);
for (const warning of evaluation.warnings) console.warn(`::warning::${warning}`);
if (evaluation.failures.length > 0) {
  for (const failure of evaluation.failures) console.error(`::error::${failure}`);
  process.exit(1);
}
