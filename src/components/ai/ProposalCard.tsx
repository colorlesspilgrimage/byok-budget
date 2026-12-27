import { useEffect, useState, type JSX } from 'react';
import { AlertTriangle, Check, RotateCcw, X } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type { AiProposalView, BudgetPlanPreview } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';

interface RecatPreviewItem {
  transactionId: string;
  date: string;
  payee: string;
  amountMinor: number;
  fromCategoryId: string | null;
  fromCategoryName: string | null;
  toCategoryId: string;
  toCategoryName: string;
}

const KIND_LABELS: Record<string, string> = {
  budget_plan: 'Budget plan',
  allocation: 'Allocation',
  recategorize: 'Recategorize',
  rule: 'Rule',
};

function statusVariant(status: string): 'neutral' | 'success' | 'warning' | 'accent' {
  if (status === 'applied') return 'success';
  if (status === 'pending') return 'accent';
  if (status === 'rejected' || status === 'expired') return 'warning';
  return 'neutral';
}

function isRecatDiff(
  diff: Record<string, unknown>,
): diff is { kind: string; count?: number; items: RecatPreviewItem[] } {
  return diff.kind === 'recategorize' && Array.isArray(diff.items);
}

export function ProposalCard({
  ipc,
  proposal,
  currencyCode = 'USD',
  onChanged,
}: {
  ipc: IpcBridge;
  proposal: AiProposalView;
  currencyCode?: string;
  onChanged?: (proposal: AiProposalView) => void;
}): JSX.Element {
  const [p, setP] = useState<AiProposalView>(proposal);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setP(proposal);
  }, [proposal]);

  async function runAction(fn: () => Promise<AiProposalView>) {
    setBusy(true);
    setError(null);
    try {
      const next = await fn();
      setP(next);
      onChanged?.(next);
      return next;
    } catch (err) {
      setError(formatIpcError(err));
      try {
        setP(await ipc.aiGetProposal(p.id));
      } catch {
        // Keep previous proposal state if refresh fails.
      }
      return null;
    } finally {
      setBusy(false);
    }
  }

  async function handleApply() {
    await runAction(() => ipc.aiApplyProposal(p.id));
  }

  async function handleReject() {
    await runAction(() => ipc.aiRejectProposal(p.id));
  }

  async function handleRebase() {
    await runAction(() => ipc.aiRebaseProposal(p.id));
  }

  async function handleUndo() {
    setBusy(true);
    setError(null);
    try {
      await ipc.undoChangeBatch(p.budgetId, p.appliedBatchId ?? undefined);
      const next = await ipc.aiGetProposal(p.id);
      setP(next);
      onChanged?.(next);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  const isBudgetKind = p.kind === 'budget_plan' || p.kind === 'allocation';
  const budgetPreview = isBudgetKind ? (p.previewDiff as unknown as BudgetPlanPreview) : null;
  const budgetItems =
    budgetPreview && Array.isArray(budgetPreview.items) ? budgetPreview.items : [];
  const recatItems = isRecatDiff(p.previewDiff) ? p.previewDiff.items : [];
  const showStale = p.isStale && p.status === 'pending';

  return (
    <Card data-testid={`proposal-card-${p.id}`} className="border-teal-200 dark:border-teal-900">
      <CardHeader
        title={p.title}
        description={KIND_LABELS[p.kind] ?? p.kind}
        action={<Badge variant={statusVariant(p.status)}>{p.status}</Badge>}
      />
      <CardContent className="space-y-3 text-sm">
        {p.rationale && (
          <p className="whitespace-pre-wrap text-xs text-slate-600 dark:text-slate-300">{p.rationale}</p>
        )}

        {showStale && (
          <div className="flex items-start gap-2 rounded-lg bg-amber-50 p-2.5 text-xs text-amber-800 dark:bg-amber-950 dark:text-amber-200">
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              Budget changed since this proposal was created. Re-preview to refresh it before applying.
            </span>
          </div>
        )}

        {budgetItems.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead className="text-slate-500 dark:text-slate-400">
                <tr>
                  <th className="py-1 pr-3">Category</th>
                  <th className="py-1 pr-3">Current</th>
                  <th className="py-1 pr-3">Proposed</th>
                  <th className="py-1">Delta</th>
                </tr>
              </thead>
              <tbody>
                {budgetItems.map((item) => (
                  <tr key={item.categoryId} className="border-t border-slate-100 dark:border-slate-800">
                    <td className="py-1.5 pr-3 font-medium text-slate-800 dark:text-slate-200">
                      {item.categoryName}
                    </td>
                    <td className="py-1.5 pr-3">
                      {formatMoneyMinor(item.currentBudgetedMinor, currencyCode)}
                    </td>
                    <td className="py-1.5 pr-3">
                      {formatMoneyMinor(item.proposedBudgetedMinor, currencyCode)}
                    </td>
                    <td className="py-1.5">
                      {formatMoneyMinor(item.deltaMinor, currencyCode, true)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}

        {recatItems.length > 0 && (
          <ul className="space-y-1.5 rounded-lg bg-slate-50 p-2.5 text-xs dark:bg-slate-800/60">
            {recatItems.map((item) => (
              <li key={item.transactionId} className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                <span className="text-slate-500 dark:text-slate-400">{item.date}</span>
                <span className="font-medium text-slate-800 dark:text-slate-100">{item.payee}</span>
                <span className="text-slate-600 dark:text-slate-300">
                  {formatMoneyMinor(item.amountMinor, currencyCode)}
                </span>
                <span className="text-slate-700 dark:text-slate-200">
                  {item.fromCategoryName || 'Uncategorized'} → {item.toCategoryName}
                </span>
              </li>
            ))}
          </ul>
        )}

        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-slate-500 dark:text-slate-400">
          <span>Expires {new Date(p.expiresAt).toLocaleString()}</span>
          {p.batchUndone && (
            <span data-testid="proposal-batch-undone" className="font-medium text-amber-700 dark:text-amber-300">
              Applied changes undone
            </span>
          )}
        </div>

        {error && (
          <p role="alert" className="rounded-lg bg-red-50 p-2 text-xs text-red-700 dark:bg-red-950 dark:text-red-300">
            {error}
          </p>
        )}

        <div className="flex flex-wrap gap-2">
          {p.status === 'pending' && (
            <>
              <Button size="sm" disabled={busy || p.isStale} onClick={() => void handleApply()}>
                <Check className="h-3.5 w-3.5" aria-hidden="true" />
                Apply
              </Button>
              <Button size="sm" variant="secondary" disabled={busy} onClick={() => void handleReject()}>
                <X className="h-3.5 w-3.5" aria-hidden="true" />
                Reject
              </Button>
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => void handleRebase()}>
                <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                Re-preview
              </Button>
            </>
          )}
          {p.status === 'applied' && p.appliedBatchId && !p.batchUndone && (
            <Button size="sm" variant="secondary" disabled={busy} onClick={() => void handleUndo()}>
              <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
              Undo
            </Button>
          )}
        </div>
      </CardContent>
    </Card>
  );
}
