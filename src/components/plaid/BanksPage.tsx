import { useCallback, useEffect, useRef, useState } from 'react';
import { Building2, Check, Copy, ExternalLink, Plus, RefreshCw, ShieldAlert, Trash2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type {
  CategoryTree,
  PlaidConfigView,
  PlaidItemView,
  PlaidLinkSessionStatus,
  PlaidPfcMappingsOverview,
  PlaidStartLinkResult,
  RemovedTransactionView,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Select } from '../ui/input';
import { AccountMappingModal } from './AccountMappingModal';
import { PlaidCredentialsCard } from './PlaidCredentialsCard';
import { SimpleFinSection } from '../simplefin/SimpleFinSection';

export function BanksPage({
  ipc,
  budgetId,
  currencyCode,
  onDataChanged,
}: {
  ipc: IpcBridge;
  budgetId: string;
  currencyCode: string;
  onDataChanged?: () => void;
}) {
  const [config, setConfig] = useState<PlaidConfigView | null>(null);
  const [items, setItems] = useState<PlaidItemView[]>([]);
  const [removedTxns, setRemovedTxns] = useState<RemovedTransactionView[]>([]);
  const [pfc, setPfc] = useState<PlaidPfcMappingsOverview | null>(null);
  const [categories, setCategories] = useState<CategoryTree['categories']>([]);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [activeSession, setActiveSession] = useState<{ info: PlaidStartLinkResult; status: PlaidLinkSessionStatus | null } | null>(null);
  const [copied, setCopied] = useState(false);
  const [mappingTarget, setMappingTarget] = useState<{ itemId: string; institutionName: string | null } | null>(null);

  const [refreshModalItem, setRefreshModalItem] = useState<PlaidItemView | null>(null);
  const [disconnectModalItem, setDisconnectModalItem] = useState<PlaidItemView | null>(null);
  const [disconnectMode, setDisconnectMode] = useState<'keep_history' | 'delete_imported_history'>('keep_history');
  const [pfcDraft, setPfcDraft] = useState<Record<string, string>>({});
  const processedCompletionRef = useRef<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const [cfg, its, rem, catTree] = await Promise.all([
        ipc.plaidGetConfig(),
        ipc.plaidListItems(),
        budgetId ? ipc.plaidListRemovedTransactions(budgetId) : Promise.resolve([]),
        budgetId ? ipc.listCategoryTree(budgetId) : Promise.resolve(null),
      ]);
      setConfig(cfg);
      setItems(its);
      setRemovedTxns(rem);
      setCategories(catTree?.categories ?? []);
      if (budgetId) {
        setPfc(await ipc.plaidListPfcMappings(budgetId));
      }
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc, budgetId]);

  useEffect(() => {
    void reload();
  }, [reload]);

  // Poll link sessions every 2s while waiting.
  const activeSessionId = activeSession?.info.sessionId;
  const activeSessionStatus = activeSession?.status?.status;
  useEffect(() => {
    if (!activeSessionId) return undefined;
    if (activeSessionStatus && activeSessionStatus !== 'waiting') return undefined;
    const sessionId = activeSessionId;

    let cancelled = false;
    const tick = async () => {
      try {
        const st = await ipc.plaidGetLinkSession(sessionId);
        if (!cancelled) {
          setActiveSession((cur) => (cur && cur.info.sessionId === sessionId ? { info: cur.info, status: st } : cur));
          if (st.status !== 'waiting') await reload();
        }
      } catch (err) {
        if (!cancelled) setError(formatIpcError(err));
      }
    };
    const firstTimer = setTimeout(() => void tick(), 600);
    const interval = setInterval(() => {
      void tick();
    }, 2000);
    return () => {
      cancelled = true;
      clearTimeout(firstTimer);
      clearInterval(interval);
    };
  }, [activeSessionId, activeSessionStatus, ipc, reload]);

  // When a link completes, open mapping modal for newly connected item (new link sessions only).
  useEffect(() => {
    if (!activeSession || activeSession.status?.status !== 'completed') return;
    const sid = activeSession.info.sessionId;
    if (processedCompletionRef.current === sid) return;
    processedCompletionRef.current = sid;
    if (activeSession.status.kind === 'new' && activeSession.status.items.length > 0) {
      const first = activeSession.status.items[0];
      setMappingTarget({ itemId: first.itemId, institutionName: first.institutionName });
    } else if (activeSession.status.kind === 'update') {
      // Update mode already synced on Rust side (and mock clears status to active).
      void (async () => {
        setNotice('Bank re-authenticated. Item is active and syncing from its saved cursor.');
        await reload();
        onDataChanged?.();
      })();
    }
  }, [activeSession, reload, onDataChanged]);

  async function beginLink(updateItemId?: string) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const start = updateItemId ? await ipc.plaidStartUpdateMode(updateItemId) : await ipc.plaidStartLink();
      processedCompletionRef.current = null;
      setActiveSession({ info: start, status: null });
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function checkSessionNow() {
    if (!activeSession) return;
    try {
      const st = await ipc.plaidGetLinkSession(activeSession.info.sessionId);
      setActiveSession({ info: activeSession.info, status: st });
      await reload();
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function cancelSession() {
    if (!activeSession) return;
    try {
      const st = await ipc.plaidCancelLinkSession(activeSession.info.sessionId);
      setActiveSession({ info: activeSession.info, status: st });
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function openAgain() {
    if (!activeSession) return;
    try {
      await ipc.openExternalHttpsUrl(activeSession.info.hostedLinkUrl);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function copyLink() {
    if (!activeSession) return;
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard) {
        await navigator.clipboard.writeText(activeSession.info.hostedLinkUrl);
      }
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      setNotice(`Link URL: ${activeSession.info.hostedLinkUrl}`);
    }
  }

  async function runSync(itemId?: string) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const summaries = await ipc.plaidSyncNow(itemId ?? null);
      const added = summaries.reduce((s, x) => s + x.addedCount, 0);
      const updated = summaries.reduce((s, x) => s + x.modifiedCount, 0);
      const failed = summaries.filter((s) => Boolean(s.errorMessage || s.errorCode));
      await reload();
      onDataChanged?.();
      if (failed.length > 0) {
        const succeededCount = summaries.length - failed.length;
        const details = failed
          .map((s) => {
            const item = items.find((i) => i.itemId === s.itemId);
            const label = item?.institutionName ?? s.itemId;
            const message = s.errorMessage ?? 'Unknown sync error';
            const code = s.errorCode && s.errorCode !== message ? ` (${s.errorCode})` : '';
            return `${label}: ${message}${code}`;
          })
          .join('; ');
        const partial =
          succeededCount > 0
            ? ` ${succeededCount} other item(s) synced successfully (${added} added, ${updated} modified).`
            : '';
        setError(`Sync failed for ${failed.length} item(s): ${details}.${partial}`);
      } else {
        setNotice(`Sync finished: ${summaries.length} item(s), ${added} added, ${updated} modified.`);
      }
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function confirmForceRefresh() {
    if (!refreshModalItem) return;
    setBusy(true);
    try {
      const msg = await ipc.plaidForceRefresh(refreshModalItem.itemId);
      setNotice(msg);
      setRefreshModalItem(null);
      await reload();
      onDataChanged?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function confirmDisconnect() {
    if (!disconnectModalItem) return;
    setBusy(true);
    try {
      const res = await ipc.plaidDisconnectItem(disconnectModalItem.itemId, disconnectMode);
      setNotice(
        `Disconnected ${disconnectModalItem.institutionName ?? res.itemId} (${res.mode}).` +
          (res.deletedTransactionCount > 0 ? ` Deleted ${res.deletedTransactionCount} imported rows — Undo is available in transaction/budget history.` : ' Local history kept.'),
      );
      setDisconnectModalItem(null);
      await reload();
      onDataChanged?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function sandboxCreate() {
    setBusy(true);
    setError(null);
    try {
      const res = await ipc.plaidSandboxCreateTestItem();
      setNotice(`Created Plaid Sandbox test item ${res.itemId}. Map its accounts to start syncing mock transactions.`);
      await reload();
      setMappingTarget({ itemId: res.itemId, institutionName: 'First Platypus Bank (Sandbox)' });
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function simulateReauth(itemId: string) {
    setBusy(true);
    setError(null);
    try {
      await ipc.plaidSandboxResetLogin(itemId);
      await reload();
      setNotice('Sandbox login reset — item now shows needs_reauth. Use Reconnect to run Update Mode.');
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function tombstoneAction(action: 'keep' | 'remove', ids: string[]) {
    if (!budgetId || ids.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      if (action === 'keep') {
        await ipc.plaidKeepRemovedTransactions(ids);
        setNotice(`Kept ${ids.length} transaction(s); they are restored to your ledger.`);
      } else {
        await ipc.plaidConfirmRemoveTransactions(budgetId, ids);
        setNotice(`Permanently removed ${ids.length} bank-deleted transaction(s) (Undo available).`);
      }
      await reload();
      onDataChanged?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  const needsReauth = items.filter((i) => i.status === 'needs_reauth');
  const consentWarn = items.filter((i) => i.consentWarning && i.status !== 'needs_reauth');
  const spendingCats = categories.filter((c) => c.isIncome === 0 && c.isCreditCardPayment === 0);

  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">Banks &amp; Sync</h1>
          <p className="text-sm text-slate-500 dark:text-slate-400">
            Connect bank accounts via Plaid Hosted Link or SimpleFIN, review mappings, and sync transactions on your own credentials.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => void beginLink()} disabled={busy}>
            <Building2 className="h-4 w-4" aria-hidden="true" /> Connect a bank
          </Button>
          <Button variant="secondary" onClick={() => void runSync()} disabled={busy || items.length === 0}>
            <RefreshCw className="h-4 w-4" aria-hidden="true" /> Sync all now
          </Button>
        </div>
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

      {needsReauth.map((item) => (
        <div
          key={item.itemId}
          role="alert"
          className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-300 bg-amber-50 p-4 dark:border-amber-800 dark:bg-amber-950/40"
        >
          <div className="flex items-start gap-3">
            <ShieldAlert className="mt-0.5 h-5 w-5 text-amber-600" aria-hidden="true" />
            <div>
              <p className="font-medium text-amber-900 dark:text-amber-200">
                {item.institutionName ?? item.itemId} needs re-authentication
              </p>
              <p className="text-xs text-amber-800 dark:text-amber-300">
                {item.lastErrorMessage ?? item.lastErrorCode ?? 'Bank login expired. Update Mode re-authenticates without duplicating the Item.'}
              </p>
            </div>
          </div>
          <Button size="sm" onClick={() => void beginLink(item.itemId)} disabled={busy}>
            Reconnect {item.institutionName ?? 'bank'}
          </Button>
        </div>
      ))}

      {consentWarn.map((item) => (
        <div
          key={`consent-${item.itemId}`}
          className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-200 bg-amber-50/70 p-3 text-xs text-amber-900 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-200"
        >
          <span>
            {item.institutionName ?? item.itemId}: bank consent expires in {item.consentExpiresInDays} day(s). Reconnect soon to avoid interruption.
          </span>
          <Button size="sm" variant="secondary" onClick={() => void beginLink(item.itemId)} disabled={busy}>
            Renew consent
          </Button>
        </div>
      ))}

      {removedTxns.length > 0 && (
        <Card>
          <CardHeader
            title={`Bank removed ${removedTxns.length} transaction(s) — review required`}
            description="Removed by your bank (often pending-to-posted replacements). They are hidden from your budget until you decide. Nothing is hard-deleted until you confirm."
            action={
              <div className="flex gap-2">
                <Button size="sm" variant="secondary" disabled={busy} onClick={() => void tombstoneAction('keep', removedTxns.map((t) => t.id))}>
                  Keep all
                </Button>
                <Button size="sm" variant="destructive" disabled={busy} onClick={() => void tombstoneAction('remove', removedTxns.map((t) => t.id))}>
                  Remove all
                </Button>
              </div>
            }
          />
          <CardContent className="space-y-2">
            {removedTxns.map((t) => (
              <div key={t.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-slate-200 px-3 py-2 text-xs dark:border-slate-800">
                <span>
                  {t.postedDate} · {t.payeeName} · {t.accountName} · <strong>{formatMoneyMinor(t.amountMinor, currencyCode, true)}</strong>
                  {t.categoryName ? ` · ${t.categoryName}` : ''}
                </span>
                <div className="flex gap-2">
                  <Button size="sm" variant="secondary" onClick={() => void tombstoneAction('keep', [t.id])}>Keep</Button>
                  <Button size="sm" variant="ghost" onClick={() => void tombstoneAction('remove', [t.id])}>Confirm remove</Button>
                </div>
              </div>
            ))}
          </CardContent>
        </Card>
      )}

      {activeSession && (
        <Card>
          <CardHeader
            title={activeSession.info.sessionId.includes('upd') || activeSession.status?.kind === 'update' ? 'Update Mode session' : 'Hosted Link in your browser'}
            description={`Link session ${activeSession.info.sessionId} · expires ${new Date(activeSession.info.expiresAt).toLocaleString()}`}
          />
          <CardContent className="space-y-3">
            <p className="text-sm text-slate-600 dark:text-slate-300">
              {activeSession.status?.statusMessage ?? 'Opening Plaid Hosted Link in your default system browser…'}
            </p>
            <div className="flex flex-wrap items-center gap-2">
              <Badge variant={activeSession.status?.status === 'completed' ? 'success' : activeSession.status?.status === 'waiting' || !activeSession.status ? 'accent' : 'neutral'}>
                Status: {activeSession.status?.status ?? 'waiting'}
              </Badge>
              <Button size="sm" variant="secondary" onClick={() => void openAgain()}>
                <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" /> Open link again
              </Button>
              <Button size="sm" variant="secondary" onClick={() => void copyLink()}>
                {copied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />} {copied ? 'Copied' : 'Copy link'}
              </Button>
              <Button size="sm" variant="secondary" onClick={() => void checkSessionNow()}>
                Check now
              </Button>
              {activeSession.status?.status !== 'cancelled' && activeSession.status?.status !== 'completed' && (
                <Button size="sm" variant="ghost" onClick={() => void cancelSession()}>
                  Cancel session
                </Button>
              )}
            </div>
          </CardContent>
        </Card>
      )}

      <PlaidCredentialsCard ipc={ipc} onSaved={reload} />

      <SimpleFinSection
        ipc={ipc}
        budgetId={budgetId}
        currencyCode={currencyCode}
        onDataChanged={onDataChanged}
      />

      {config?.environment === 'sandbox' && (
        <Card>
          <CardHeader
            title="Plaid Sandbox tools"
            description="Test bank connections without touching real money. Only available when Environment is Sandbox."
            action={<Badge variant="accent">ins_109508</Badge>}
          />
          <CardContent className="flex flex-wrap items-center gap-3">
            <Button size="sm" variant="secondary" disabled={busy} onClick={() => void sandboxCreate()}>
              <Plus className="h-3.5 w-3.5" aria-hidden="true" /> Create sandbox test item
            </Button>
            <span className="text-xs text-slate-500">Creates First Platypus Bank sandbox data, then lets you map accounts.</span>
          </CardContent>
        </Card>
      )}

      <div className="space-y-4">
        <h2 className="text-base font-semibold text-slate-800 dark:text-slate-200">Connected Items ({items.length})</h2>
        {items.length === 0 ? (
          <p className="rounded-lg border border-dashed border-slate-300 p-6 text-center text-sm text-slate-500 dark:border-slate-700">
            No bank Items connected yet. Save your Plaid credentials above, then click &quot;Connect a bank&quot; — or create a Sandbox test item.
          </p>
        ) : (
          items.map((item) => (
            <Card key={item.itemId} data-item-id={item.itemId}>
              <CardHeader
                title={item.institutionName ?? item.itemId}
                description={`Item ${item.itemId} · ${item.environment} · ${item.linkedAccountCount} linked account(s)`}
                action={
                  <Badge variant={item.status === 'active' ? 'success' : item.status === 'needs_reauth' ? 'warning' : 'neutral'}>
                    {item.status}
                  </Badge>
                }
              />
              <CardContent className="space-y-3">
                <div className="flex flex-wrap items-center gap-4 text-xs text-slate-500 dark:text-slate-400">
                  <span>Last sync: {item.lastSyncAt ? new Date(item.lastSyncAt).toLocaleString() : 'never'}</span>
                  <span>Cursor: {item.transactionsCursorSet ? 'saved' : 'not started'}</span>
                  {item.consecutiveErrors > 0 && <span>Consecutive errors: {item.consecutiveErrors}</span>}
                  {item.lastErrorCode && <span className="text-amber-700 dark:text-amber-300">Last error: {item.lastErrorCode}</span>}
                </div>
                <div className="flex flex-wrap gap-2">
                  {item.accounts.map((a) => (
                    <span key={a.plaidAccountId} className="rounded-full bg-slate-100 px-3 py-1 text-xs text-slate-700 dark:bg-slate-800 dark:text-slate-200">
                      {a.name ?? a.plaidAccountId} {a.mask ? `••${a.mask}` : ''} ·{' '}
                      {a.linkedLocalAccountId ? `linked (${a.trackingMode})` : a.trackingMode === 'ignored' ? 'ignored' : 'unmapped'}
                    </span>
                  ))}
                </div>
                <div className="flex flex-wrap gap-2">
                  <Button size="sm" onClick={() => void runSync(item.itemId)} disabled={busy} aria-label={`Sync item ${item.institutionName}`}>
                    Sync
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => setMappingTarget({ itemId: item.itemId, institutionName: item.institutionName })}
                  >
                    Map accounts
                  </Button>
                  <Button size="sm" variant="secondary" onClick={() => setRefreshModalItem(item)}>
                    Force refresh from bank
                  </Button>
                  {item.environment === 'sandbox' && (
                    <Button size="sm" variant="secondary" disabled={busy} onClick={() => void simulateReauth(item.itemId)}>
                      Sandbox simulate re-auth
                    </Button>
                  )}
                  {item.status === 'needs_reauth' && (
                    <Button size="sm" onClick={() => void beginLink(item.itemId)} disabled={busy}>
                      Reconnect (Update Mode)
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setDisconnectMode('keep_history');
                      setDisconnectModalItem(item);
                    }}
                  >
                    Disconnect
                  </Button>
                </div>
              </CardContent>
            </Card>
          ))
        )}
      </div>

      {budgetId && pfc && (
        <Card>
          <CardHeader
            title="Plaid category (PFC) → budget category mappings"
            description="Only mappings you explicitly save here are auto-applied to unmapped bank rows. Without a match, rows stay uncategorized for review."
          />
          <CardContent className="space-y-4">
            {pfc.mappings.length > 0 && (
              <div className="space-y-2">
                <h3 className="text-xs font-semibold uppercase tracking-wide text-slate-500">Saved mappings</h3>
                {pfc.mappings.map((m) => (
                  <div key={`${m.pfcPrimary}:${m.pfcDetailed}`} className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-slate-50 px-3 py-2 text-xs dark:bg-slate-950">
                    <span>
                      <code className="font-mono">{m.pfcPrimary}{m.pfcDetailed ? ` / ${m.pfcDetailed}` : ' (all detailed)'}</code> →{' '}
                      <strong>{m.categoryName ?? m.categoryId}</strong> <Badge>{m.source}</Badge>
                    </span>
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={`Delete PFC mapping ${m.pfcPrimary} ${m.pfcDetailed}`}
                      onClick={() =>
                        void ipc.plaidDeletePfcMapping(m.pfcPrimary, m.pfcDetailed || null).then(() => reload())
                      }
                    >
                      <Trash2 className="h-3.5 w-3.5" /> Delete
                    </Button>
                  </div>
                ))}
              </div>
            )}
            {pfc.seenPairs.length > 0 ? (
              <div className="space-y-2">
                <h3 className="text-xs font-semibold uppercase tracking-wide text-slate-500">Seen Plaid categories</h3>
                {pfc.seenPairs.slice(0, 30).map((p) => {
                  const key = `${p.pfcPrimary}|${p.pfcDetailed}`;
                  const chosen = pfcDraft[key] ?? p.mappedCategoryId ?? spendingCats[0]?.id ?? '';
                  return (
                    <div key={key} className="flex flex-wrap items-center gap-2 text-xs">
                      <span className="min-w-64 font-mono">
                        {p.pfcPrimary} / {p.pfcDetailed} ({p.transactionCount})
                      </span>
                      <Select
                        aria-label={`Category for PFC ${p.pfcPrimary} ${p.pfcDetailed}`}
                        value={chosen}
                        onChange={(e) => setPfcDraft((prev) => ({ ...prev, [key]: e.target.value }))}
                      >
                        {spendingCats.map((c) => (
                          <option key={c.id} value={c.id}>
                            {c.name}
                          </option>
                        ))}
                      </Select>
                      <Button
                        size="sm"
                        variant="secondary"
                        disabled={!chosen}
                        onClick={() => void ipc.plaidSetPfcMapping(p.pfcPrimary, p.pfcDetailed || null, chosen).then(() => reload())}
                      >
                        Save mapping
                      </Button>
                    </div>
                  );
                })}
              </div>
            ) : (
              <p className="text-xs text-slate-500">No Plaid categories seen yet — sync an Item first.</p>
            )}
          </CardContent>
        </Card>
      )}

      {mappingTarget && (
        <AccountMappingModal
          ipc={ipc}
          budgetId={budgetId}
          currencyCode={currencyCode}
          itemId={mappingTarget.itemId}
          institutionName={mappingTarget.institutionName}
          onClose={() => setMappingTarget(null)}
          onConfirmed={async () => {
            setNotice('Accounts mapped and initial Plaid sync started.');
            await reload();
            onDataChanged?.();
          }}
        />
      )}

      {refreshModalItem && (
        <div role="dialog" aria-modal="true" aria-label="Confirm bank refresh" className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4">
          <Card className="animate-modal-in w-full max-w-md">
            <CardHeader title="Force refresh from bank?" description="This calls Plaid /transactions/refresh, which pulls directly from your bank outside Plaid's normal 1–4× daily schedule." />
            <CardContent className="space-y-4 text-sm text-slate-600 dark:text-slate-300">
              <p>Depending on your Plaid plan, forced refreshes may incur additional per-refresh fees. Normal background syncs never call this endpoint.</p>
              <div className="flex justify-end gap-2">
                <Button variant="secondary" onClick={() => setRefreshModalItem(null)}>Cancel</Button>
                <Button disabled={busy} onClick={() => void confirmForceRefresh()}>Force refresh (I understand fees)</Button>
              </div>
            </CardContent>
          </Card>
        </div>
      )}

      {disconnectModalItem && (
        <div role="dialog" aria-modal="true" aria-label="Disconnect bank item" className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4">
          <Card className="animate-modal-in w-full max-w-lg">
            <CardHeader title={`Disconnect ${disconnectModalItem.institutionName ?? disconnectModalItem.itemId}?`} description="Access tokens are removed from the keychain and Plaid /item/remove is attempted." />
            <CardContent className="space-y-4">
              <label className="flex items-start gap-2 text-sm">
                <input
                  type="radio"
                  name="disconnect-mode"
                  checked={disconnectMode === 'keep_history'}
                  onChange={() => setDisconnectMode('keep_history')}
                />
                <span>
                  <strong>Keep local transaction history</strong> — accounts stay in your budget with all imported and manual transactions intact; bank link is unlinked.
                </span>
              </label>
              <label className="flex items-start gap-2 text-sm">
                <input
                  type="radio"
                  name="disconnect-mode"
                  checked={disconnectMode === 'delete_imported_history'}
                  onChange={() => setDisconnectMode('delete_imported_history')}
                />
                <span>
                  <strong>Also delete imported Plaid transactions</strong> — deletes rows with source = Plaid from this Item (manual entries are kept). Recorded as an undoable batch.
                </span>
              </label>
              <div className="flex justify-end gap-2">
                <Button variant="secondary" onClick={() => setDisconnectModalItem(null)}>Cancel</Button>
                <Button variant="destructive" disabled={busy} onClick={() => void confirmDisconnect()}>Disconnect</Button>
              </div>
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );
}
