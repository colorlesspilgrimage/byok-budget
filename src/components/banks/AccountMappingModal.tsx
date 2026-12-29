import { useEffect, useState } from 'react';
import { Link2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type { AccountType } from '../../types';
import type {
  BankMappingDecision,
  BankMappingRow,
  BankProviderAdapter,
} from '../../lib/bankProviders';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Select } from '../ui/input';

interface RowDraft {
  action: BankMappingDecision['action'];
  localAccountId: string;
  accountType: AccountType;
  trackingMode: string;
}

function parseMappingAction(value: string): BankMappingDecision['action'] {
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

function parseTrackingMode(value: string): string {
  return value === 'off_budget' || value === 'ignored' ? value : 'budget';
}

export interface AccountMappingModalProps {
  adapter: BankProviderAdapter;
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
  connectionId: string;
  institutionName: string | null;
  onClose: () => void;
  onConfirmed: () => void | Promise<void>;
}

/**
 * Shared mapping modal for every bank provider (Plaid and SimpleFIN). All provider-specific
 * IPC lives behind `adapter`; initial-sync failures are surfaced for both providers.
 */
export function AccountMappingModal({
  adapter,
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
  connectionId,
  institutionName,
  onClose,
  onConfirmed,
}: AccountMappingModalProps) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';

  const [rows, setRows] = useState<BankMappingRow[]>([]);
  const [drafts, setDrafts] = useState<Record<string, RowDraft>>({});
  const [localAccounts, setLocalAccounts] = useState<Array<{ id: string; name: string; balanceMinor: number }>>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const [mappings, accts] = await Promise.all([
          adapter.listMapping(ipc, connectionId, budgetId),
          ipc.listAccounts(budgetId),
        ]);
        if (!active) return;
        const openAccounts = accts.filter((a) => a.isClosed === 0);
        setRows(mappings);
        setLocalAccounts(openAccounts);
        const nextDrafts: Record<string, RowDraft> = {};
        for (const m of mappings) {
          nextDrafts[m.externalId] = {
            action: m.linkedLocalAccountId ? 'link_existing' : m.suggestedAction,
            localAccountId:
              m.linkedLocalAccountId ?? m.suggestedLocalAccountId ?? openAccounts[0]?.id ?? '',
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
  }, [adapter, ipc, connectionId, budgetId]);

  function updateDraft(externalId: string, patch: Partial<RowDraft>) {
    setDrafts((prev) => ({ ...prev, [externalId]: { ...prev[externalId], ...patch } }));
  }

  async function confirm() {
    setBusy(true);
    setError(null);
    try {
      const decisions: BankMappingDecision[] = rows.map((r) => {
        const d = drafts[r.externalId];
        return {
          externalId: r.externalId,
          action: d.action,
          localAccountId: d.action === 'link_existing' ? d.localAccountId : null,
          accountType: d.accountType,
          trackingMode: d.trackingMode,
        };
      });
      const summary = await adapter.confirmMapping(ipc, connectionId, decisions, budgetId);
      await onConfirmed();
      if (summary.errorMessage || summary.errorCode) {
        const message = summary.errorMessage ?? 'Unknown sync error';
        const code =
          summary.errorCode && summary.errorCode !== message ? ` (${summary.errorCode})` : '';
        setError(`Accounts mapped, but initial sync failed: ${message}${code}`);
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
    <div
      role="dialog"
      aria-modal="true"
      aria-label={adapter.dialogLabel}
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
    >
      <Card className="animate-modal-in max-h-[90vh] w-full max-w-4xl overflow-y-auto">
        <CardHeader
          title={`${adapter.dialogLabel} — ${institutionName ?? connectionId}`}
          description={adapter.mappingDescription}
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
                  const d = drafts[r.externalId];
                  if (!d) return null;
                  const meta = r.institutionName ?? r.typeLabel ?? (adapter.id === 'simplefin' ? institutionName : null);
                  return (
                    <div key={r.externalId} className="rounded-lg border border-slate-200 p-4 dark:border-slate-800">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div>
                          <span className="font-medium text-slate-900 dark:text-slate-100">{r.name ?? r.externalId}</span>
                          {r.mask && <span className="ml-2 text-xs text-slate-500">••{r.mask}</span>}
                          <span className="ml-2 text-xs text-slate-500">
                            {meta ? `${meta} · ` : ''}bank balance {formatMoneyMinor(r.balanceMinor ?? 0, currencyCode)}
                          </span>
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                          {r.duplicateWarning && (
                            <Badge variant="warning">Possible duplicate — link to the existing local account to avoid double-counting</Badge>
                          )}
                          {r.linkedLocalAccountId && <Badge variant="success">Already linked</Badge>}
                        </div>
                      </div>

                      <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-4">
                        <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                          Action
                          <Select
                            className="mt-1 w-full"
                            aria-label={`Mapping action ${r.mask ?? r.externalId}`}
                            value={d.action}
                            onChange={(e) => updateDraft(r.externalId, { action: parseMappingAction(e.target.value) })}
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
                              aria-label={`Local account ${r.mask ?? r.externalId}`}
                              value={d.localAccountId}
                              onChange={(e) => updateDraft(r.externalId, { localAccountId: e.target.value })}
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
                              aria-label={`Account type ${r.mask ?? r.externalId}`}
                              value={d.accountType}
                              disabled={d.action === 'ignore'}
                              onChange={(e) => updateDraft(r.externalId, { accountType: parseAccountType(e.target.value) })}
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
                            aria-label={`Tracking mode ${r.mask ?? r.externalId}`}
                            value={d.trackingMode}
                            disabled={d.action === 'ignore'}
                            onChange={(e) => updateDraft(r.externalId, { trackingMode: parseTrackingMode(e.target.value) })}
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
              <p className="text-xs text-slate-500 dark:text-slate-400">{adapter.mappingFootnote}</p>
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
