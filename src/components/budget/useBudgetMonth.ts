import { useCallback, useEffect, useState } from 'react';
import type { BudgetMonthSummary, OverspendingPolicyInfo } from '../../types';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { currentYm } from '../../lib/money';
import { invalidateDomains } from '../../lib/actions';
import { useDomainVersion } from '../../lib/queryStore';

export function useBudgetMonth(ipc: IpcBridge, budgetId: string, initialMonth?: string) {
  const version = useDomainVersion(['budgetMonth', 'categories'], ipc);
  const [month, setMonth] = useState<string>(() => initialMonth ?? currentYm());
  const [summary, setSummary] = useState<BudgetMonthSummary | null>(null);
  const [policyInfo, setPolicyInfo] = useState<OverspendingPolicyInfo | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    if (!budgetId) {
      setSummary(null);
      setLoading(false);
      return;
    }
    try {
      const [s, p] = await Promise.all([
        ipc.getBudgetMonth(budgetId, month),
        ipc.getOverspendingPolicy(budgetId),
      ]);
      setSummary(s);
      setPolicyInfo(p);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setLoading(false);
    }
  }, [ipc, budgetId, month]);

  useEffect(() => {
    setLoading(true);
    void load();
  }, [load, version]);

  async function runAction(fn: () => Promise<BudgetMonthSummary>) {
    setBusy(true);
    setError(null);
    try {
      const updated = await fn();
      setSummary(updated);
      invalidateDomains(ipc, 'budgetMonth', 'transactions', 'categories');
      const p = await ipc.getOverspendingPolicy(budgetId);
      setPolicyInfo(p);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleUndo() {
    setBusy(true);
    setError(null);
    try {
      await ipc.undoChangeBatch(budgetId, null);
      invalidateDomains(ipc, 'budgetMonth', 'transactions', 'accounts', 'categories', 'goals');
      await load();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return {
    month,
    setMonth,
    summary,
    policyInfo,
    setPolicyInfo,
    loading,
    error,
    setError,
    busy,
    load,
    runAction,
    handleUndo,
  };
}

export type BudgetMonthState = ReturnType<typeof useBudgetMonth>;
