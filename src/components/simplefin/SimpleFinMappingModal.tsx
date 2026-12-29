import { useEffect, useState } from 'react';
import { Link2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type {
  AccountType,
  AccountWithBalance,
  SimplefinAccountMappingRow,
  SimplefinMappingDecision,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Select } from '../ui/input';

interface RowDraft {
  action: SimplefinMappingDecision['action'];
  localAccountId: string;
  accountType: AccountType;
  trackingMode: string;
}

function parseMappingAction(value: string): SimplefinMappingDecision['action'] {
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

export function SimpleFinMappingModal({
  ipc,
  budgetId,
  currencyCode,
  connectionId,
  institutionName,
  onClose,
  onConfirmed,
}: {
  ipc: IpcBridge;
  budgetId: string;
  currencyCode: string;
  connectionId: string;
  institutionName: string;
  onClose: () => void;
  onConfirmed: () => void | Promise<void>;
}) {
  const [rows, setRows] = useState<SimplefinAccountMappingRow[]>([]);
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
          ipc.simplefinListAccountMapping(connectionId, budgetId),
          ipc.listAccounts(budgetId),
        ]);
        if (!active) return;
        setRows(mappings);
        const openAccounts = accts.filter((a) => a.isClosed === 0);
        setLocalAccounts(openAccounts);
        const nextDrafts: Record<string, RowDraft> = {};
        for (const m of mappings) {
          nextDrafts[m.simplefinAccountId] = {
            action: m.linkedLocalAccountId ? 'link_existing' : m.suggestedAction,
            localAccountId:
              m.linkedLocalAccountId ?? m.suggestedLocalAccountId ?? openAccounts[0]?.id ?? '',
            accountType: m.suggestedAccountType,
            trackingMode: m.linkedLocalAccountId ? m.trackingMode : m.suggestedTrackingMode,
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
  }, [ipc, connectionId, budgetId]);

  function updateDraft(simplefinAccountId: string, patch: Partial<RowDraft>) {
    setDrafts((prev) => ({
      ...prev,
      [simplefinAccountId]: { ...prev[simplefinAccountId], ...patch },
    }));
  }

  async function confirm() {
    setBusy(true);
    setError(null);
    try {
      const decisions: SimplefinMappingDecision[] = rows.map((r) => {
        const d = drafts[r.simplefinAccountId];
        return {
          simplefinAccountId: r.simplefinAccountId,
          action: d.action,
          localAccountId: d.action === 'link_existing' ? d.localAccountId : null,
          accountType: d.accountType,
          trackingMode: d.trackingMode,
        };
      });
      await ipc.simplefinConfirmAccountMapping(connectionId, decisions, budgetId);
      await onConfirmed();
      onClose();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Map SimpleFIN bank accounts"
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
    >
      <Card className="animate-modal-in max-h-[90vh] w-full max-w-4xl overflow-y-auto">
        <CardHeader
          title={`Map SimpleFIN accounts — ${institutionName}`}
          description="Choose which local accounts correspond to each SimpleFIN account. SimpleFIN is read-only; balances are asset-positive (credit card debt negative)."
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
            <p className="text-sm text-slate-500">Loading SimpleFIN accounts…</p>
          ) : (
            <>
              <div className="space-y-3">
                {rows.map((r) => {
                  const d = drafts[r.simplefinAccountId];
                  if (!d) return null;
                  return (
                    <div
                      key={r.simplefinAccountId}
                      className="rounded-lg border border-slate-200 p-4 dark:border-slate-800"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div>
                          <span className="font-medium text-slate-900 dark:text-slate-100">
                            {r.name ?? r.simplefinAccountId}
                          </span>
                          <span className="ml-2 text-xs text-slate-500">
                            {r.institutionName ?? institutionName} · bank balance{' '}
                            {formatMoneyMinor(r.balanceMinor ?? 0, currencyCode)}
                          </span>
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                          {r.duplicateWarning && (
                            <Badge variant="warning">
                              Possible duplicate — link to the existing local account to avoid double-counting
                            </Badge>
                          )}
                          {r.linkedLocalAccountId && <Badge variant="success">Already linked</Badge>}
                        </div>
                      </div>

                      <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-4">
                        <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                          Action
                          <Select
                            className="mt-1 w-full"
                            aria-label={`Mapping action ${r.simplefinAccountId}`}
                            value={d.action}
                            onChange={(e) =>
                              updateDraft(r.simplefinAccountId, { action: parseMappingAction(e.target.value) })
                            }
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
                              aria-label={`Local account ${r.simplefinAccountId}`}
                              value={d.localAccountId}
                              onChange={(e) =>
                                updateDraft(r.simplefinAccountId, { localAccountId: e.target.value })
                              }
                            >
                              {localAccounts.length === 0 && <option value="">No local accounts</option>}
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
                              aria-label={`Account type ${r.simplefinAccountId}`}
                              value={d.accountType}
                              disabled={d.action === 'ignore'}
                              onChange={(e) =>
                                updateDraft(r.simplefinAccountId, { accountType: parseAccountType(e.target.value) })
                              }
                            >
                              <option value="checking">Checking</option>
                              <option value="savings">Savings</option>
                              <option value="credit_card">Credit card</option>
                              <option value="loan">Loan</option>
                              <option value="cash">Cash</option>
                              <option value="other_asset">Other asset</option>
                            </Select>
                          </label>
                        )}
                        <label className="block text-xs font-medium text-slate-600 dark:text-slate-300 sm:col-span-2">
                          Tracking mode
                          <Select
                            className="mt-1 w-full"
                            aria-label={`Tracking mode ${r.simplefinAccountId}`}
                            value={d.trackingMode}
                            disabled={d.action === 'ignore'}
                            onChange={(e) =>
                              updateDraft(r.simplefinAccountId, { trackingMode: e.target.value })
                            }
                          >
                            <option value="budget">On-budget (envelope tracked)</option>
                            <option value="off_budget">Off-budget tracking</option>
                          </Select>
                        </label>
                      </div>
                    </div>
                  );
                })}
              </div>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                New accounts start with a 0 opening balance and sync transactions from the SimpleFIN
                history window. SimpleFIN connections are read-only; you can disconnect at any time.
              </p>
              <div className="flex justify-end gap-2">
                <Button variant="secondary" onClick={onClose} disabled={busy}>
                  Cancel
                </Button>
                <Button onClick={() => void confirm()} disabled={busy}>
                  <Link2 className="h-4 w-4" aria-hidden="true" /> Confirm mapping &amp; start sync
                </Button>
              </div>
            </>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
