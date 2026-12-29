import { useState } from 'react';
import {
  ArrowLeftRight,
  ChevronLeft,
  ChevronRight,
  Plus,
  Sparkles,
  Undo2,
} from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { currentYm, monthLabel, shiftMonth } from '../../lib/money';
import { Button } from '../ui/button';
import { Card, CardContent } from '../ui/card';
import { Input } from '../ui/input';
import { BudgetPlanModal } from '../ai/BudgetPlanModal';
import { invalidateDomains } from '../../lib/actions';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';
import { useBudgetMonth } from './useBudgetMonth';
import { useBudgetEditing } from './useBudgetEditing';
import { BudgetSummaryCards } from './BudgetSummaryCards';
import { BudgetGroupSection } from './BudgetGroupSection';
import { MoveMoneyModal } from './MoveMoneyModal';

export interface BudgetGridProps {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
  initialMonth?: string;
  onOpenUncategorized?: () => void;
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
  const budget = useBudgetMonth(ipc, budgetId, initialMonth);
  const { month, setMonth, summary, loading, error, setError, busy, load, runAction, handleUndo } =
    budget;

  const [collapsedGroups, setCollapsedGroups] = useState<Set<string>>(new Set());
  const [showArchived, setShowArchived] = useState(false);
  const [planOpen, setPlanOpen] = useState(false);
  const [moveOpen, setMoveOpen] = useState(false);
  const [moveFrom, setMoveFrom] = useState<string>('RTA');
  const [moveTo, setMoveTo] = useState<string>('');
  const [newCategoryForGroup, setNewCategoryForGroup] = useState<string | null>(null);
  const [newCategoryName, setNewCategoryName] = useState('');
  const [newGroupOpen, setNewGroupOpen] = useState(false);
  const [newGroupName, setNewGroupName] = useState('');

  const editing = useBudgetEditing({
    ipc,
    budgetId,
    month,
    summary,
    showArchived,
    runAction,
    setError,
  });

  if (!budgetId) {
    return (
      <Card>
        <CardContent className="text-sm text-slate-600 dark:text-slate-300">
          Select or create a budget to start assigning envelopes.
        </CardContent>
      </Card>
    );
  }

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
        <BudgetSummaryCards
          state={budget}
          ipc={ipc}
          budgetId={budgetId}
          currencyCode={currencyCode}
          showArchived={showArchived}
          onShowArchivedChange={setShowArchived}
          onOpenUncategorized={onOpenUncategorized}
        />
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
                {summary.groups.map((group) => (
                  <BudgetGroupSection
                    key={group.groupId}
                    group={group}
                    showArchived={showArchived}
                    collapsed={collapsedGroups.has(group.groupId)}
                    onToggleCollapsed={() =>
                      setCollapsedGroups((prev) => {
                        const next = new Set(prev);
                        if (next.has(group.groupId)) next.delete(group.groupId);
                        else next.add(group.groupId);
                        return next;
                      })
                    }
                    addingCategory={newCategoryForGroup === group.groupId}
                    newCategoryName={newCategoryName}
                    onNewCategoryNameChange={setNewCategoryName}
                    onToggleAddCategory={() => {
                      setNewCategoryForGroup(
                        newCategoryForGroup === group.groupId ? null : group.groupId,
                      );
                      setNewCategoryName('');
                    }}
                    onSubmitNewCategory={(name) => {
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
                    editing={editing}
                    onMoveFromCategory={(categoryId) => {
                      setMoveFrom(categoryId);
                      setMoveTo('');
                      setMoveOpen(true);
                    }}
                  />
                ))}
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
        <MoveMoneyModal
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
      )}
    </div>
  );
}
