import { useRef, useState } from 'react';
import type { IpcBridge } from '../../lib/ipc';
import type { Budget } from '../../types';
import type { StartingPoint } from './onboardingModel';

export interface OnboardingBudgetOptions {
  ipc: IpcBridge;
  budgets: Budget[];
  budgetMode: 'existing' | 'new';
  budgetName: string;
  currency: string;
}

interface WorkingBudgetState {
  id: string | null;
  created: Budget | null;
  demo: Budget | null;
}

/** Single canonical working-budget state for the onboarding flow. */
export function useOnboardingBudget({ ipc, budgets, budgetMode, budgetName, currency }: OnboardingBudgetOptions) {
  const [working, setWorking] = useState<WorkingBudgetState>({ id: null, created: null, demo: null });
  const ref = useRef(working);
  const update = (patch: Partial<WorkingBudgetState>) => {
    ref.current = { ...ref.current, ...patch };
    setWorking(ref.current);
  };

  async function ensureWorkingBudget(): Promise<string> {
    if (ref.current.id) return ref.current.id;
    if (budgetMode === 'existing' && budgets.length > 0) {
      update({ id: budgets[0].id });
      return budgets[0].id;
    }
    const created = await ipc.createBudget(budgetName.trim() || 'My Budget', currency);
    update({ id: created.id, created });
    return created.id;
  }

  async function ensureDemoBudget(): Promise<Budget> {
    if (ref.current.demo) return ref.current.demo;
    const demo = await ipc.createDemoBudget();
    update({ demo });
    return demo;
  }

  const skipBudgetId = (): string | undefined => ref.current.id ?? budgets[0]?.id;
  const finishBudgetId = (source: StartingPoint): string | undefined =>
    source === 'demo'
      ? (ref.current.demo?.id ?? ref.current.id ?? undefined)
      : (ref.current.id ?? ref.current.created?.id ?? budgets[0]?.id);

  return {
    createdBudget: working.created,
    demoBudget: working.demo,
    ensureWorkingBudget,
    ensureDemoBudget,
    skipBudgetId,
    finishBudgetId,
  };
}
