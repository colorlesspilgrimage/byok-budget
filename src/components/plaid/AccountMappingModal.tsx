import { useEffect, useState } from 'react';
import { Link2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type {
  AccountType,
  AccountWithBalance,
  PlaidAccountMappingRow,
  PlaidMappingDecision,
  PlaidTrackingMode,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Select } from '../ui/input';

interface RowDraft {
  action: PlaidMappingDecision['action'];
  localAccountId: string;
  accountType: AccountType;
  trackingMode: PlaidTrackingMode;
}

function parseMappingAction(value: string): PlaidMappingDecision['action'] {
  return value === 'create_new' || value === 'ignore' ? value : 'link_existing';
}

function parseAccountType(value: string): AccountType {
  switch (value) {
    case 'checking':
    case 'savings':
    case 'cash':
    case 'credit_card':
    case 'loan':
    case 'other_asset':
      return value;
    default:
      return 'checking';
  }
}

function parseTrackingMode(value: string): PlaidTrackingMode {
  return value === 'off_budget' || value === 'ignored' ? value : 'budget';
}

export function AccountMappingModal({
  ipc,
  budgetId,
  currencyCode,
  itemId,
  institutionName,
  onClose,
  onConfirmed,
}: {
  ipc: IpcBridge;
  budgetId: string;
  currencyCode: string;
  itemId: string;
  institutionName: string | null;
  onClose: () => void;
  onConfirmed: () => void | Promise<void>;
}) {
  const [rows, setRows] = useState<PlaidAccountMappingRow[]>([]);
  const [drafts, setDrafts] = useState<Record<string, RowDraft>>({});
  const [localAccounts, setLocalAccounts] = useState<AccountWithBalance[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const [mappings, accts] = await Promise.all([
          ipc.plaidListAccountMapping(itemId, budgetId),
          ipc.listAccounts(budgetId),
        ]);
        if (!active) return;
        setRows(mappings);
        setLocalAccounts(accts.filter((a) => a.isClosed === 0));
        const nextDrafts: Record<string, RowDraft> = {};
        for (const m of mappings) {
          nextDrafts[m.plaidAccountId] = {
            action: m.linkedLocalAccountId ? 'link_existing' : m.suggestedAction,
            localAccountId: m.linkedLocalAccountId ?? m.suggestedLocalAccountId ?? accts[0]?.id ?? '',
            accountType: m.suggestedAccountType,
            trackingMode: m.linkedLocalAccountId
              ? parseTrackingMode(m.trackingMode)
              : m.suggestedTrackingMode,
          };
        }
        setDrafts(nextDrafts);
        setError(null);
      } catch (err) {
        if (active) setError(formatIpcError(err));
      } finally {
        if (active) setLoading(false);
      }
    })();
    return () => {
      active = false;
    };
  }, [ipc, itemId, budgetId]);

  function updateDraft(plaidAccountId: string, patch: Partial<RowDraft>) {
    setDrafts((prev) => ({ ...prev, [plaidAccountId]: { ...prev[plaidAccountId], ...patch } }));
  }

  async function confirm() {
    setBusy(true);
    setError(null);
    try {
      const decisions: PlaidMappingDecision[] = rows.map((r) => {
        const d = drafts[r.plaidAccountId];
        return {
          plaidAccountId: r.plaidAccountId,
          action: d.action,
          localAccountId: d.action === 'link_existing' ? d.localAccountId : null,
          accountType: d.accountType,
          trackingMode: d.trackingMode,
        };
      });
      const summary = await ipc.plaidConfirmAccountMapping(itemId, decisions, budgetId);
      await onConfirmed();
      if (summary.errorMessage || summary.errorCode) {
        const code = summary.errorCode ? ` (${summary.errorCode})` : '';
        setError(`Accounts mapped, but initial sync failed: ${summary.errorMessage ?? 'Unknown sync error'}${code}`);
        return;
      }
      onClose();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div role="dialog" aria-modal="true" aria-label="Map bank accounts" className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4">
      <Card className="animate-modal-in max-h-[90vh] w-full max-w-4xl overflow-y-auto">
        <CardHeader
          title={`Map bank accounts — ${institutionName ?? itemId}`}
          description="Choose which local accounts correspond to each bank account. Balances are asset-positive (credit card debt negative)."
          action={
            <Button size="sm" variant="ghost" onClick={onClose}>
              Close
            </Button>
          }
        />
        <CardContent className="space-y-4">
          {error && (
            <p role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
              {error}
            </p>
          )}
          {loading ? (
            <p className="text-sm text-slate-500">Loading discovered accounts…</p>
          ) : (
            <>
              <div className="space-y-3">
                {rows.map((r) => {
                  const d = drafts[r.plaidAccountId];
                  if (!d) return null;
                  return (
                    <div key={r.plaidAccountId} className="rounded-lg border border-slate-200 p-4 dark:border-slate-800">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div>
                          <span className="font-medium text-slate-900 dark:text-slate-100">{r.name ?? r.plaidAccountId}</span>
                          {r.mask && <span className="ml-2 text-xs text-slate-500">••{r.mask}</span>}
                          <span className="ml-2 text-xs text-slate-500">
                            {r.subtype ?? r.plaidType} · bank balance {formatMoneyMinor(r.currentBalanceMinor ?? 0, currencyCode)}
                          </span>
                        </div>
                        {r.duplicateWarning && <Badge variant="warning">Possible duplicate — link to existing account to merge</Badge>}
                        {r.linkedLocalAccountId && <Badge variant="success">Already linked</Badge>}
                      </div>

                      <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-4">
                        <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                          Action
                          <Select
                            className="mt-1 w-full"
                            aria-label={`Mapping action ${r.mask ?? r.plaidAccountId}`}
                            value={d.action}
                            onChange={(e) => updateDraft(r.plaidAccountId, { action: parseMappingAction(e.target.value) })}
                          >
                            <option value="create_new">Create new local account</option>
                            <option value="link_existing">Link to existing account</option>
                            <option value="ignore">Ignore (skip transactions)</option>
                          </Select>
                        </label>
                        {d.action === 'link_existing' ? (
                          <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                            Local account
                            <Select
                              className="mt-1 w-full"
                              aria-label={`Local account ${r.mask ?? r.plaidAccountId}`}
                              value={d.localAccountId}
                              onChange={(e) => updateDraft(r.plaidAccountId, { localAccountId: e.target.value })}
                            >
                              {localAccounts.map((a) => (
                                <option key={a.id} value={a.id}>
                                  {a.name} ({formatMoneyMinor(a.balanceMinor, currencyCode)})
                                </option>
                              ))}
                            </Select>
                          </label>
                        ) : (
                          <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                            Account type
                            <Select
                              className="mt-1 w-full"
                              aria-label={`Account type ${r.mask ?? r.plaidAccountId}`}
                              value={d.accountType}
                              disabled={d.action === 'ignore'}
                              onChange={(e) => updateDraft(r.plaidAccountId, { accountType: parseAccountType(e.target.value) })}
                            >
                              <option value="checking">Checking</option>
                              <option value="savings">Savings</option>
                              <option value="cash">Cash</option>
                              <option value="credit_card">Credit card</option>
                              <option value="other_asset">Other asset</option>
                              <option value="loan">Loan</option>
                            </Select>
                          </label>
                        )}
                        <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 sm:col-span-2">
                          Tracking mode
                          <Select
                            className="mt-1 w-full"
                            aria-label={`Tracking mode ${r.mask ?? r.plaidAccountId}`}
                            value={d.trackingMode}
                            disabled={d.action === 'ignore'}
                            onChange={(e) => updateDraft(r.plaidAccountId, { trackingMode: parseTrackingMode(e.target.value) })}
                          >
                            <option value="budget">On-budget (envelope tracked)</option>
                            <option value="off_budget">Off-budget tracking</option>
                            <option value="ignored">Ignored</option>
                          </Select>
                        </label>
                      </div>
                    </div>
                  );
                })}
              </div>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                New accounts start with a 0 opening balance and sync starting from Plaid&apos;s initial history window
                (set by Days requested). Partial-window differences are normal and can be reconciled later.
              </p>
              <div className="flex justify-end gap-2">
                <Button variant="secondary" onClick={onClose} disabled={busy}>
                  Cancel
                </Button>
                <Button onClick={() => void confirm()} disabled={busy}>
                  <Link2 className="h-4 w-4" aria-hidden="true" /> Confirm mapping & start sync
                </Button>
              </div>
            </>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
