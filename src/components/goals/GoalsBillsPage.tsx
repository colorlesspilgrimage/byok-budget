import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { Archive, Plus, Target, Trash2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor, minorToDecimalString, parsePositiveMoneyToMinor } from '../../lib/money';
import type { CategoryTree, PlaidItemView, PlaidRecurringPreview, RecurringBill, SavingsGoalView } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

export function GoalsBillsPage({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
}: {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const [goals, setGoals] = useState<SavingsGoalView[]>([]);
  const [bills, setBills] = useState<RecurringBill[]>([]);
  const [daysAhead, setDaysAhead] = useState<30 | 60>(30);
  const [showArchived, setShowArchived] = useState(false);
  const [categories, setCategories] = useState<CategoryTree['categories']>([]);
  const [plaidRecurringEnabled, setPlaidRecurringEnabled] = useState(false);
  const [plaidItems, setPlaidItems] = useState<PlaidItemView[]>([]);
  const [previewItemId, setPreviewItemId] = useState('');
  const [preview, setPreview] = useState<PlaidRecurringPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [goalModalOpen, setGoalModalOpen] = useState(false);
  const [editingGoal, setEditingGoal] = useState<SavingsGoalView | null>(null);
  const [name, setName] = useState('');
  const [categoryId, setCategoryId] = useState('');
  const [targetDollars, setTargetDollars] = useState('');
  const [targetDate, setTargetDate] = useState('');

  const reload = useCallback(async () => {
    if (!budgetId) return;
    try {
      const [g, b, tree, cfg, items] = await Promise.all([
        ipc.getSavingsGoals(budgetId, showArchived),
        ipc.getRecurringBills(budgetId, daysAhead),
        ipc.listCategoryTree(budgetId),
        ipc.plaidGetConfig(),
        ipc.plaidListItems(),
      ]);
      setGoals(g);
      setBills(b);
      setCategories(tree.categories);
      setPlaidRecurringEnabled(cfg.usePlaidRecurring);
      setPlaidItems(items.filter((i) => i.status !== 'removed'));
      setPreviewItemId((cur) => cur || items[0]?.itemId || '');
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc, budgetId, showArchived, daysAhead]);

  useEffect(() => {
    void reload();
  }, [reload]);

  const spendingCats = categories.filter((c) => c.isIncome === 0 && c.isCreditCardPayment === 0);

  function openCreate() {
    setEditingGoal(null);
    setName('');
    setCategoryId(spendingCats[0]?.id ?? '');
    setTargetDollars('');
    setTargetDate('');
    setGoalModalOpen(true);
  }

  function openEdit(g: SavingsGoalView) {
    setEditingGoal(g);
    setName(g.name);
    setCategoryId(g.categoryId);
    setTargetDollars(minorToDecimalString(g.targetMinor));
    setTargetDate(g.targetDate ?? '');
    setGoalModalOpen(true);
  }

  async function submitGoal(e: FormEvent) {
    e.preventDefault();
    setError(null);
    const targetMinor = parsePositiveMoneyToMinor(targetDollars);
    if (!targetMinor || targetMinor <= 0) {
      setError('Enter a positive goal target amount.');
      return;
    }
    if (!categoryId) {
      setError('Pick a spending category for this savings goal.');
      return;
    }
    try {
      if (editingGoal) {
        await ipc.updateSavingsGoal(editingGoal.id, {
          name,
          categoryId,
          targetMinor,
          targetDate: targetDate || null,
          clearTargetDate: !targetDate,
        });
      } else {
        await ipc.createSavingsGoal({
          budgetId,
          name,
          categoryId,
          targetMinor,
          targetDate: targetDate || null,
        });
      }
      setGoalModalOpen(false);
      setNotice(editingGoal ? 'Savings goal updated.' : 'Savings goal created.');
      await reload();
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  return (
    <div className="mx-auto max-w-6xl space-y-8">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">Goals &amp; Bills</h1>
          <p className="text-sm text-slate-500 dark:text-slate-400">
            Track savings goals funded by envelope Available balances, and review upcoming recurring bills detected locally.
          </p>
        </div>
        <Button onClick={openCreate} disabled={!budgetId || spendingCats.length === 0}>
          <Plus className="h-4 w-4" aria-hidden="true" /> New savings goal
        </Button>
      </div>

      {error && (
        <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
          {error}
        </div>
      )}
      {notice && (
        <div role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-200">
          {notice}
        </div>
      )}

      <section className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="flex items-center gap-2 text-base font-semibold text-slate-800 dark:text-slate-200">
            <Target className="h-4 w-4 text-accent-600" aria-hidden="true" /> Savings goals ({goals.length})
          </h2>
          <label className="flex items-center gap-2 text-xs text-slate-600 dark:text-slate-300">
            <input type="checkbox" checked={showArchived} onChange={(e) => setShowArchived(e.target.checked)} />
            Show archived goals
          </label>
        </div>

        {goals.length === 0 ? (
          <p className="rounded-lg border border-dashed border-slate-300 p-6 text-center text-sm text-slate-500 dark:border-slate-700">
            No savings goals yet. Create one to measure envelope Available against a target.
          </p>
        ) : (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {goals.map((g) => (
              <Card key={g.id} className={g.isArchived ? 'opacity-70' : ''}>
                <CardHeader
                  title={g.name}
                  description={`${g.categoryName} · target ${formatMoneyMinor(g.targetMinor, currencyCode)}`}
                  action={
                    <Badge variant={g.overdue ? 'warning' : g.percentComplete >= 100 ? 'success' : 'accent'}>
                      {g.percentComplete}%
                    </Badge>
                  }
                />
                <CardContent className="space-y-3 text-xs text-slate-600 dark:text-slate-300">
                  <div
                    role="progressbar"
                    aria-label={`Goal progress ${g.name}`}
                    aria-valuenow={g.percentComplete}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    className="h-2.5 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800"
                  >
                    <div className="h-full bg-accent-600" style={{ width: `${Math.min(100, g.percentComplete)}%` }} />
                  </div>
                  <div className="flex justify-between">
                    <span>Funded (Available): <strong>{formatMoneyMinor(g.fundedMinor, currencyCode)}</strong></span>
                    <span>Remaining: <strong>{formatMoneyMinor(g.remainingMinor, currencyCode)}</strong></span>
                  </div>
                  {g.targetDate ? (
                    <p className={g.overdue ? 'font-medium text-amber-700 dark:text-amber-300' : ''}>
                      Target date {g.targetDate}
                      {g.overdue
                        ? ` — overdue${g.remainingMinor > 0 ? `, need ${formatMoneyMinor(g.remainingMinor, currencyCode)} now` : ''}`
                        : g.monthlyNeededMinor !== null
                          ? ` — save ~${formatMoneyMinor(g.monthlyNeededMinor, currencyCode)}/mo (${g.monthsRemaining} mo)`
                          : ''}
                    </p>
                  ) : (
                    <p>No target date — set one to compute monthly savings needed.</p>
                  )}
                  <p className="text-slate-400">Trailing 3-mo avg spend: {formatMoneyMinor(g.avgMonthlySpendMinor, currencyCode)}/mo</p>
                  <div className="flex flex-wrap gap-2 pt-1">
                    <Button size="sm" variant="secondary" onClick={() => openEdit(g)}>Edit</Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => void ipc.archiveSavingsGoal(g.id, !g.isArchived).then(() => reload())}
                    >
                      <Archive className="h-3 w-3" aria-hidden="true" /> {g.isArchived ? 'Unarchive' : 'Archive'}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={`Delete goal ${g.name}`}
                      onClick={() => void ipc.deleteSavingsGoal(g.id).then(() => reload())}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                </CardContent>
              </Card>
            ))}
          </div>
        )}
      </section>

      <section className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-base font-semibold text-slate-800 dark:text-slate-200">Upcoming recurring bills</h2>
            <p className="text-xs text-slate-500 dark:text-slate-400">
              Detected locally from your transaction history (same detector used by AI bill tools) — nothing is auto-budgeted.
            </p>
          </div>
          <div className="flex gap-2">
            <Button size="sm" variant={daysAhead === 30 ? 'primary' : 'secondary'} onClick={() => setDaysAhead(30)}>
              Next 30 days
            </Button>
            <Button size="sm" variant={daysAhead === 60 ? 'primary' : 'secondary'} onClick={() => setDaysAhead(60)}>
              Next 60 days
            </Button>
          </div>
        </div>

        {bills.length === 0 ? (
          <p className="rounded-lg border border-dashed border-slate-300 p-6 text-center text-sm text-slate-500 dark:border-slate-700">
            No recurring bills expected in the next {daysAhead} days (needs ≥3 consistent weekly or monthly charges).
          </p>
        ) : (
          <Card>
            <CardContent className="overflow-x-auto p-0">
              <table className="w-full text-left text-sm">
                <thead>
                  <tr className="border-b border-slate-200 text-xs uppercase tracking-wide text-slate-500 dark:border-slate-800 dark:text-slate-400">
                    <th className="px-4 py-3">Payee</th>
                    <th className="px-4 py-3">Cadence</th>
                    <th className="px-4 py-3 text-right">Typical amount</th>
                    <th className="px-4 py-3">Last seen</th>
                    <th className="px-4 py-3">Expected next</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
                  {bills.map((b) => (
                    <tr key={`${b.payee}-${b.expectedNextDate}`}>
                      <td className="px-4 py-2.5 font-medium text-slate-900 dark:text-slate-100">
                        {b.payee} <span className="text-xs font-normal text-slate-400">({b.occurrences}×)</span>
                      </td>
                      <td className="px-4 py-2.5"><Badge variant="neutral">{b.cadence}</Badge></td>
                      <td className="px-4 py-2.5 text-right font-medium">{formatMoneyMinor(b.typicalAmountMinor, currencyCode)}</td>
                      <td className="px-4 py-2.5 text-slate-500">{b.lastSeenDate}</td>
                      <td className="px-4 py-2.5 text-slate-700 dark:text-slate-200">{b.expectedNextDate}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </CardContent>
          </Card>
        )}
      </section>

      {plaidRecurringEnabled && plaidItems.length > 0 && (
        <section className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-semibold text-slate-800 dark:text-slate-200">Plaid recurring streams (preview)</h2>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                Read-only Plaid recurring enrichment — never auto-posted to your budget.
              </p>
            </div>
            <div className="flex items-center gap-2">
              <Select
                aria-label="Item for Plaid recurring preview"
                value={previewItemId}
                onChange={(e) => {
                  setPreviewItemId(e.target.value);
                  setPreview(null);
                }}
              >
                {plaidItems.map((i) => (
                  <option key={i.itemId} value={i.itemId}>
                    {i.institutionName ?? i.itemId}
                  </option>
                ))}
              </Select>
              <Button
                size="sm"
                variant="secondary"
                onClick={() =>
                  void ipc
                    .plaidGetRecurringPreview(previewItemId)
                    .then(setPreview)
                    .catch((err) => setError(formatIpcError(err)))
                }
              >
                Load preview
              </Button>
            </div>
          </div>
          {preview && (
            <Card>
              <CardContent className="space-y-2 p-4 text-xs">
                <p className="text-slate-500">{preview.note}</p>
                {preview.streams.map((st, idx) => (
                  <div key={`${st.name}-${idx}`} className="flex flex-wrap items-center justify-between gap-2 rounded bg-slate-50 px-3 py-2 dark:bg-slate-950">
                    <span>
                      {st.name} <Badge variant="neutral">{st.frequency ?? st.kind}</Badge>
                    </span>
                    <span>
                      {st.averageAmountMinor !== null ? formatMoneyMinor(st.averageAmountMinor, currencyCode) : '—'} · next {st.nextDate ?? '—'}
                    </span>
                  </div>
                ))}
              </CardContent>
            </Card>
          )}
        </section>
      )}

      {goalModalOpen && (
        <div role="dialog" aria-modal="true" aria-label={editingGoal ? 'Edit savings goal' : 'New savings goal'} className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4">
          <Card className="animate-modal-in w-full max-w-md">
            <CardHeader
              title={editingGoal ? 'Edit savings goal' : 'New savings goal'}
              description="Funded amount = current envelope Available for the chosen category (clamped at zero)."
              action={<Button size="sm" variant="ghost" onClick={() => setGoalModalOpen(false)}>Close</Button>}
            />
            <CardContent>
              <form onSubmit={(e) => void submitGoal(e)} className="space-y-4">
                <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Goal name
                  <Input className="mt-1" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Emergency Fund" required maxLength={120} />
                </label>
                <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Spending category
                  <Select className="mt-1 w-full" value={categoryId} onChange={(e) => setCategoryId(e.target.value)}>
                    {spendingCats.map((c) => (
                      <option key={c.id} value={c.id}>{c.name}</option>
                    ))}
                  </Select>
                </label>
                <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Target amount ({currencyCode})
                  <Input className="mt-1" inputMode="decimal" value={targetDollars} onChange={(e) => setTargetDollars(e.target.value)} placeholder="1000.00" required />
                </label>
                <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Target date (optional)
                  <Input className="mt-1" type="date" value={targetDate} onChange={(e) => setTargetDate(e.target.value)} />
                </label>
                <div className="flex justify-end gap-2">
                  <Button type="button" variant="secondary" onClick={() => setGoalModalOpen(false)}>Cancel</Button>
                  <Button type="submit">Save goal</Button>
                </div>
              </form>
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );
}
