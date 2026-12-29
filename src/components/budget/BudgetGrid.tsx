import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import {
  ArrowLeftRight,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Plus,
  Sparkles,
  Undo2,
} from 'lucide-react';
import type {
  BudgetMonthSummary,
  CategoryMonthSummary,
  OverspendingPolicy,
  OverspendingPolicyInfo,
} from '../../types';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import {
  currentYm,
  formatMinorPlain,
  formatMoneyMinor,
  minorToDecimalString,
  monthLabel,
  parseMoneyToMinor,
  parsePositiveMoneyToMinor,
  shiftMonth,
} from '../../lib/money';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Badge } from '../ui/badge';
import { Input, Select } from '../ui/input';
import { BudgetPlanModal } from '../ai/BudgetPlanModal';
import { invalidateDomains } from '../../lib/actions';
import { useDomainVersion } from '../../lib/queryStore';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

export interface BudgetGridProps {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
  initialMonth?: string;
  onOpenUncategorized?: () => void;
}

function moneyColorClass(minor: number): string {
  if (minor > 0) return 'bg-emerald-50 text-emerald-800 dark:bg-emerald-950/70 dark:text-emerald-300';
  if (minor < 0) return 'bg-red-50 text-red-700 dark:bg-red-950/70 dark:text-red-300';
  return 'bg-slate-100 text-slate-600 dark:bg-slate-800 dark:text-slate-300';
}

export function BudgetGrid({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
  initialMonth,
  onOpenUncategorized,
}: BudgetGridProps) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const version = useDomainVersion(['budgetMonth', 'categories'], ipc);
  const [month, setMonth] = useState<string>(() => initialMonth ?? currentYm());
  const [summary, setSummary] = useState<BudgetMonthSummary | null>(null);
  const [policyInfo, setPolicyInfo] = useState<OverspendingPolicyInfo | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [collapsedGroups, setCollapsedGroups] = useState<Set<string>>(new Set());
  const [showArchived, setShowArchived] = useState(false);
  const [planOpen, setPlanOpen] = useState(false);

  const [editingCatId, setEditingCatId] = useState<string | null>(null);
  const activeEditRef = useRef<string | null>(null);
  const [draftBudgeted, setDraftBudgeted] = useState('');
  const inputRefs = useRef<Map<string, HTMLInputElement>>(new Map());

  const [moveOpen, setMoveOpen] = useState(false);
  const [moveFrom, setMoveFrom] = useState<string>('RTA');
  const [moveTo, setMoveTo] = useState<string>('');

  const [holdAmount, setHoldAmount] = useState('0.00');
  const [newCategoryForGroup, setNewCategoryForGroup] = useState<string | null>(null);
  const [newCategoryName, setNewCategoryName] = useState('');
  const [newGroupOpen, setNewGroupOpen] = useState(false);
  const [newGroupName, setNewGroupName] = useState('');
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

  const orderedEditableCats = useMemo(() => {
    if (!summary) return [];
    return summary.categories.filter((c) => !c.isArchived || showArchived);
  }, [summary, showArchived]);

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

  if (!budgetId) {
    return (
      <Card>
        <CardContent className="text-sm text-slate-600 dark:text-slate-300">
          Select or create a budget to start assigning envelopes.
        </CardContent>
      </Card>
    );
  }

  const holdMinor = (() => {
    const p = parseMoneyToMinor(holdAmount);
    return p ?? 0;
  })();

  return (
    <div className="mx-auto max-w-6xl space-y-5">
      {/* Header & month controls */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          <Button
            variant="secondary"
            size="sm"
            aria-label="Previous month"
            onClick={() => setMonth((m) => shiftMonth(m, -1))}
          >
            <ChevronLeft className="h-4 w-4" aria-hidden="true" />
          </Button>
          <h1 className="min-w-44 text-center text-xl font-semibold text-slate-900 dark:text-slate-100">
            {monthLabel(month)}
          </h1>
          <Button
            variant="secondary"
            size="sm"
            aria-label="Next month"
            onClick={() => setMonth((m) => shiftMonth(m, 1))}
          >
            <ChevronRight className="h-4 w-4" aria-hidden="true" />
          </Button>
          <Button variant="ghost" size="sm" onClick={() => setMonth(currentYm())}>
            Today
          </Button>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="secondary"
            size="sm"
            disabled={busy}
            onClick={() => void handleUndo()}
          >
            <Undo2 className="h-3.5 w-3.5" aria-hidden="true" /> Undo last change
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              setMoveFrom('RTA');
              setMoveTo('');
              setMoveOpen(true);
            }}
          >
            <ArrowLeftRight className="h-3.5 w-3.5" aria-hidden="true" /> Move money
          </Button>
          <Button
            size="sm"
            onClick={() => setNewGroupOpen((o) => !o)}
            aria-expanded={newGroupOpen}
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" /> Group
          </Button>
        </div>
      </div>

      {newGroupOpen && (
        <Card>
          <CardContent className="flex flex-wrap items-end gap-3 py-3">
            <div className="min-w-56 flex-1">
              <label htmlFor="new-group-name" className="mb-1 block text-xs font-medium">
                New category group name
              </label>
              <Input
                id="new-group-name"
                value={newGroupName}
                onChange={(e) => setNewGroupName(e.target.value)}
                placeholder="e.g. Goals"
              />
            </div>
            <Button
              size="sm"
              disabled={busy || !newGroupName.trim()}
              onClick={() => {
                const name = newGroupName.trim();
                setNewGroupName('');
                setNewGroupOpen(false);
                void (async () => {
                  try {
                    await ipc.createCategoryGroup({ budgetId, name });
                    invalidateDomains(ipc, 'categories', 'budgetMonth');
                    await load();
                  } catch (err) {
                    setError(formatIpcError(err));
                  }
                })();
              }}
            >
              Create group
            </Button>
          </CardContent>
        </Card>
      )}

      {error && (
        <div
          role="alert"
          className="rounded-lg bg-red-50 px-4 py-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
        >
          {error}
        </div>
      )}

      {/* Summary cards */}
      {summary && (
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
                    onChange={(e) => setShowArchived(e.target.checked)}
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
                  disabled={busy || holdMinor < 0}
                  onClick={() =>
                    void runAction(() => ipc.setHold(budgetId, month, holdMinor))
                  }
                >
                  Set hold
                </Button>
                {summary.heldMinor > 0 && (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() =>
                      void runAction(() => ipc.setHold(budgetId, month, 0))
                    }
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
      )}

      {/* Quick-fill toolbar */}
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="font-medium text-slate-500 dark:text-slate-400">Quick fill:</span>
        <Button
          size="sm"
          variant="secondary"
          disabled={!budgetId || busy}
          data-testid="open-budget-plan"
          onClick={() => setPlanOpen(true)}
        >
          <Sparkles className="h-3.5 w-3.5" aria-hidden="true" /> AI Budget Plan
        </Button>
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          onClick={() => void runAction(() => ipc.copyLastMonth(budgetId, month))}
        >
          Copy last month
        </Button>
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          onClick={() =>
            void runAction(() =>
              ipc.quickFill(budgetId, month, 'trailing_3_month_average'),
            )
          }
        >
          3-month spending average
        </Button>
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          onClick={() =>
            void runAction(() => ipc.assignReadyToAssign(budgetId, month, 'underfunded'))
          }
        >
          Cover overspending (underfunded)
        </Button>
      </div>

      {budgetId && (
        <BudgetPlanModal
          ipc={ipc}
          budgetId={budgetId}
          initialMonth={month}
          open={planOpen}
          onClose={() => setPlanOpen(false)}
          onApplied={() => {
            void load();
          }}
        />
      )}

      {/* Envelope grid */}
      <Card className="overflow-hidden">
        {loading && !summary ? (
          <CardContent className="text-sm text-slate-500">Loading budget…</CardContent>
        ) : !summary || summary.groups.length === 0 ? (
          <CardContent className="space-y-3 text-sm text-slate-600 dark:text-slate-300">
            <p>No category groups yet for this budget.</p>
          </CardContent>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="border-b border-slate-200 bg-slate-50 text-xs uppercase tracking-wide text-slate-500 dark:border-slate-800 dark:bg-slate-900/60 dark:text-slate-400">
                <tr>
                  <th scope="col" className="px-4 py-2.5 font-medium">Category</th>
                  <th scope="col" className="px-4 py-2.5 text-right font-medium">Assigned</th>
                  <th scope="col" className="px-4 py-2.5 text-right font-medium">Activity</th>
                  <th scope="col" className="px-4 py-2.5 text-right font-medium">Available</th>
                  <th scope="col" className="px-3 py-2.5 text-right font-medium">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
                {summary.groups.map((group) => {
                  const cats = group.categories.filter((c) => showArchived || !c.isArchived);
                  const collapsed = collapsedGroups.has(group.groupId);
                  return [
                    <tr
                      key={`g-${group.groupId}`}
                      className="bg-slate-50/80 font-semibold dark:bg-slate-800/50"
                    >
                      <td className="px-4 py-2">
                        <button
                          type="button"
                          aria-expanded={!collapsed}
                          aria-label={`Toggle group ${group.name}`}
                          onClick={() =>
                            setCollapsedGroups((prev) => {
                              const next = new Set(prev);
                              if (next.has(group.groupId)) next.delete(group.groupId);
                              else next.add(group.groupId);
                              return next;
                            })
                          }
                          className="inline-flex items-center gap-1.5 text-slate-800 hover:text-accent-700 dark:text-slate-100 cursor-pointer"
                        >
                          {collapsed ? (
                            <ChevronRight className="h-4 w-4" aria-hidden="true" />
                          ) : (
                            <ChevronDown className="h-4 w-4" aria-hidden="true" />
                          )}
                          {group.name}
                        </button>
                      </td>
                      <td className="px-4 py-2 text-right tabular-nums">{formatMinorPlain(group.budgetedMinor)}</td>
                      <td className="px-4 py-2 text-right tabular-nums">{formatMinorPlain(group.activityMinor)}</td>
                      <td className="px-4 py-2 text-right tabular-nums">{formatMinorPlain(group.availableMinor)}</td>
                      <td className="px-3 py-2 text-right">
                        <button
                          type="button"
                          className="text-xs font-normal text-accent-700 hover:underline dark:text-accent-400 cursor-pointer"
                          onClick={() => {
                            setNewCategoryForGroup(
                              newCategoryForGroup === group.groupId ? null : group.groupId,
                            );
                            setNewCategoryName('');
                          }}
                        >
                          + Category
                        </button>
                      </td>
                    </tr>,
                    ...(newCategoryForGroup === group.groupId
                      ? [
                          <tr key={`ng-${group.groupId}`} className="bg-accent-50/40 dark:bg-accent-950/20">
                            <td colSpan={5} className="px-4 py-2">
                              <form
                                className="flex items-center gap-2"
                                onSubmit={(e: FormEvent) => {
                                  e.preventDefault();
                                  const name = newCategoryName.trim();
                                  if (!name) return;
                                  setNewCategoryForGroup(null);
                                  setNewCategoryName('');
                                  void (async () => {
                                    try {
                                      await ipc.createCategory({
                                        budgetId,
                                        groupId: group.groupId,
                                        name,
                                      });
                                      invalidateDomains(ipc, 'categories', 'budgetMonth');
                                      await load();
                                    } catch (err) {
                                      setError(formatIpcError(err));
                                    }
                                  })();
                                }}
                              >
                                <Input
                                  aria-label={`New category name in ${group.name}`}
                                  placeholder="Category name"
                                  value={newCategoryName}
                                  onChange={(e) => setNewCategoryName(e.target.value)}
                                  className="max-w-xs py-1 text-xs"
                                />
                                <Button type="submit" size="sm" disabled={!newCategoryName.trim()}>
                                  Add
                                </Button>
                              </form>
                            </td>
                          </tr>,
                        ]
                      : []),
                    ...(!collapsed
                      ? cats.map((cat) => (
                          <tr key={cat.categoryId} className="hover:bg-slate-50/60 dark:hover:bg-slate-900/50">
                            <td className="px-4 py-2 pl-8">
                              <span className="text-slate-800 dark:text-slate-200">{cat.name}</span>
                              {cat.isCreditCardPayment && (
                                <Badge variant="accent" className="ml-2">Credit card</Badge>
                              )}
                              {cat.isArchived && (
                                <Badge variant="neutral" className="ml-2">Archived</Badge>
                              )}
                            </td>
                            <td className="px-4 py-1.5 text-right tabular-nums">
                              {editingCatId === cat.categoryId ? (
                                <Input
                                  ref={(el) => {
                                    if (el) inputRefs.current.set(cat.categoryId, el);
                                    else inputRefs.current.delete(cat.categoryId);
                                  }}
                                  aria-label={`Budgeted for ${cat.name}`}
                                  value={draftBudgeted}
                                  onChange={(e) => setDraftBudgeted(e.target.value)}
                                  onBlur={() => void commitBudgeted(cat)}
                                  onKeyDown={(e) => onCellKeyDown(e, cat)}
                                  autoFocus
                                  className="w-28 px-2 py-1 text-right text-sm tabular-nums"
                                />
                              ) : (
                                <button
                                  type="button"
                                  aria-label={`Edit budgeted for ${cat.name}`}
                                  onClick={() => startEdit(cat)}
                                  className="w-28 rounded px-2 py-1 text-right tabular-nums hover:bg-accent-50 hover:text-accent-800 dark:hover:bg-slate-800 cursor-text"
                                >
                                  {formatMinorPlain(cat.budgetedMinor)}
                                </button>
                              )}
                            </td>
                            <td className="px-4 py-2 text-right tabular-nums text-slate-600 dark:text-slate-400">
                              {formatMinorPlain(cat.activityMinor)}
                            </td>
                            <td className="px-4 py-2 text-right">
                              <span
                                className={`inline-block min-w-20 rounded-md px-2 py-0.5 text-right text-xs font-semibold tabular-nums ${moneyColorClass(cat.availableMinor)}`}
                              >
                                {formatMinorPlain(cat.availableMinor)}
                              </span>
                            </td>
                            <td className="px-3 py-2 text-right">
                              <button
                                type="button"
                                aria-label={`Move money from ${cat.name}`}
                                onClick={() => {
                                  setMoveFrom(cat.categoryId);
                                  setMoveTo('');
                                  setMoveOpen(true);
                                }}
                                className="text-xs text-slate-500 hover:text-accent-700 dark:text-slate-400 dark:hover:text-accent-300 cursor-pointer"
                              >
                                Move
                              </button>
                            </td>
                          </tr>
                        ))
                      : []),
                  ];
                })}
              </tbody>
            </table>
          </div>
        )}
        <div className="border-t border-slate-100 px-4 py-2.5 text-xs text-slate-500 dark:border-slate-800 dark:text-slate-400">
          Click an Assigned cell (or press Enter) to edit. Enter saves, Escape cancels, ↑/↓ moves between envelopes.
          Overspent (red) envelopes deduct from next month&apos;s Ready to Assign under Policy A.
        </div>
      </Card>

      {moveOpen && summary && (
        <div
          role="dialog"
          aria-label="Move money"
          className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
        >
          <Card className="animate-modal-in w-full max-w-md">
            <CardHeader
              title="Move money"
              description="Move budgeted funds between envelopes or Ready to Assign."
            />
            <CardContent>
              <MoveMoneyForm
                categories={summary.categories.filter((c) => !c.isArchived)}
                initialFrom={moveFrom}
                initialTo={moveTo}
                currencyCode={currencyCode}
                busy={busy}
                onCancel={() => setMoveOpen(false)}
                onSubmit={async (fromCat, toCat, amountMinor) => {
                  await runAction(() =>
                    ipc.moveBudgetMoney(budgetId, month, fromCat, toCat, amountMinor),
                  );
                  setMoveOpen(false);
                }}
              />
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );
}

function MoveMoneyForm({
  categories,
  initialFrom,
  initialTo,
  currencyCode,
  busy,
  onCancel,
  onSubmit,
}: {
  categories: CategoryMonthSummary[];
  initialFrom: string;
  initialTo: string;
  currencyCode: string;
  busy: boolean;
  onCancel: () => void;
  onSubmit: (fromCat: string | null, toCat: string | null, amountMinor: number) => Promise<void>;
}) {
  const [from, setFrom] = useState(initialFrom);
  const [to, setTo] = useState(initialTo);
  const [amount, setAmount] = useState('');
  const [err, setErr] = useState<string | null>(null);

  return (
    <form
      className="space-y-4"
      onSubmit={(e) => {
        e.preventDefault();
        setErr(null);
        const minor = parsePositiveMoneyToMinor(amount);
        if (minor === null) {
          setErr('Enter a positive amount greater than zero');
          return;
        }
        if (from !== 'RTA' && from === to) {
          setErr('Choose a different source and destination');
          return;
        }
        const fromCat = from === 'RTA' ? null : from;
        const toCat = to === 'RTA' ? null : to;
        if (!fromCat && !toCat) {
          setErr('Either source or destination must be an envelope');
          return;
        }
        void onSubmit(fromCat, toCat, minor).catch((err: unknown) => setErr(formatIpcError(err)));
      }}
    >
      {err && (
        <p role="alert" className="text-xs text-red-600 dark:text-red-400">
          {err}
        </p>
      )}
      <div>
        <label htmlFor="move-from" className="mb-1 block text-xs font-medium">
          Move from
        </label>
        <Select id="move-from" value={from} onChange={(e) => setFrom(e.target.value)} className="w-full">
          <option value="RTA">Ready to Assign</option>
          {categories.map((c) => (
            <option key={c.categoryId} value={c.categoryId}>
              {c.name} (avail {formatMoneyMinor(c.availableMinor, currencyCode)})
            </option>
          ))}
        </Select>
      </div>
      <div>
        <label htmlFor="move-to" className="mb-1 block text-xs font-medium">
          Move to
        </label>
        <Select id="move-to" value={to} onChange={(e) => setTo(e.target.value)} className="w-full">
          <option value="RTA">Ready to Assign</option>
          {categories.map((c) => (
            <option key={c.categoryId} value={c.categoryId}>
              {c.name}
            </option>
          ))}
        </Select>
      </div>
      <div>
        <label htmlFor="move-amount" className="mb-1 block text-xs font-medium">
          Move amount
        </label>
        <Input
          id="move-amount"
          value={amount}
          onChange={(e) => setAmount(e.target.value)}
          placeholder="25.00"
          inputMode="decimal"
        />
      </div>
      <div className="flex justify-end gap-2">
        <Button type="button" variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" disabled={busy}>
          Move funds
        </Button>
      </div>
    </form>
  );
}
