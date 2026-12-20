// Types for bundle-budget-lib.mjs (used by its tests).
export interface RouteSize { firstLoadBytes: number; files: number }
export interface BundleReport { sharedBytes: number; routes: Record<string, RouteSize> }
export interface RouteBudget { maxFirstLoadKb: number; rationale?: string }
export interface Budgets {
  routes?: Record<string, RouteBudget>;
  default?: RouteBudget;
  maxGrowthPercent?: number;
}
export interface BudgetRow {
  route: string;
  firstLoadBytes: number;
  limitBytes: number | null;
  deltaBytes: number | null;
  overBudget: boolean;
}
export interface BudgetEvaluation { rows: BudgetRow[]; failures: string[]; warnings: string[] }
export interface AppBuildManifest { pages?: Record<string, string[]> }
export interface BuildManifest { rootMainFiles?: string[] }

export function routeFromPageKey(key: string): string;
export function layoutKeysFor(pageKey: string): string[];
export function firstLoadFiles(pageKey: string, appManifest: AppBuildManifest, buildManifest: BuildManifest): string[];
export function gzipSize(buffer: Uint8Array): number;
export function buildReport(
  appManifest: AppBuildManifest,
  buildManifest: BuildManifest,
  readFile: (file: string) => Uint8Array
): BundleReport;
export function evaluateBudgets(
  report: BundleReport,
  budgets: Budgets,
  baseline?: { routes?: Record<string, { firstLoadBytes: number }> } | null
): BudgetEvaluation;
export function formatKb(bytes: number): string;
export function renderMarkdown(report: BundleReport, evaluation: BudgetEvaluation, options?: { baselineLabel?: string }): string;
export function appendHistory(
  history: unknown,
  report: BundleReport,
  meta: { sha?: string | null; date?: string },
  limit?: number
): unknown[];
