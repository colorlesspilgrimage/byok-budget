import { useCallback, useEffect, useMemo, useState } from 'react';
import { Play, RotateCcw, Sparkles, Square, Undo2, X } from 'lucide-react';
import type { IpcBridge } from '../lib/ipc';
import { formatIpcError } from '../lib/ipc';
import { formatMoneyMinor } from '../lib/money';
import type {
  AiJobRow,
  AiProviderView,
  AiReviewCounts,
  AiRoutingView,
  AiSettings,
  AiSuggestionItem,
  Category,
} from '../types';
import { Badge } from './ui/badge';
import { Button } from './ui/button';
import { Card, CardContent, CardHeader } from './ui/card';
import { Input } from './ui/input';
import { confidenceBadgeVariant, isLocalBaseUrl } from './ai/aiFormat';
import { notifyChanged } from '../lib/actions';
import { useDomainVersion } from '../lib/queryStore';
import { useOptionalWorkspace, useResolvedIpc } from '../lib/workspace';

interface JobResultSummary {
  processedCount?: number;
  suggestedCount?: number;
  autoAppliedCount?: number;
  skippedCount?: number;
  estimatedCostMicros?: number;
  costCapReached?: boolean;
  cancelled?: boolean;
  errors?: string[];
}

function parseJobResult(job: AiJobRow): JobResultSummary | null {
  if (!job.resultJson) return null;
  try {
    return JSON.parse(job.resultJson) as JobResultSummary;
  } catch {
    return null;
  }
}

export function AiReviewPage({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  onDataChanged,
}: {
  ipc?: IpcBridge;
  budgetId?: string | null;
  onDataChanged?: () => void;
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? null;
  const version = useDomainVersion(['ai', 'transactions', 'categories'], ipc);
  const [settings, setSettings] = useState<AiSettings | null>(null);
  const [routing, setRouting] = useState<AiRoutingView | null>(null);
  const [providers, setProviders] = useState<AiProviderView[]>([]);
  const [counts, setCounts] = useState<AiReviewCounts | null>(null);
  const [suggestions, setSuggestions] = useState<AiSuggestionItem[]>([]);
  const [categories, setCategories] = useState<Category[]>([]);
  const [jobs, setJobs] = useState<AiJobRow[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [categoryOverrides, setCategoryOverrides] = useState<Record<string, string>>({});
  const [applyCleanedPayee, setApplyCleanedPayee] = useState(true);
  const [limitInput, setLimitInput] = useState('200');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    try {
      const [s, r, p, jobList] = await Promise.all([
        ipc.aiGetSettings(),
        ipc.aiGetRouting(),
        ipc.aiListProviders(),
        ipc.aiListJobs(budgetId || null, 20),
      ]);
      setSettings(s);
      setRouting(r);
      setProviders(p);
      setJobs(jobList);

      if (budgetId) {
        // Fetch suggestions after job list so any synchronous mock tick is reflected.
        const [c, items, tree] = await Promise.all([
          ipc.aiReviewCounts(budgetId),
          ipc.aiListSuggestions(budgetId, 200),
          ipc.listCategoryTree(budgetId),
        ]);
        setCounts(c);
        setSuggestions(items);
        setCategories(tree.categories);
        const validIds = new Set(items.map((i) => i.id));
        setSelected((prev) => new Set(Array.from(prev).filter((id) => validIds.has(id))));
      } else {
        setCounts(null);
        setSuggestions([]);
        setCategories([]);
        setSelected(new Set());
      }
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc, budgetId]);

  useEffect(() => {
    void loadAll();
  }, [loadAll, version]);

  const activeJobs = useMemo(
    () => jobs.filter((j) => j.status === 'queued' || j.status === 'running'),
    [jobs],
  );
  const hasActiveJob = activeJobs.length > 0;

  useEffect(() => {
    if (!hasActiveJob) return;
    const interval = setInterval(() => {
      void loadAll();
    }, 1500);
    return () => clearInterval(interval);
  }, [hasActiveJob, loadAll]);

  const lastSettledJob = useMemo(
    () =>
      jobs.find(
        (j) => j.status === 'succeeded' || j.status === 'failed' || j.status === 'cancelled',
      ) ?? null,
    [jobs],
  );

  const categorizeRoute = routing?.routes.find((r) => r.task === 'categorize') ?? null;
  const routeProvider = categorizeRoute?.providerId
    ? providers.find((p) => p.id === categorizeRoute.providerId) ?? null
    : null;

  let runDisabledReason: { code: string; text: string } | null = null;
  if (!categorizeRoute || categorizeRoute.source === 'unrouted' || !categorizeRoute.providerId) {
    runDisabledReason = {
      code: 'ai-unrouted',
      text: 'Categorize route is unrouted. Configure a default provider/model or categorize override in AI Settings.',
    };
  } else if (settings?.localOnlyMode && routeProvider && !isLocalBaseUrl(routeProvider.baseUrl)) {
    runDisabledReason = {
      code: 'ai-local-only-blocked',
      text: `Local-only mode blocks the cloud categorize provider (${routeProvider.name}). Switch to a local provider or disable local-only mode.`,
    };
  }
  if (!runDisabledReason && routeProvider && !routeProvider.hasKey) {
    runDisabledReason = {
      code: 'ai-missing-credential',
      text: `No API key or subscription token saved for ${routeProvider.name}. Add and verify a credential in AI Settings to run AI.`,
    };
  }

  const threshold = settings?.autoApplyThreshold ?? 0.9;

  async function updateSettingsPatch(patch: Parameters<IpcBridge['aiUpdateSettings']>[0]) {
    try {
      const next = await ipc.aiUpdateSettings(patch);
      setSettings(next);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function runAi() {
    if (!budgetId || runDisabledReason) return;
    const parsed = Number(limitInput);
    const limit = Number.isFinite(parsed) && parsed > 0 ? Math.round(parsed) : 200;
    setBusy(true);
    setNotice(null);
    try {
      await ipc.aiEnqueueCategorizeJob(budgetId, { limit, lane: 'interactive' });
      await loadAll();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function cancelJob(jobId: string) {
    try {
      await ipc.aiCancelJob(jobId);
      await loadAll();
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function runReviewBatch(ids: string[], actionFn: () => Promise<string>) {
    if (!budgetId || ids.length === 0) return;
    setBusy(true);
    try {
      setNotice(await actionFn());
      setSelected((prev) => {
        const next = new Set(prev);
        for (const id of ids) next.delete(id);
        return next;
      });
      await loadAll();
      await notifyChanged(ipc, ['transactions', 'budgetMonth', 'ai', 'categories', 'goals'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function acceptIds(ids: string[]) {
    if (!budgetId) return;
    await runReviewBatch(ids, async () => {
      const res = await ipc.aiAcceptSuggestions({
        budgetId,
        transactionIds: ids,
        applyCleanedPayee,
        categoryOverrides,
      });
      return `Accepted ${res.acceptedCount} suggestion(s).`;
    });
  }

  async function rejectIds(ids: string[]) {
    if (!budgetId) return;
    await runReviewBatch(ids, async () => {
      const n = await ipc.aiRejectSuggestions(budgetId, ids);
      return `Dismissed ${n} suggestion(s).`;
    });
  }

  async function resetDismissals() {
    if (!budgetId) return;
    try {
      const n = await ipc.aiResetDismissals(budgetId);
      setNotice(`Cleared ${n} dismissal(s).`);
      await loadAll();
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function undoLastBatch() {
    if (!budgetId) return;
    setBusy(true);
    try {
      const batches = await ipc.listChangeBatches(budgetId, 50);
      const target = batches.find((b) => b.source === 'ai_proposal' && !b.undoneAt);
      if (!target) {
        setNotice('No un-undone AI batch found to undo.');
        return;
      }
      await ipc.undoChangeBatch(budgetId, target.id);
      setNotice(`Undid: ${target.description}`);
      setSelected(new Set());
      await loadAll();
      await notifyChanged(ipc, ['transactions', 'budgetMonth', 'ai', 'categories', 'goals'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  const selectableCategories = categories.filter(
    (c) => c.isArchived === 0 && c.isCreditCardPayment === 0,
  );
  const allSelected =
    suggestions.length > 0 && suggestions.every((s) => selected.has(s.id));
  const activeJob = activeJobs[0] ?? null;
  const lastResult = lastSettledJob ? parseJobResult(lastSettledJob) : null;
  const costCapMessage =
    lastResult?.costCapReached ||
    lastSettledJob?.lastError?.includes('ai_cost_cap_exceeded') ||
    lastResult?.errors?.some((e) => e.includes('ai_cost_cap_exceeded'))
      ? 'Monthly AI cost cap reached (ai_cost_cap_exceeded). Raise or clear the cap in AI Settings.'
      : null;

  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="flex items-center gap-2 text-xl font-semibold text-slate-900 dark:text-slate-100">
            <Sparkles className="h-5 w-5 text-accent-600" aria-hidden="true" />
            AI Review
          </h1>
          <p className="text-sm text-slate-500 dark:text-slate-400">
            Review AI category suggestions before applying them. Categories are only changed when accepted (unless auto-apply is on).
          </p>
        </div>
        <Button
          size="sm"
          variant="secondary"
          disabled={!budgetId || busy}
          onClick={() => void undoLastBatch()}
        >
          <Undo2 className="h-3.5 w-3.5" aria-hidden="true" /> Undo last AI batch
        </Button>
      </div>

      {error && (
        <div
          role="alert"
          className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
        >
          {error}
        </div>
      )}
      {notice && (
        <div className="rounded-lg bg-emerald-50 px-3 py-2 text-sm text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300">
          {notice}
        </div>
      )}

      <Card>
        <CardHeader title="Review queue & run controls" description="Eligible uncategorized transactions and pending suggestions." />
        <CardContent className="space-y-4">
          <div className="grid grid-cols-3 gap-3 sm:max-w-lg">
            <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-800/50">
              <div className="text-xs text-slate-500 dark:text-slate-400">Eligible</div>
              <div data-testid="eligible-count" className="text-xl font-semibold">
                {counts?.eligibleCount ?? 0}
              </div>
            </div>
            <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-800/50">
              <div className="text-xs text-slate-500 dark:text-slate-400">Suggestions</div>
              <div data-testid="suggestion-count" className="text-xl font-semibold">
                {counts?.suggestionCount ?? suggestions.length}
              </div>
            </div>
            <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-800/50">
              <div className="text-xs text-slate-500 dark:text-slate-400">Dismissed</div>
              <div data-testid="dismissed-count" className="text-xl font-semibold">
                {counts?.dismissedCount ?? 0}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-4">
            <Button
              size="sm"
              variant="ghost"
              disabled={!budgetId}
              onClick={() => void resetDismissals()}
            >
              <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" /> Reset dismissals
            </Button>
            <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
              <input
                type="checkbox"
                checked={settings?.autoApplyEnabled ?? false}
                onChange={(e) => void updateSettingsPatch({ autoApplyEnabled: e.target.checked })}
              />
              Auto-apply high-confidence suggestions
            </label>
            <div className="flex items-center gap-2">
              <label htmlFor="auto-apply-threshold" className="text-xs text-slate-600 dark:text-slate-300">
                Auto-apply threshold
              </label>
              <Input
                id="auto-apply-threshold"
                type="number"
                min={0}
                max={1}
                step={0.05}
                value={threshold}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  if (Number.isFinite(v) && v >= 0 && v <= 1) {
                    void updateSettingsPatch({ autoApplyThreshold: v });
                  }
                }}
                className="w-24"
              />
            </div>
          </div>

          <div className="rounded-lg border border-slate-200 p-4 dark:border-slate-800">
            <div className="flex flex-wrap items-end gap-3">
              <div>
                <label htmlFor="ai-run-limit" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Max transactions (limit)
                </label>
                <Input
                  id="ai-run-limit"
                  type="number"
                  min={1}
                  max={5000}
                  value={limitInput}
                  onChange={(e) => setLimitInput(e.target.value)}
                  className="w-36"
                />
              </div>
              <Button disabled={!!runDisabledReason || busy || !budgetId} onClick={() => void runAi()}>
                <Play className="h-4 w-4" aria-hidden="true" /> Run AI
              </Button>
              {categorizeRoute && (
                <span className="text-xs text-slate-500 dark:text-slate-400">
                  Route:{' '}
                  {routeProvider
                    ? `${routeProvider.name} · ${categorizeRoute.model ?? ''}`
                    : 'unrouted'}{' '}
                  ({categorizeRoute.source})
                </span>
              )}
            </div>
            {runDisabledReason && (
              <p
                data-testid="run-ai-disabled-reason"
                data-reason={runDisabledReason.code}
                className="mt-2 text-xs text-amber-700 dark:text-amber-300"
              >
                {runDisabledReason.text}{' '}
                <span className="font-mono">({runDisabledReason.code})</span>
              </p>
            )}

            {activeJob && (
              <div className="mt-4 space-y-2 rounded-lg bg-accent-50/60 p-3 dark:bg-accent-950/30">
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <span className="font-medium text-slate-800 dark:text-slate-100">
                    AI job {activeJob.status} · {activeJob.progressDone}/{activeJob.progressTotal || '?'} transactions
                  </span>
                  <Button size="sm" variant="secondary" onClick={() => void cancelJob(activeJob.id)}>
                    <Square className="h-3 w-3" aria-hidden="true" /> Cancel
                  </Button>
                </div>
                <div
                  role="progressbar"
                  aria-label="Active AI job progress"
                  aria-valuenow={activeJob.progressDone}
                  aria-valuemin={0}
                  aria-valuemax={Math.max(1, activeJob.progressTotal)}
                  className="h-2 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-700"
                >
                  <div
                    className="h-full bg-accent-600 transition-all"
                    style={{
                      width: `${activeJob.progressTotal > 0 ? Math.min(100, (activeJob.progressDone / activeJob.progressTotal) * 100) : 5}%`,
                    }}
                  />
                </div>
              </div>
            )}

            {lastSettledJob && (
              <div className="mt-3 space-y-1 text-xs text-slate-600 dark:text-slate-300">
                <div>
                  Last job: <Badge variant={lastSettledJob.status === 'succeeded' ? 'success' : lastSettledJob.status === 'failed' ? 'warning' : 'neutral'}>{lastSettledJob.status}</Badge>{' '}
                  {lastResult && (
                    <span>
                      processed {lastResult.processedCount ?? 0}, suggested {lastResult.suggestedCount ?? 0}
                      {lastResult.autoAppliedCount ? `, auto-applied ${lastResult.autoAppliedCount}` : ''}
                    </span>
                  )}
                </div>
                {costCapMessage && (
                  <p className="font-medium text-amber-700 dark:text-amber-300">{costCapMessage}</p>
                )}
                {lastSettledJob.lastError && !costCapMessage && (
                  <p className="text-red-600 dark:text-red-400">{lastSettledJob.lastError}</p>
                )}
              </div>
            )}
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title={`Suggestions (${suggestions.length})`}
          description="Accept suggested categories, override them per row, or dismiss to exclude from future runs."
          action={
            <div className="flex flex-wrap items-center gap-3">
              <label className="flex items-center gap-1.5 text-xs font-normal text-slate-600 dark:text-slate-300">
                <input
                  type="checkbox"
                  checked={applyCleanedPayee}
                  onChange={(e) => setApplyCleanedPayee(e.target.checked)}
                />
                Apply cleaned payee
              </label>
              <Button
                size="sm"
                disabled={selected.size === 0 || busy}
                onClick={() => void acceptIds(Array.from(selected))}
              >
                Accept selected ({selected.size})
              </Button>
              <Button
                size="sm"
                variant="secondary"
                disabled={selected.size === 0 || busy}
                onClick={() => void rejectIds(Array.from(selected))}
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" /> Reject selected
              </Button>
            </div>
          }
        />
        <CardContent>
          {suggestions.length === 0 ? (
            <p className="text-sm text-slate-500 dark:text-slate-400">
              No pending AI suggestions. Run AI on uncategorized transactions to generate suggestions.
            </p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-sm">
                <thead className="text-xs uppercase text-slate-500 dark:text-slate-400">
                  <tr>
                    <th className="py-2 pr-2">
                      <input
                        type="checkbox"
                        aria-label="Select all suggestions"
                        checked={allSelected}
                        onChange={(e) => {
                          if (e.target.checked) {
                            setSelected(new Set(suggestions.map((s) => s.id)));
                          } else {
                            setSelected(new Set());
                          }
                        }}
                      />
                    </th>
                    <th className="py-2 pr-3">Date</th>
                    <th className="py-2 pr-3">Payee</th>
                    <th className="py-2 pr-3">Amount</th>
                    <th className="py-2 pr-3">Suggested category</th>
                    <th className="py-2 pr-3">Confidence</th>
                    <th className="py-2 pr-3">Cleaned payee</th>
                    <th className="py-2 pr-3">Override category</th>
                    <th className="py-2">Actions</th>
                  </tr>
                </thead>
                <tbody>
                  {suggestions.map((s) => {
                    const conf = s.aiConfidence ?? 0;
                    return (
                      <tr key={s.id} className="border-t border-slate-100 align-middle dark:border-slate-800">
                        <td className="py-2 pr-2">
                          <input
                            type="checkbox"
                            aria-label={`Select suggestion for ${s.rawPayee}`}
                            checked={selected.has(s.id)}
                            onChange={(e) => {
                              setSelected((prev) => {
                                const next = new Set(prev);
                                if (e.target.checked) next.add(s.id);
                                else next.delete(s.id);
                                return next;
                              });
                            }}
                          />
                        </td>
                        <td className="py-2 pr-3 whitespace-nowrap text-xs">{s.postedDate}</td>
                        <td className="py-2 pr-3">
                          <div className="font-medium">{s.payeeDisplay || s.rawPayee}</div>
                          {s.currentCategoryName && (
                            <div className="text-[11px] text-slate-400">now: {s.currentCategoryName}</div>
                          )}
                        </td>
                        <td className="py-2 pr-3 whitespace-nowrap">{formatMoneyMinor(s.amountMinor)}</td>
                        <td className="py-2 pr-3 font-medium text-accent-700 dark:text-accent-300">
                          {s.suggestedCategoryName ?? '—'}
                        </td>
                        <td className="py-2 pr-3">
                          <Badge variant={confidenceBadgeVariant(conf, threshold)}>
                            {Math.round(conf * 100)}%
                          </Badge>
                        </td>
                        <td className="py-2 pr-3 text-xs">{s.suggestedPayee ?? '—'}</td>
                        <td className="py-2 pr-3">
                          <select
                            aria-label={`Category override for ${s.rawPayee}`}
                            value={categoryOverrides[s.id] ?? ''}
                            onChange={(e) => {
                              const v = e.target.value;
                              setCategoryOverrides((prev) => {
                                const next = { ...prev };
                                if (v) next[s.id] = v;
                                else delete next[s.id];
                                return next;
                              });
                            }}
                            className="rounded-lg border border-slate-300 bg-white px-2 py-1 text-xs dark:border-slate-700 dark:bg-slate-900"
                          >
                            <option value="">Suggested category</option>
                            {selectableCategories.map((c) => (
                              <option key={c.id} value={c.id}>
                                {c.name}
                              </option>
                            ))}
                          </select>
                        </td>
                        <td className="py-2 whitespace-nowrap">
                          <div className="flex gap-1.5">
                            <Button
                              size="sm"
                              variant="secondary"
                              disabled={busy}
                              onClick={() => void acceptIds([s.id])}
                            >
                              Accept
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              disabled={busy}
                              onClick={() => void rejectIds([s.id])}
                            >
                              Reject
                            </Button>
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
