import { useState } from 'react';
import type { OverspendingPolicy } from '../../types';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor, monthLabel, parseMoneyToMinor, shiftMonth } from '../../lib/money';
import { invalidateDomains } from '../../lib/actions';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Badge } from '../ui/badge';
import { Input, Select } from '../ui/input';
import type { BudgetMonthState } from './useBudgetMonth';

interface BudgetSummaryCardsProps {
  state: BudgetMonthState;
  ipc: IpcBridge;
  budgetId: string;
  currencyCode: string;
  showArchived: boolean;
  onShowArchivedChange: (value: boolean) => void;
  onOpenUncategorized?: () => void;
}

export function BudgetSummaryCards({
  state,
  ipc,
  budgetId,
  currencyCode,
  showArchived,
  onShowArchivedChange,
  onOpenUncategorized,
}: BudgetSummaryCardsProps) {
  const [holdAmount, setHoldAmount] = useState('0.00');
  const holdMinor = (() => {
    const p = parseMoneyToMinor(holdAmount);
    return p ?? 0;
  })();
  const { month, summary, policyInfo, setPolicyInfo, busy, load, runAction, setError } = state;
  if (!summary) return null;

  return (
    <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
      <Card className={summary.rtaMinor < 0 ? 'border-red-300 dark:border-red-900' : ''}>
        <CardHeader
          title="Ready to Assign"
          action={
            <Badge variant={summary.rtaMinor < 0 ? 'warning' : 'accent'}>
              {summary.overspendingPolicy === 'subtract-from-next-month-to-budget'
                ? 'Policy A'
                : 'Policy B'}
            </Badge>
          }
        />
        <CardContent className="space-y-2">
          <div
            className={`text-3xl font-bold tabular-nums ${
              summary.rtaMinor < 0
                ? 'text-red-600 dark:text-red-400'
                : 'text-accent-700 dark:text-accent-300'
            }`}
            data-testid="rta-value"
          >
            {formatMoneyMinor(summary.rtaMinor, currencyCode)}
          </div>
          <p className="text-xs text-slate-500 dark:text-slate-400">
            Cash in {formatMoneyMinor(summary.cashInMinor, currencyCode)} · Prior overspend{' '}
            {formatMoneyMinor(summary.priorOverspendDeductionMinor, currencyCode)}
          </p>
          {summary.rtaMinor > 0 && (
            <div className="flex flex-wrap gap-1.5 pt-1">
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() =>
                  void runAction(() =>
                    ipc.assignReadyToAssign(budgetId, month, 'underfunded'),
                  )
                }
              >
                Assign to underfunded
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={() =>
                  void runAction(() =>
                    ipc.assignReadyToAssign(budgetId, month, 'equal_split'),
                  )
                }
              >
                Split evenly
              </Button>
            </div>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Assigned & Activity"
          action={
            <label className="flex items-center gap-1 text-xs font-normal text-slate-500">
              <input
                type="checkbox"
                checked={showArchived}
                onChange={(e) => onShowArchivedChange(e.target.checked)}
              />
              Show archived
            </label>
          }
        />
        <CardContent className="space-y-1.5 text-sm">
          <div className="flex justify-between">
            <span className="text-slate-500 dark:text-slate-400">Total budgeted</span>
            <span className="font-semibold tabular-nums">
              {formatMoneyMinor(summary.budgetedTotalMinor, currencyCode)}
            </span>
          </div>
          <div className="flex justify-between">
            <span className="text-slate-500 dark:text-slate-400">Total activity</span>
            <span className="font-medium tabular-nums">
              {formatMoneyMinor(summary.activityTotalMinor, currencyCode)}
            </span>
          </div>
          <div className="flex justify-between">
            <span className="text-slate-500 dark:text-slate-400">Total available</span>
            <span className="font-medium tabular-nums">
              {formatMoneyMinor(summary.availableTotalMinor, currencyCode)}
            </span>
          </div>
          {summary.uncategorizedActivityMinor !== 0 && (
            <button
              type="button"
              onClick={onOpenUncategorized}
              className="mt-2 inline-flex items-center gap-1 rounded-md bg-amber-100 px-2 py-1 text-xs font-medium text-amber-900 hover:bg-amber-200 dark:bg-amber-950 dark:text-amber-200 cursor-pointer"
            >
              Uncategorized activity:{' '}
              {formatMoneyMinor(summary.uncategorizedActivityMinor, currencyCode)}
            </button>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Cash & Hold Reserve"
          action={
            <Badge variant="neutral">
              Cash {formatMoneyMinor(summary.cashTotalMinor, currencyCode)}
            </Badge>
          }
        />
        <CardContent className="space-y-3 text-sm">
          <div className="flex items-center justify-between">
            <span className="text-slate-500 dark:text-slate-400">Held for next month</span>
            <span className="font-semibold tabular-nums" data-testid="held-value">
              {formatMoneyMinor(summary.heldMinor, currencyCode)}
            </span>
          </div>
          <div className="flex items-center gap-2">
            <Input
              aria-label="Hold reserve amount"
              value={holdAmount}
              onChange={(e) => setHoldAmount(e.target.value)}
              className="w-28"
            />
            <Button
              size="sm"
              variant="secondary"
              className="shrink-0 whitespace-nowrap"
              disabled={busy || holdMinor < 0}
              onClick={() => void runAction(() => ipc.setHold(budgetId, month, holdMinor))}
            >
              Set hold
            </Button>
            {summary.heldMinor > 0 && (
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                onClick={() => void runAction(() => ipc.setHold(budgetId, month, 0))}
              >
                Release all
              </Button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-2 border-t border-slate-100 pt-2 dark:border-slate-800">
            <label htmlFor="overspending-policy" className="text-xs text-slate-500">
              Overspending policy
            </label>
            <Select
              id="overspending-policy"
              className="py-1 text-xs"
              value={policyInfo?.overspendingPolicy ?? summary.overspendingPolicy}
              onChange={(e) => {
                const p = e.target.value as OverspendingPolicy;
                void (async () => {
                  try {
                    const info = await ipc.setOverspendingPolicy(budgetId, p, month);
                    setPolicyInfo(info);
                    invalidateDomains(ipc, 'budgetMonth');
                    await load();
                  } catch (err) {
                    setError(formatIpcError(err));
                  }
                })();
              }}
            >
              <option value="subtract-from-next-month-to-budget">
                Subtract from next month (Policy A)
              </option>
              <option value="rollover-negative">Rollover negative (Policy B)</option>
            </Select>
          </div>
          <p className="text-[11px] leading-snug text-slate-500 dark:text-slate-400">
            Policy changes apply starting {monthLabel(shiftMonth(month, 1))}.
            {policyInfo?.pendingOverspendingPolicy && policyInfo.pendingOverspendingPolicyMonth && (
              <span className="block">
                Pending: {policyInfo.pendingOverspendingPolicy} from{' '}
                {monthLabel(policyInfo.pendingOverspendingPolicyMonth)}.
              </span>
            )}
          </p>
        </CardContent>
      </Card>
    </div>
  );
}
