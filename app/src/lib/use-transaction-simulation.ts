"use client";

import { useState } from "react";
import type { SimulationResult } from "@/lib/transaction-simulation";
import type { WalletSession } from "@/lib/wallet";
import { forgetPendingTransaction, rememberPendingTransaction } from "@/lib/pending-transactions";

/** Transaction Flow shape. */
export interface TransactionFlow {
  showSimulation: boolean;
  simulation: SimulationResult | null;
  loading: boolean;
  error: string | null;
}

/** React hook that manages use Transaction Simulation.
 * @returns Promise.
 */
export function useTransactionSimulation() {
  const [flow, setFlow] = useState<TransactionFlow>({
    showSimulation: false,
    simulation: null,
    loading: false,
    error: null,
  });

  const startSimulation = async (
    simulateAsync: () => Promise<SimulationResult>
  ) => {
    setFlow(prev => ({ ...prev, loading: true, error: null }));
    
    try {
      const simulation = await simulateAsync();
      setFlow({
        showSimulation: true,
        simulation,
        loading: false,
        error: null,
      });
    } catch (error) {
      setFlow({
        showSimulation: false,
        simulation: null,
        loading: false,
        error: error instanceof Error ? error.message : "Simulation failed",
      });
    }
  };

  const executeTransaction = async (
    executeAsync: () => Promise<void>
  ) => {
    setFlow(prev => ({ ...prev, loading: true }));
    
    try {
      await executeAsync();
      setFlow({
        showSimulation: false,
        simulation: null,
        loading: false,
        error: null,
      });
    } catch (error) {
      setFlow(prev => ({
        ...prev,
        loading: false,
        error: error instanceof Error ? error.message : "Transaction failed",
      }));
    }
  };

  const cancelSimulation = () => {
    setFlow({
      showSimulation: false,
      simulation: null,
      loading: false,
      error: null,
    });
  };

  const clearError = () => {
    setFlow(prev => ({ ...prev, error: null }));
  };

  return {
    ...flow,
    startSimulation,
    executeTransaction,
    cancelSimulation,
    clearError,
  };
}

// Convenience functions for common transaction types
/** React hook that manages use Join Table Simulation.
 * @param wallet - wallet.
 * @param onSuccess - on Success.
 */
export function useJoinTableSimulation(
  wallet: WalletSession | null,
  onSuccess?: () => void
) {
  const simulation = useTransactionSimulation();
  const [params, setParams] = useState<{ tableId: number; buyIn: bigint } | null>(null);

  const simulateJoinTable = async (tableId: number, buyIn: bigint) => {
    if (!wallet) throw new Error("Wallet not connected");
    
    const { simulateJoinTable } = await import("@/lib/transaction-simulation");
    return simulateJoinTable(wallet.address, tableId, buyIn);
  };

  const executeJoinTable = async (tableId: number, buyIn: bigint) => {
    if (!wallet) throw new Error("Wallet not connected");
    
    const { joinTableOnChain } = await import("@/lib/onchain");
    const pending = rememberPendingTransaction({ kind: "join-table", tableId });
    await joinTableOnChain(wallet, tableId, buyIn);
    forgetPendingTransaction(pending.id);
    onSuccess?.();
  };

  const joinTable = (tableId: number, buyIn: bigint) => {
    setParams({ tableId, buyIn });
    simulation.startSimulation(() => simulateJoinTable(tableId, buyIn));
  };

  const confirmJoin = (tableId?: number, buyIn?: bigint) => {
    const tId = tableId ?? params?.tableId;
    const bIn = buyIn ?? params?.buyIn;
    if (tId === undefined || bIn === undefined) {
      throw new Error("No active simulation or parameters to confirm");
    }
    simulation.executeTransaction(() => executeJoinTable(tId, bIn));
  };

  return {
    ...simulation,
    params,
    joinTable,
    confirmJoin,
  };
}

/** React hook that manages use Player Action Simulation.
 * @param wallet - wallet.
 * @param onSuccess - on Success.
 */
export function usePlayerActionSimulation(
  wallet: WalletSession | null,
  onSuccess?: () => void
) {
  const simulation = useTransactionSimulation();

  const simulatePlayerAction = async (
    tableId: number,
    action: string,
    amount?: number
  ) => {
    if (!wallet) throw new Error("Wallet not connected");
    
    const { simulatePlayerAction } = await import("@/lib/transaction-simulation");
    return simulatePlayerAction(wallet.address, tableId, action as any, amount);
  };

  const executePlayerAction = async (
    tableId: number,
    action: string,
    amount?: number
  ) => {
    if (!wallet) throw new Error("Wallet not connected");
    
    const { playerActionOnChain } = await import("@/lib/onchain");
    const pending = rememberPendingTransaction({ kind: "player-action", tableId, action });
    await playerActionOnChain(wallet, tableId, action as any, amount);
    forgetPendingTransaction(pending.id);
    onSuccess?.();
  };

  const performAction = (tableId: number, action: string, amount?: number) => {
    simulation.startSimulation(() => simulatePlayerAction(tableId, action, amount));
  };

  const confirmAction = (tableId: number, action: string, amount?: number) => {
    simulation.executeTransaction(() => executePlayerAction(tableId, action, amount));
  };

  return {
    ...simulation,
    performAction,
    confirmAction,
  };
}
