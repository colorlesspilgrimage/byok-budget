import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  Check,
  Loader2,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
  Target,
  X,
} from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor, parseMoneyToMinor, todayIsoDate } from '../../lib/money';
import type {
  AiSuggestionItem,
  BudgetMonthSummary,
  Category,
  SavingsGoalView,
  TransactionView,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Input, Select } from '../ui/input';
import { notifyChanged } from '../../lib/actions';
import { useDomainVersion } from '../../lib/queryStore';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

type FeedFilter = 'all' | 'uncategorized' | 'suggested';

export function FeedView({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
  onDataChanged,
  onOpenTransaction,
  onOpenBudgetGrid,
  onOpenGoalsModal,
  onAskAgent,
}: {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
  onDataChanged?: () => void;
  onOpenTransaction: (txn: TransactionView) => void;
  onOpenBudgetGrid: () => void;
  onOpenGoalsModal: () => void;
  onAskAgent: (prompt: string) => void;
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const version = useDomainVersion(['transactions', 'categories', 'goals', 'budgetMonth', 'ai'], ipc);
  const currentYm = todayIsoDate().slice(0, 7);
  const [filter, setFilter] = useState<FeedFilter>('all');
  const [searchInput, setSearchInput] = useState('');
  const [search, setSearch] = useState('');
  const [monthFilter, setMonthFilter] = useState(currentYm);
  const [useMonthFilter, setUseMonthFilter] = useState(true);
  const [limit, setLimit] = useState(150);

  const [items, setItems] = useState<TransactionView[]>([]);
  const [totalCount, setTotalCount] = useState(0);
  const [categories, setCategories] = useState<Category[]>([]);
  const [suggestions, setSuggestions] = useState<Map<string, AiSuggestionItem>>(new Map());
  const [goals, setGoals] = useState<SavingsGoalView[]>([]);
  const [summary, setSummary] = useState<BudgetMonthSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [aiBusy, setAiBusy] = useState(false);

  const [goalFormOpen, setGoalFormOpen] = useState(false);
  const [goalName, setGoalName] = useState('');
  const [goalTarget, setGoalTarget] = useState('');
  const [goalCategoryId, setGoalCategoryId] = useState('');
  const [goalDate, setGoalDate] = useState('');

  useEffect(() => {
    const t = setTimeout(() => {
      setSearch(searchInput.trim());
      setLimit(150);
    }, 220);
    return () => clearTimeout(t);
  }, [searchInput]);

  const loadContext = useCallback(async () => {
    try {
      const [tree, , gls, sum] = await Promise.all([
        ipc.listCategoryTree(budgetId),
        ipc.listAccounts(budgetId),
        ipc.getSavingsGoals(budgetId, false, null),
        ipc.getBudgetMonth(budgetId, monthFilter || currentYm),
      ]);
      setCategories(tree.categories.filter((c) => !c.isArchived));
      setGoals(gls);
      setSummary(sum);
    } catch {
      // Non-fatal context errors are surfaced via transaction list load below.
    }
  }, [ipc, budgetId, monthFilter, currentYm]);

  const loadFeed = useCallback(async () => {
    try {
      const [page, sugg] = await Promise.all([
        ipc.listTransactions(budgetId, {
          search: search || null,
          uncategorizedOnly: filter === 'uncategorized',
          month: useMonthFilter && monthFilter ? monthFilter : null,
          limit,
          offset: 0,
        }),
        ipc.aiListSuggestions(budgetId, 500),
      ]);
      setItems(page.items);
      setTotalCount(page.totalCount);
      setSuggestions(new Map(sugg.map((s) => [s.id, s])));
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setLoading(false);
    }
  }, [ipc, budgetId, search, filter, useMonthFilter, monthFilter, limit]);

  useEffect(() => {
    void loadContext();
    void loadFeed();
  }, [loadContext, loadFeed, version]);

  const visibleItems = useMemo(() => {
    if (filter !== 'suggested') return items;
    return items.filter((t) => suggestions.has(t.id) || t.suggestedCategoryId);
  }, [items, filter, suggestions]);

  const grouped = useMemo(() => {
    const map = new Map<string, TransactionView[]>();
    for (const t of visibleItems) {
      const list = map.get(t.postedDate) ?? [];
      list.push(t);
      map.set(t.postedDate, list);
    }
    return Array.from(map.entries());
  }, [visibleItems]);

  const expenseCategories = useMemo(
    () =>
      categories
        .filter((c) => !c.isIncome && !c.isCreditCardPayment)
        .sort((a, b) => a.name.localeCompare(b.name)),
    [categories],
  );
  const incomeCategories = useMemo(() => categories.filter((c) => c.isIncome), [categories]);

  async function changeCategory(txn: TransactionView, categoryId: string) {
    setBusyId(txn.id);
    setError(null);
    try {
      await ipc.updateTransaction(txn.id, {
        categoryId: categoryId || null,
        clearCategory: !categoryId,
      });
      await notifyChanged(ipc, ['transactions', 'budgetMonth', 'categories', 'ai'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusyId(null);
    }
  }

  async function acceptSuggestion(txnId: string) {
    setBusyId(txnId);
    setError(null);
    try {
      await ipc.aiAcceptSuggestions({ budgetId, transactionIds: [txnId] });
      await notifyChanged(ipc, ['transactions', 'budgetMonth', 'categories', 'ai', 'goals'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusyId(null);
    }
  }

  async function dismissSuggestion(txnId: string) {
    setBusyId(txnId);
    setError(null);
    try {
      await ipc.aiRejectSuggestions(budgetId, [txnId]);
      await notifyChanged(ipc, ['transactions', 'ai'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusyId(null);
    }
  }

  async function runAiCategorize() {
    setAiBusy(true);
    setNotice(null);
    setError(null);
    try {
      await ipc.aiEnqueueCategorizeJob(budgetId);
      setNotice('AI is categorizing your feed — suggestions appear inline as they arrive.');
      const started = Date.now();
      const poll = setInterval(async () => {
        try {
          const jobs = await ipc.aiListJobs(budgetId, 10);
          const active = jobs.some((j) => j.status === 'queued' || j.status === 'running');
          await loadFeed();
          await loadContext();
          if (!active || Date.now() - started > 120000) {
            clearInterval(poll);
            setAiBusy(false);
            setNotice(null);
            void notifyChanged(ipc, ['transactions', 'budgetMonth', 'categories', 'ai', 'goals'], onDataChanged);
          }
        } catch {
          clearInterval(poll);
          setAiBusy(false);
        }
      }, 1500);
    } catch (err) {
      setAiBusy(false);
      setError(formatIpcError(err));
    }
  }

  async function createGoal() {
    const targetMinor = parseMoneyToMinor(goalTarget);
    if (!goalName.trim() || !targetMinor || targetMinor <= 0 || !goalCategoryId) {
      setError('Enter a goal name, a positive target amount, and an envelope category.');
      return;
    }
    setError(null);
    try {
      await ipc.createSavingsGoal({
        budgetId,
        name: goalName.trim(),
        categoryId: goalCategoryId,
        targetMinor,
        targetDate: goalDate || null,
      });
      setGoalName('');
      setGoalTarget('');
      setGoalDate('');
      setGoalFormOpen(false);
      await notifyChanged(ipc, ['goals', 'budgetMonth'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  const filterChips: Array<{ id: FeedFilter; label: string }> = [
    { id: 'all', label: 'All activity' },
    { id: 'uncategorized', label: 'Uncategorized' },
    { id: 'suggested', label: `AI suggestions${suggestions.size ? ` (${suggestions.size})` : ''}` },
  ];

  return (
    <div className="space-y-5">
      {/* Envelope month summary — one ledger band, figures in editorial serif */}
      {summary && (
        <section
          aria-label="Month summary"
          className="overflow-hidden rounded-xl border border-slate-200 bg-white shadow-[0_1px_0_rgba(27,30,25,0.04)] dark:border-slate-800 dark:bg-slate-900"
        >
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-100 px-5 py-2 dark:border-slate-800">
            <span className="text-[10px] font-medium tracking-[0.16em] text-slate-400 uppercase">
              This month{monthFilter ? ` · ${monthFilter}` : ''}
            </span>
            <span className="text-[11px] text-slate-400">Click a figure to open the envelope budget</span>
          </div>
          <div className="grid grid-cols-2 sm:grid-cols-4 sm:divide-x sm:divide-slate-100 dark:sm:divide-slate-800">
            <button
              type="button"
              onClick={onOpenBudgetGrid}
              className="cursor-pointer px-5 py-4 text-left transition-colors hover:bg-slate-50 dark:hover:bg-slate-800/40"
            >
              <div className="text-[10px] font-medium tracking-[0.14em] text-slate-500 uppercase dark:text-slate-400">
                Ready to Assign
              </div>
              <div
                className={`font-display mt-1.5 text-3xl leading-none font-medium ${
                  summary.rtaMinor < 0 ? 'text-red-600' : 'text-accent-700 dark:text-accent-300'
                }`}
              >
                {formatMoneyMinor(summary.rtaMinor, currencyCode)}
              </div>
            </button>
            <button
              type="button"
              onClick={onOpenBudgetGrid}
              className="cursor-pointer px-5 py-4 text-left transition-colors hover:bg-slate-50 dark:hover:bg-slate-800/40"
            >
              <div className="text-[10px] font-medium tracking-[0.14em] text-slate-500 uppercase dark:text-slate-400">
                Assigned
              </div>
              <div className="font-display mt-1.5 text-3xl leading-none font-medium text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(summary.budgetedTotalMinor, currencyCode)}
              </div>
            </button>
            <button
              type="button"
              onClick={onOpenBudgetGrid}
              className="cursor-pointer px-5 py-4 text-left transition-colors hover:bg-slate-50 dark:hover:bg-slate-800/40"
            >
              <div className="text-[10px] font-medium tracking-[0.14em] text-slate-500 uppercase dark:text-slate-400">
                Spent
              </div>
              <div className="font-display mt-1.5 text-3xl leading-none font-medium text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(Math.abs(summary.activityTotalMinor), currencyCode)}
              </div>
            </button>
            <button
              type="button"
              onClick={onOpenBudgetGrid}
              className="flex cursor-pointer flex-col justify-center bg-[var(--rail)] px-5 py-4 text-left transition-colors hover:bg-[var(--rail-raised)]"
            >
              <span className="font-display text-base font-medium text-[var(--rail-ink)]">
                Envelope budget →
              </span>
              <span className="mt-0.5 text-[11px] text-[var(--rail-muted)]">
                Allocate, plan with AI, move money
              </span>
            </button>
          </div>
        </section>
      )}

      {/* Goal strip — tracked inline and by the agent */}
      <section
        aria-label="Savings goals"
        className="rounded-xl border border-slate-200 bg-white p-4 shadow-[0_1px_0_rgba(27,30,25,0.04)] dark:border-slate-800 dark:bg-slate-900"
      >
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-baseline gap-2.5">
            <Target className="h-4 w-4 translate-y-0.5 text-accent-600" aria-hidden="true" />
            <h2 className="font-display text-lg leading-none font-medium text-slate-900 dark:text-slate-100">
              Agent-tracked goals
            </h2>
            <span className="text-[11px] text-slate-400">click a goal to ask your agent</span>
          </div>
          <div className="flex gap-1.5">
            <Button type="button" size="sm" variant="ghost" onClick={() => setGoalFormOpen((o) => !o)}>
              <Plus className="h-3.5 w-3.5" aria-hidden="true" /> New goal
            </Button>
            <Button type="button" size="sm" variant="ghost" onClick={onOpenGoalsModal}>
              Manage goals &amp; bills
            </Button>
          </div>
        </div>

        {goals.length === 0 ? (
          <p className="py-1 text-xs text-slate-500 dark:text-slate-400">
            No savings goals yet. Create one above or ask your agent in the panel to set a savings target.
          </p>
        ) : (
          <div className="flex gap-2.5 overflow-x-auto pb-1">
            {goals.map((g) => (
              <button
                key={g.id}
                type="button"
                onClick={() =>
                  onAskAgent(
                    `How is my ${g.name} savings goal tracking? It's at ${g.percentComplete}% ($${(g.fundedMinor / 100).toFixed(2)} of $${(g.targetMinor / 100).toFixed(2)}). Should I adjust my allocation this month?`,
                  )
                }
                className="w-56 shrink-0 cursor-pointer rounded-lg border border-slate-200 bg-slate-50/70 p-3 text-left transition-colors hover:border-accent-400 dark:border-slate-800 dark:bg-slate-950/60"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-xs font-semibold text-slate-800 dark:text-slate-100">{g.name}</span>
                  <span className="font-display shrink-0 text-sm font-medium text-accent-700 dark:text-accent-300">
                    {g.percentComplete}%
                  </span>
                </div>
                <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800">
                  <div
                    className="h-full rounded-full bg-gradient-to-r from-accent-500 to-accent-600 transition-all duration-300"
                    style={{ width: `${Math.min(100, Math.max(0, g.percentComplete))}%` }}
                  />
                </div>
                <p className="mt-1.5 text-[11px] text-slate-500 dark:text-slate-400">
                  {formatMoneyMinor(g.fundedMinor, currencyCode)} of {formatMoneyMinor(g.targetMinor, currencyCode)}
                </p>
              </button>
            ))}
          </div>
        )}

        {goalFormOpen && (
          <div className="mt-3 grid gap-2 rounded-xl bg-slate-50 p-3 sm:grid-cols-4 dark:bg-slate-950">
            <Input
              aria-label="Goal name"
              placeholder="Goal name (e.g. Emergency Fund)"
              value={goalName}
              onChange={(e) => setGoalName(e.target.value)}
            />
            <Input
              aria-label="Goal target amount"
              placeholder="Target amount ($)"
              value={goalTarget}
              onChange={(e) => setGoalTarget(e.target.value)}
              inputMode="decimal"
            />
            <Select
              aria-label="Goal envelope category"
              value={goalCategoryId}
              onChange={(e) => setGoalCategoryId(e.target.value)}
            >
              <option value="">Choose envelope…</option>
              {expenseCategories.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </Select>
            <div className="flex gap-2">
              <Input
                aria-label="Goal target date"
                type="date"
                value={goalDate}
                onChange={(e) => setGoalDate(e.target.value)}
              />
              <Button type="button" size="sm" onClick={() => void createGoal()}>
                Save
              </Button>
            </div>
          </div>
        )}
      </section>

      {/* Feed toolbar */}
      <div className="space-y-2.5 rounded-xl border border-slate-200 bg-white p-3 shadow-[0_1px_0_rgba(27,30,25,0.04)] dark:border-slate-800 dark:bg-slate-900">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-0.5 rounded-lg bg-slate-100 p-0.5 dark:bg-slate-800">
            {filterChips.map((chip) => (
              <button
                key={chip.id}
                type="button"
                onClick={() => {
                  setFilter(chip.id);
                  setLimit(150);
                }}
                className={`cursor-pointer rounded-md px-2.5 py-1 text-xs font-medium transition-colors ${
                  filter === chip.id
                    ? 'bg-white text-slate-900 shadow-[0_1px_0_rgba(27,30,25,0.08)] dark:bg-slate-950 dark:text-slate-100'
                    : 'text-slate-500 hover:text-slate-800 dark:text-slate-400 dark:hover:text-slate-200'
                }`}
              >
                {chip.label}
              </button>
            ))}
          </div>
          <Button type="button" size="sm" variant="secondary" disabled={aiBusy} onClick={() => void runAiCategorize()}>
            {aiBusy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Sparkles className="h-3.5 w-3.5" />}
            Categorize with AI
          </Button>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="relative min-w-44 flex-1">
            <Search className="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
            <Input
              aria-label="Search feed"
              placeholder="Search payee, memo…"
              value={searchInput}
              onChange={(e) => setSearchInput(e.target.value)}
              className="h-8 w-full pl-8 text-xs"
            />
          </div>
          <label className="flex items-center gap-1.5 text-xs text-slate-500 dark:text-slate-400">
            <input
              type="checkbox"
              checked={useMonthFilter}
              onChange={(e) => setUseMonthFilter(e.target.checked)}
              className="accent-accent-600"
            />
            This month
          </label>
          {useMonthFilter && (
            <input
              type="month"
              aria-label="Feed month"
              value={monthFilter}
              onChange={(e) => setMonthFilter(e.target.value)}
              className="h-8 rounded-md border border-slate-200 bg-white px-2 text-xs dark:border-slate-700 dark:bg-slate-950"
            />
          )}
        </div>
      </div>

      {notice && <p role="status" className="text-xs text-accent-700 dark:text-accent-300">{notice}</p>}
      {error && (
        <p role="alert" className="rounded-lg bg-red-50 p-3 text-xs text-red-700 dark:bg-red-950 dark:text-red-300">
          {error}
        </p>
      )}

      {/* Date-grouped transaction feed */}
      <div className="overflow-hidden rounded-xl border border-slate-200 bg-white shadow-[0_1px_0_rgba(27,30,25,0.04)] dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between border-b border-slate-100 px-5 py-3 dark:border-slate-800">
          <h2 className="font-display text-lg leading-none font-medium text-slate-900 dark:text-slate-100">
            Transactions
          </h2>
          <span className="text-[11px] text-slate-500 dark:text-slate-400">
            {totalCount} in view
          </span>
        </div>
        {loading ? (
          <div className="flex items-center justify-center gap-2 py-16 text-sm text-slate-500">
            <Loader2 className="h-4 w-4 animate-spin" /> Loading feed…
          </div>
        ) : grouped.length === 0 ? (
          <div className="py-14 text-center">
            <RefreshCw className="mx-auto mb-2 h-6 w-6 text-slate-300" aria-hidden="true" />
            <p className="font-display text-base font-medium text-slate-600 dark:text-slate-300">
              Nothing matches this feed view
            </p>
            <p className="mt-1 text-xs text-slate-400">
              Connect a bank, import a CSV, or add a transaction — AI categorization starts automatically.
            </p>
          </div>
        ) : (
          grouped.map(([date, txns]) => {
            const dayNet = txns.reduce((acc, t) => acc + t.amountMinor, 0);
            return (
              <div key={date}>
                <div className="sticky top-0 z-[1] flex items-center justify-between border-y border-slate-100 bg-slate-50/95 px-5 py-1.5 text-[10px] font-semibold tracking-[0.12em] text-slate-500 uppercase backdrop-blur-xs dark:border-slate-800 dark:bg-slate-950/95 dark:text-slate-400">
                  <span>{formatDateHeading(date)}</span>
                  <span className="font-display text-[11px] tracking-normal text-slate-400 normal-case">
                    {formatMoneyMinor(dayNet, currencyCode, true)}
                  </span>
                </div>
                <ul className="divide-y divide-slate-100 dark:divide-slate-800/70">
                  {txns.map((t) => {
                    const sugg = suggestions.get(t.id);
                    const suggCatId = sugg?.suggestedCategoryId ?? t.suggestedCategoryId ?? null;
                    const suggCatName =
                      sugg?.suggestedCategoryName ??
                      categories.find((c) => c.id === suggCatId)?.name ??
                      'Suggested category';
                    const confidence = t.aiConfidence ?? sugg?.aiConfidence ?? null;
                    const catOptions = t.amountMinor >= 0 ? [...incomeCategories, ...expenseCategories] : [...expenseCategories, ...incomeCategories];
                    const busy = busyId === t.id;
                    return (
                      <li
                        key={t.id}
                        data-testid={`feed-txn-${t.id}`}
                        className="group px-5 py-3.5 transition-colors hover:bg-slate-50/80 dark:hover:bg-slate-800/40"
                      >
                        <div className="flex items-start justify-between gap-3">
                          <button
                            type="button"
                            onClick={() => onOpenTransaction(t)}
                            className="min-w-0 flex-1 cursor-pointer text-left"
                          >
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="truncate text-sm font-semibold text-slate-900 dark:text-slate-100">
                                {t.payeeName || t.rawPayee || 'Unnamed payee'}
                              </span>
                              {t.pending !== 0 && <Badge variant="warning">Pending</Badge>}
                              {t.source !== 'manual' && (
                                <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] uppercase tracking-wide text-slate-500 dark:bg-slate-800 dark:text-slate-400">
                                  {t.source}
                                </span>
                              )}
                            </div>
                            <p className="mt-0.5 truncate text-xs text-slate-500 dark:text-slate-400">
                              {t.accountName}
                              {t.memo ? ` · ${t.memo}` : ''}
                            </p>
                          </button>

                          <div className="flex items-center gap-2.5">
                            <Select
                              aria-label={`Category for ${t.payeeName || t.rawPayee}`}
                              value={t.categoryId ?? ''}
                              disabled={busy || t.splits.length > 0}
                              onChange={(e) => void changeCategory(t, e.target.value)}
                              className="h-8 w-40 border-slate-200 text-xs dark:border-slate-700"
                            >
                              <option value="">Uncategorized</option>
                              {catOptions.map((c) => (
                                <option key={c.id} value={c.id}>
                                  {c.name}
                                </option>
                              ))}
                            </Select>
                            <span
                              className={`font-display w-24 text-right text-base font-medium tabular-nums ${
                                t.amountMinor > 0
                                  ? 'text-emerald-700 dark:text-emerald-400'
                                  : 'text-slate-900 dark:text-slate-100'
                              }`}
                            >
                              {formatMoneyMinor(t.amountMinor, currencyCode, true)}
                            </span>
                          </div>
                        </div>

                        {suggCatId && (
                          <div className="mt-2 flex flex-wrap items-center gap-2 rounded-lg bg-accent-50/80 px-2.5 py-1.5 text-xs dark:bg-accent-950/40">
                            <Sparkles className="h-3.5 w-3.5 text-accent-600" aria-hidden="true" />
                            <span className="font-medium text-accent-900 dark:text-accent-100">
                              AI suggests: {suggCatName}
                            </span>
                            {confidence !== null && (
                              <span className="text-[11px] text-accent-700/80 dark:text-accent-300/80">
                                {Math.round(confidence * 100)}% confidence
                              </span>
                            )}
                            <div className="ml-auto flex items-center gap-1">
                              <Button
                                type="button"
                                size="sm"
                                className="h-6 px-2 text-[11px]"
                                disabled={busy}
                                onClick={() => void acceptSuggestion(t.id)}
                              >
                                <Check className="h-3 w-3" aria-hidden="true" /> Accept
                              </Button>
                              <Button
                                type="button"
                                size="sm"
                                variant="ghost"
                                className="h-6 px-2 text-[11px]"
                                disabled={busy}
                                onClick={() => void dismissSuggestion(t.id)}
                              >
                                <X className="h-3 w-3" aria-hidden="true" /> Dismiss
                              </Button>
                            </div>
                          </div>
                        )}
                      </li>
                    );
                  })}
                </ul>
              </div>
            );
          })
        )}
      </div>

      {items.length < totalCount && (
        <div className="flex justify-center pt-1">
          <Button type="button" variant="secondary" size="sm" onClick={() => setLimit((l) => l + 150)}>
            Load more ({items.length} of {totalCount})
          </Button>
        </div>
      )}
    </div>
  );
}

function formatDateHeading(iso: string): string {
  const d = new Date(`${iso}T12:00:00Z`);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleDateString(undefined, {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    year: 'numeric',
    timeZone: 'UTC',
  });
}
