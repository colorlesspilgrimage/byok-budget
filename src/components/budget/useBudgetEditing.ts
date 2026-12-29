import {
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from 'react';
import type { BudgetMonthSummary, CategoryMonthSummary } from '../../types';
import type { IpcBridge } from '../../lib/ipc';
import { minorToDecimalString, parseMoneyToMinor } from '../../lib/money';

interface UseBudgetEditingArgs {
  ipc: IpcBridge;
  budgetId: string;
  month: string;
  summary: BudgetMonthSummary | null;
  showArchived: boolean;
  runAction: (fn: () => Promise<BudgetMonthSummary>) => Promise<void>;
  setError: (value: string | null) => void;
}

export function useBudgetEditing({
  ipc,
  budgetId,
  month,
  summary,
  showArchived,
  runAction,
  setError,
}: UseBudgetEditingArgs) {
  const [editingCatId, setEditingCatId] = useState<string | null>(null);
  const activeEditRef = useRef<string | null>(null);
  const [draftBudgeted, setDraftBudgeted] = useState('');
  const inputRefs = useRef<Map<string, HTMLInputElement>>(new Map());

  const orderedEditableCats = useMemo(() => {
    if (!summary) return [];
    return summary.categories.filter((c) => !c.isArchived || showArchived);
  }, [summary, showArchived]);

  function startEdit(cat: CategoryMonthSummary) {
    activeEditRef.current = cat.categoryId;
    setEditingCatId(cat.categoryId);
    setDraftBudgeted(minorToDecimalString(cat.budgetedMinor));
  }

  function focusEdit(cat: CategoryMonthSummary) {
    activeEditRef.current = cat.categoryId;
    setEditingCatId(cat.categoryId);
    setDraftBudgeted(minorToDecimalString(cat.budgetedMinor));
    setTimeout(() => {
      const el = inputRefs.current.get(cat.categoryId);
      el?.focus();
      el?.select();
    }, 0);
  }

  async function commitBudgeted(cat: CategoryMonthSummary) {
    if (activeEditRef.current !== cat.categoryId) return;
    activeEditRef.current = null;
    const parsed = parseMoneyToMinor(draftBudgeted);
    if (parsed === null) {
      setError(`Invalid budgeted amount '${draftBudgeted}'`);
      return;
    }
    setEditingCatId(null);
    if (parsed !== cat.budgetedMinor) {
      await runAction(() => ipc.setAllocation(budgetId, month, cat.categoryId, parsed));
    }
  }

  function onCellKeyDown(e: KeyboardEvent<HTMLInputElement>, cat: CategoryMonthSummary) {
    const idx = orderedEditableCats.findIndex((c) => c.categoryId === cat.categoryId);
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      const next = orderedEditableCats[idx + 1];
      if (next) focusEdit(next);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      const prev = orderedEditableCats[idx - 1];
      if (prev) focusEdit(prev);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      void commitBudgeted(cat);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      activeEditRef.current = null;
      setEditingCatId(null);
    }
  }

  return {
    editingCatId,
    draftBudgeted,
    setDraftBudgeted,
    inputRefs,
    startEdit,
    commitBudgeted,
    onCellKeyDown,
  };
}

export type BudgetEditingState = ReturnType<typeof useBudgetEditing>;
