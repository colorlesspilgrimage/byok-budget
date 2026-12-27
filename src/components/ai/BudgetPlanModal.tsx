import { useEffect, useState, type JSX } from 'react';
import { Sparkles, X } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { currentYm, formatMoneyMinor, minorToDecimalString, parseMoneyToMinor } from '../../lib/money';
import type { AiProposalView, AllocationItemInput, BudgetPlanPreview } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input } from '../ui/input';

function amountsFromPreview(preview: BudgetPlanPreview): Record<string, string> {
  return Object.fromEntries(
    preview.items.map((item) => [item.categoryId, minorToDecimalString(item.proposedBudgetedMinor)]),
  );
}

export function BudgetPlanModal({
  ipc,
  budgetId,
  initialMonth,
  open,
  onClose,
  onApplied,
}: {
  ipc: IpcBridge;
  budgetId: string;
  initialMonth?: string;
  open: boolean;
  onClose: () => void;
  onApplied?: (batchId: string | null) => void;
}): JSX.Element | null {
  const currencyCode = 'USD';
  const [month, setMonth] = useState(() => initialMonth ?? currentYm());
  const [reserveText, setReserveText] = useState('0.00');
  const [notes, setNotes] = useState('');
  const [preview, setPreview] = useState<BudgetPlanPreview | null>(null);
  const [proposal, setProposal] = useState<AiProposalView | null>(null);
  const [amounts, setAmounts] = useState<Record<string, string>>({});
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (initialMonth) setMonth(initialMonth);
  }, [initialMonth]);

  const busy = busyAction !== null;

  if (!open) return null;

  function applyPreview(next: BudgetPlanPreview) {
    setPreview(next);
    setAmounts(amountsFromPreview(next));
  }

  async function refreshProposal(id: string): Promise<AiProposalView | null> {
    try {
      const next = await ipc.aiGetProposal(id);
      setProposal(next);
      return next;
    } catch {
      return null;
    }
  }

  function buildFitItems(): AllocationItemInput[] | null {
    if (!preview) return null;
    const items: AllocationItemInput[] = [];
    for (const item of preview.items) {
      const parsed = parseMoneyToMinor(amounts[item.categoryId] ?? '');
      if (parsed === null || parsed < 0) return null;
      items.push({ categoryId: item.categoryId, budgetedMinor: parsed });
    }
    return items;
  }

  function isDirtyDraft(): boolean {
    if (!preview) return false;
    return preview.items.some(
      (item) =>
        parseMoneyToMinor(amounts[item.categoryId] ?? '') !== item.proposedBudgetedMinor,
    );
  }

  async function handleGenerate() {
    const reserveMinor = reserveText.trim() === '' ? 0 : parseMoneyToMinor(reserveText);
    if (reserveMinor === null || reserveMinor < 0) {
      setError('Reserve in Ready to Assign must be a non-negative money amount.');
      return;
    }
    setBusyAction('generate');
    setError(null);
    setNotice(null);
    try {
      const next = await ipc.aiGenerateBudgetPlan({
        budgetId,
        month,
        userNotes: notes.trim() || null,
        reserveMinor,
      });
      applyPreview(next);
      await refreshProposal(next.proposalId);
    } catch (err) {
      setPreview(null);
      setProposal(null);
      setError(formatIpcError(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function runFit(p: BudgetPlanPreview, items: AllocationItemInput[]): Promise<BudgetPlanPreview> {
    const fitted = await ipc.aiFitBudgetPlanProposal({
      proposalId: p.proposalId,
      items,
      reserveMinor: p.reserveMinor,
    });
    applyPreview(fitted);
    await refreshProposal(p.proposalId);
    return fitted;
  }

  async function handleAutoBalance() {
    if (!preview) return;
    const items = buildFitItems();
    if (!items) {
      setError('Enter a valid non-negative money amount for every category.');
      return;
    }
    setBusyAction('fit');
    setError(null);
    setNotice(null);
    try {
      await runFit(preview, items);
      setNotice('Amounts auto-balanced to the exact budgetable pool after reserve.');
    } catch (err) {
      setError(formatIpcError(err));
      await refreshProposal(preview.proposalId);
    } finally {
      setBusyAction(null);
    }
  }

  async function handleApply() {
    if (!preview) return;
    setBusyAction('apply');
    setError(null);
    setNotice(null);
    try {
      let target = preview;
      if (isDirtyDraft()) {
        const items = buildFitItems();
        if (!items) {
          setError('Enter a valid non-negative money amount for every category.');
          return;
        }
        target = await runFit(preview, items);
      }
      const applied = await ipc.aiApplyProposal(target.proposalId);
      setProposal(applied);
      const fresh = await refreshProposal(applied.id);
      const finalProposal = fresh ?? applied;
      setProposal(finalProposal);
      const appliedPreview = finalProposal.previewDiff as unknown as BudgetPlanPreview;
      if (appliedPreview && Array.isArray(appliedPreview.items)) {
        applyPreview(appliedPreview);
      }
      setNotice('Plan applied to budget.');
      onApplied?.(finalProposal.appliedBatchId);
    } catch (err) {
      setError(formatIpcError(err));
      await refreshProposal(preview.proposalId);
    } finally {
      setBusyAction(null);
    }
  }

  async function handleRebase() {
    if (!preview) return;
    setBusyAction('rebase');
    setError(null);
    setNotice(null);
    try {
      const rebased = await ipc.aiRebaseProposal(preview.proposalId);
      setProposal(rebased);
      const rp = rebased.previewDiff as unknown as BudgetPlanPreview;
      if (rp && Array.isArray(rp.items)) {
        applyPreview(rp);
      }
      await refreshProposal(rebased.id);
      setNotice('Proposal re-previewed against the current budget.');
    } catch (err) {
      setError(formatIpcError(err));
      await refreshProposal(preview.proposalId);
    } finally {
      setBusyAction(null);
    }
  }

  async function runProposalAction(action: string, body: () => Promise<void>) {
    setBusyAction(action);
    setError(null);
    setNotice(null);
    try {
      await body();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleReject() {
    if (!preview) return;
    await runProposalAction('reject', async () => {
      const rejected = await ipc.aiRejectProposal(preview.proposalId);
      setProposal(rejected);
      await refreshProposal(rejected.id);
      setNotice('Proposal rejected.');
    });
  }

  async function handleUndo() {
    if (!proposal?.appliedBatchId) return;
    const batchId = proposal.appliedBatchId;
    await runProposalAction('undo', async () => {
      await ipc.undoChangeBatch(budgetId, batchId);
      const fresh = await refreshProposal(proposal.id);
      setNotice('Undo complete — previous allocations restored.');
      onApplied?.(fresh?.appliedBatchId ?? batchId);
    });
  }

  const showStaleWarning =
    Boolean(proposal?.isStale) || /proposal_stale|stale/i.test(error ?? '');

  return (
    <div
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/50 p-4"
      onClick={(e) => {
        if (e.target === e.currentTarget && !busy) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="AI Budget Plan"
        data-testid="budget-plan-modal"
        className="animate-modal-in max-h-[90vh] w-full max-w-4xl overflow-y-auto"
      >
        <Card>
          <CardHeader
            title="AI Budget Plan"
            description="Generate a proposed allocation, adjust it, and review before applying."
            action={
              <Button size="sm" variant="ghost" onClick={onClose} aria-label="Close">
                <X className="h-4 w-4" aria-hidden="true" />
              </Button>
            }
          />
          <CardContent className="space-y-4">
            <div className="grid gap-3 sm:grid-cols-2">
              <div>
                <label
                  htmlFor="budget-plan-month"
                  className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
                >
                  Plan month
                </label>
                <Input
                  id="budget-plan-month"
                  value={month}
                  onChange={(e) => setMonth(e.target.value)}
                  placeholder="YYYY-MM"
                />
              </div>
              <div>
                <label
                  htmlFor="budget-plan-reserve"
                  className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
                >
                  Reserve in Ready to Assign
                </label>
                <Input
                  id="budget-plan-reserve"
                  value={reserveText}
                  onChange={(e) => setReserveText(e.target.value)}
                  inputMode="decimal"
                  placeholder="0.00"
                />
              </div>
            </div>
            <div>
              <label
                htmlFor="budget-plan-notes"
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                Priorities or preferences
              </label>
              <textarea
                id="budget-plan-notes"
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
                maxLength={500}
                rows={3}
                className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 placeholder:text-slate-400 focus:border-accent-600 focus:outline-2 focus:outline-accent-600/30 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100"
                placeholder="e.g. Prioritize groceries and utilities"
              />
              <p className="mt-1 text-[11px] text-slate-500 dark:text-slate-400">
                Preferences guide the AI but never override safety rules or exact cent-fitting.
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-3">
              <Button
                data-testid="budget-plan-generate"
                disabled={busy}
                onClick={() => void handleGenerate()}
              >
                <Sparkles className="h-3.5 w-3.5" aria-hidden="true" />
                Generate plan
              </Button>
              {busy && <span className="text-xs text-slate-500 dark:text-slate-400">Working…</span>}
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
              <div
                data-testid="budget-plan-notice"
                className="rounded-lg bg-emerald-50 px-3 py-2 text-sm text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300"
              >
                {notice}
              </div>
            )}

            {preview && (
              <div className="space-y-4 rounded-xl border border-slate-200 p-4 dark:border-slate-800">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div>
                    <h3 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                      {preview.summary}
                    </h3>
                    <p className="mt-1 whitespace-pre-wrap text-xs text-slate-600 dark:text-slate-300">
                      {preview.rationale}
                    </p>
                    <p className="mt-1 text-[11px] text-slate-500 dark:text-slate-400">
                      Model: {preview.model}
                    </p>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    {proposal && (
                      <Badge
                        variant={
                          proposal.status === 'applied'
                            ? 'success'
                            : proposal.status === 'pending'
                              ? 'accent'
                              : 'warning'
                        }
                      >
                        {proposal.status === 'applied' ? 'Applied' : proposal.status}
                      </Badge>
                    )}
                    {proposal?.batchUndone && (
                      <Badge variant="neutral">Batch undone</Badge>
                    )}
                  </div>
                </div>

                <dl className="grid grid-cols-2 gap-3 text-xs sm:grid-cols-4">
                  <div>
                    <dt className="text-slate-500 dark:text-slate-400">Pool</dt>
                    <dd data-testid="budget-plan-pool" className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                      {formatMoneyMinor(preview.poolMinor, currencyCode)}
                    </dd>
                  </div>
                  <div>
                    <dt className="text-slate-500 dark:text-slate-400">Proposed total</dt>
                    <dd className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                      {formatMoneyMinor(preview.proposedTotal, currencyCode)}
                    </dd>
                  </div>
                  <div>
                    <dt className="text-slate-500 dark:text-slate-400">Resulting Ready to Assign</dt>
                    <dd className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                      {formatMoneyMinor(preview.resultingRtaMinor, currencyCode)}
                    </dd>
                  </div>
                  <div>
                    <dt className="text-slate-500 dark:text-slate-400">Reserve</dt>
                    <dd className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                      {formatMoneyMinor(preview.effectiveReserveMinor, currencyCode)}
                    </dd>
                  </div>
                  <div>
                    <dt className="text-slate-500 dark:text-slate-400">Months of data</dt>
                    <dd className="font-medium text-slate-900 dark:text-slate-100">
                      {preview.monthsOfData}
                    </dd>
                  </div>
                  <div>
                    <dt className="text-slate-500 dark:text-slate-400">Current budgeted</dt>
                    <dd className="font-medium text-slate-900 dark:text-slate-100">
                      {formatMoneyMinor(preview.currentBudgetedTotal, currencyCode)}
                    </dd>
                  </div>
                </dl>

                {preview.sanitizedCount > 0 && (
                  <div className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-800 dark:bg-amber-950 dark:text-amber-200">
                    Warning: {preview.sanitizedCount} AI-suggested item(s) were sanitized or dropped by
                    safety validation.
                  </div>
                )}

                {showStaleWarning && (
                  <div className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-800 dark:bg-amber-950 dark:text-amber-200">
                    This proposal is stale because the budget changed since preview. Click Re-preview to
                    rebuild it against the latest budget before applying.
                  </div>
                )}

                <p className="text-[11px] text-slate-500 dark:text-slate-400">
                  Editing amounts updates local draft weights. Click Auto-balance to fit weights to the
                  exact pool minus reserve, or Apply plan to flush edits (exact cent fit) and apply.
                </p>

                <div className="max-h-80 overflow-auto">
                  <table className="w-full text-left text-xs">
                    <thead className="sticky top-0 bg-white text-slate-500 dark:bg-slate-900 dark:text-slate-400">
                      <tr>
                        <th className="py-2 pr-3">Category</th>
                        <th className="py-2 pr-3">Group</th>
                        <th className="py-2 pr-3">Current</th>
                        <th className="py-2 pr-3">Trailing avg</th>
                        <th className="py-2 pr-3">Plan amount</th>
                        <th className="py-2">Delta</th>
                      </tr>
                    </thead>
                    <tbody>
                      {preview.items.map((item) => {
                        const draftMinor = parseMoneyToMinor(amounts[item.categoryId] ?? '');
                        const delta =
                          draftMinor !== null
                            ? draftMinor - item.currentBudgetedMinor
                            : item.deltaMinor;
                        return (
                          <tr
                            key={item.categoryId}
                            className="border-t border-slate-100 dark:border-slate-800"
                          >
                            <td className="py-2 pr-3 font-medium text-slate-800 dark:text-slate-200">
                              {item.categoryName}
                            </td>
                            <td className="py-2 pr-3 text-slate-600 dark:text-slate-400">
                              {item.groupName}
                            </td>
                            <td className="py-2 pr-3">
                              {formatMoneyMinor(item.currentBudgetedMinor, currencyCode)}
                            </td>
                            <td className="py-2 pr-3">
                              {formatMoneyMinor(item.trailingAverageMinor, currencyCode)}
                            </td>
                            <td className="py-2 pr-3">
                              <Input
                                aria-label={`Plan amount for ${item.categoryName}`}
                                data-testid={`plan-amount-${item.categoryId}`}
                                inputMode="decimal"
                                value={amounts[item.categoryId] ?? ''}
                                onChange={(e) =>
                                  setAmounts((prev) => ({
                                    ...prev,
                                    [item.categoryId]: e.target.value,
                                  }))
                                }
                                className="w-28 px-2 py-1 text-xs"
                              />
                            </td>
                            <td className="py-2">
                              {formatMoneyMinor(delta, currencyCode, true)}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>

                <div className="flex flex-wrap gap-2">
                  {proposal?.status !== 'applied' && proposal?.status !== 'rejected' && (
                    <>
                      <Button
                        size="sm"
                        variant="secondary"
                        data-testid="budget-plan-auto-balance"
                        disabled={busy || proposal?.status === 'expired'}
                        onClick={() => void handleAutoBalance()}
                      >
                        Auto-balance
                      </Button>
                      <Button
                        size="sm"
                        data-testid="budget-plan-apply"
                        disabled={busy || proposal?.status === 'expired'}
                        onClick={() => void handleApply()}
                      >
                        Apply plan
                      </Button>
                      <Button
                        size="sm"
                        variant="secondary"
                        data-testid="budget-plan-rebase"
                        disabled={busy || proposal?.status === 'expired'}
                        onClick={() => void handleRebase()}
                      >
                        Re-preview
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        data-testid="budget-plan-reject"
                        disabled={busy || proposal?.status === 'expired'}
                        onClick={() => void handleReject()}
                      >
                        Reject
                      </Button>
                    </>
                  )}
                  {proposal?.status === 'applied' &&
                    proposal.appliedBatchId &&
                    !proposal.batchUndone && (
                      <Button
                        size="sm"
                        variant="secondary"
                        data-testid="budget-plan-undo"
                        disabled={busy}
                        onClick={() => void handleUndo()}
                      >
                        Undo
                      </Button>
                    )}
                </div>
              </div>
            )}
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
