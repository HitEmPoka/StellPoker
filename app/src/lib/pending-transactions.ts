export type PendingTransactionKind = "join-table" | "player-action";
export interface PendingTransaction { id: string; kind: PendingTransactionKind; tableId: number; action?: string; createdAt: number; }
const STORAGE_KEY = "stellpoker:pending-transactions";
export function loadPendingTransactions(): PendingTransaction[] {
  if (typeof window === "undefined") return [];
  try { const parsed: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]"); return Array.isArray(parsed) ? parsed as PendingTransaction[] : []; } catch { return []; }
}
export function rememberPendingTransaction(tx: Omit<PendingTransaction, "id" | "createdAt">): PendingTransaction {
  const pending = { ...tx, id: `${tx.kind}:${tx.tableId}:${Date.now()}`, createdAt: Date.now() };
  if (typeof window !== "undefined") localStorage.setItem(STORAGE_KEY, JSON.stringify([...loadPendingTransactions(), pending].slice(-20)));
  return pending;
}
export function forgetPendingTransaction(id: string): void {
  if (typeof window !== "undefined") localStorage.setItem(STORAGE_KEY, JSON.stringify(loadPendingTransactions().filter((tx) => tx.id !== id)));
}