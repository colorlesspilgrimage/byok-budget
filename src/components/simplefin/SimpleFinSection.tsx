import { useCallback, useEffect, useState } from 'react';
import { ExternalLink, RefreshCw, ShieldAlert } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type {
  SimplefinConfigPatch,
  SimplefinConfigView,
  SimplefinConnectionView,
  SimplefinSyncSummary,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { SimpleFinMappingModal } from './SimpleFinMappingModal';

const INTERVAL_OPTIONS: Array<{ value: number; label: string }> = [
  { value: 60, label: 'Every hour (60 min)' },
  { value: 360, label: 'Every 6 hours' },
  { value: 720, label: 'Every 12 hours' },
  { value: 1440, label: 'Every 24 hours (default)' },
];

const HISTORY_OPTIONS = [30, 60, 90];

export function SimpleFinSection({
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
  const [config, setConfig] = useState<SimplefinConfigView | null>(null);
  const [connections, setConnections] = useState<SimplefinConnectionView[]>([]);
  const [token, setToken] = useState('');
  const [reconnectTokens, setReconnectTokens] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [mappingTarget, setMappingTarget] = useState<{
    connectionId: string;
    institutionName: string;
  } | null>(null);
  const [disconnectTarget, setDisconnectTarget] = useState<SimplefinConnectionView | null>(null);
  const [disconnectMode, setDisconnectMode] = useState<'keep_history' | 'delete_imported_history'>(
    'keep_history',
  );

  const reload = useCallback(async () => {
    try {
      const [cfg, conns] = await Promise.all([
        ipc.simplefinGetConfig(),
        ipc.simplefinListConnections(),
      ]);
      setConfig(cfg);
      setConnections(conns);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc]);

  useEffect(() => {
    void reload();
  }, [reload]);

  async function saveConfig(patch: SimplefinConfigPatch) {
    setError(null);
    try {
      const next = await ipc.simplefinSaveConfig(patch);
      setConfig(next);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function openBridge() {
    setError(null);
    try {
      await ipc.simplefinOpenBridge();
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function connect() {
    const trimmed = token.trim();
    if (!trimmed) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const res = await ipc.simplefinConnectToken(trimmed, budgetId);
      setToken('');
      await reload();
      setNotice(
        `Connected ${res.institutionName} (${res.accountCount} account(s)). Review the account mapping to start syncing.`,
      );
      setMappingTarget({ connectionId: res.connectionId, institutionName: res.institutionName });
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  function summarizeSync(summaries: SimplefinSyncSummary[]) {
    const added = summaries.reduce((sum, s) => sum + s.addedCount, 0);
    const modified = summaries.reduce((sum, s) => sum + s.modifiedCount, 0);
    if (summaries.some((s) => s.status === 'needs_reauth')) {
      return 'SimpleFIN sync needs re-authentication. Add a fresh setup token to reconnect the connection.';
    }
    return `SimpleFIN sync finished: ${added} added, ${modified} modified.`;
  }

  async function runSync(connectionId?: string) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const summaries = await ipc.simplefinSyncNow(connectionId ?? null);
      setNotice(summarizeSync(summaries));
      await reload();
      onDataChanged?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function reconnect(connection: SimplefinConnectionView) {
    const value = (reconnectTokens[connection.connectionId] ?? '').trim();
    if (!value) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const summary = await ipc.simplefinReconnectToken(connection.connectionId, value);
      setReconnectTokens((prev) => ({ ...prev, [connection.connectionId]: '' }));
      setNotice(`SimpleFIN reconnected and synced: ${summary.addedCount} added, ${summary.modifiedCount} modified.`);
      await reload();
      onDataChanged?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function confirmDisconnect() {
    if (!disconnectTarget) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const res = await ipc.simplefinDisconnectConnection(
        disconnectTarget.connectionId,
        disconnectMode,
      );
      let msg = `Disconnected ${disconnectTarget.label} (${res.mode}).`;
      if (res.deletedTransactionCount > 0) {
        msg += ` Deleted ${res.deletedTransactionCount} imported SimpleFIN row(s).`;
        msg += res.undoBatchId
          ? ' Undo is available in transaction/budget history.'
          : '';
      } else if (res.mode === 'keep_history') {
        msg += ' Local history kept.';
      }
      if (res.note) msg += ` ${res.note}`;
      setNotice(msg);
      setDisconnectTarget(null);
      await reload();
      onDataChanged?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="space-y-4">
      <Card>
        <CardHeader
          title="SimpleFIN Bank Sync"
          description="Read-only bank sync over the open SimpleFIN protocol. Connect your own SimpleFIN Bridge subscription (about $15/yr, paid directly to SimpleFIN) and paste its setup token — no developer Plaid account needed. Tokens are exchanged locally and the access URL is never shown to this window."
          action={<Badge variant="accent">Open protocol · US/CA</Badge>}
        />
        <CardContent className="space-y-4">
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
              role="status"
              className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-200"
            >
              {notice}
            </div>
          )}

          <div className="space-y-2">
            <label
              htmlFor="simplefin-setup-token"
              className="block text-xs font-medium text-slate-600 dark:text-slate-300"
            >
              SimpleFIN setup token
            </label>
            <div className="flex flex-wrap items-center gap-2">
              <Input
                id="simplefin-setup-token"
                type="password"
                aria-label="SimpleFIN setup token"
                placeholder="Paste your SimpleFIN Bridge setup token"
                value={token}
                onChange={(e) => setToken(e.target.value)}
                className="min-w-64 flex-1"
              />
              <Button onClick={() => void connect()} disabled={busy || token.trim() === ''}>
                Connect with SimpleFIN
              </Button>
              <Button variant="secondary" onClick={() => void openBridge()} disabled={busy}>
                <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" /> Open SimpleFIN Bridge
              </Button>
            </div>
            <p className="text-xs text-slate-500 dark:text-slate-400">
              Get a setup token at{' '}
              <span className="font-mono">https://beta-bridge.simplefin.org/</span>. Pending
              transactions are off by default because SimpleFIN Bridge refreshes roughly once a day.
            </p>
          </div>

          {config && (
            <div className="grid grid-cols-1 gap-4 rounded-lg border border-slate-200 p-4 dark:border-slate-800 sm:grid-cols-2">
              <label className="flex items-start gap-2 text-sm text-slate-700 dark:text-slate-300">
                <input
                  type="checkbox"
                  className="mt-0.5"
                  checked={config.autoSyncEnabled}
                  onChange={(e) => void saveConfig({ autoSyncEnabled: e.target.checked })}
                />
                <span>
                  <strong className="font-medium">Auto-sync SimpleFIN</strong>
                  <span className="block text-xs text-slate-500 dark:text-slate-400">
                    Pull new transactions on a schedule while the app is open.
                  </span>
                </span>
              </label>
              <label className="flex items-start gap-2 text-sm text-slate-700 dark:text-slate-300">
                <input
                  type="checkbox"
                  className="mt-0.5"
                  checked={config.includePending}
                  onChange={(e) => void saveConfig({ includePending: e.target.checked })}
                />
                <span>
                  <strong className="font-medium">Include pending transactions</strong>
                  <span className="block text-xs text-slate-500 dark:text-slate-400">
                    Off by default to avoid pending/posted duplicate surprises. SimpleFIN Bridge
                    refreshes about once a day.
                  </span>
                </span>
              </label>
              <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                Sync interval
                <Select
                  className="mt-1 w-full"
                  aria-label="Sync interval"
                  value={String(config.syncIntervalMinutes)}
                  onChange={(e) => void saveConfig({ syncIntervalMinutes: Number(e.target.value) })}
                >
                  {!INTERVAL_OPTIONS.some((o) => o.value === config.syncIntervalMinutes) && (
                    <option value={String(config.syncIntervalMinutes)}>
                      Every {config.syncIntervalMinutes} minutes
                    </option>
                  )}
                  {INTERVAL_OPTIONS.map((o) => (
                    <option key={o.value} value={String(o.value)}>
                      {o.label}
                    </option>
                  ))}
                </Select>
                <span className="mt-1 block font-normal text-slate-500 dark:text-slate-400">
                  Minimum 60 minutes; SimpleFIN Bridge suggests about 24 requests/day.
                </span>
              </label>
              <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                History days
                <Select
                  className="mt-1 w-full"
                  aria-label="History days"
                  value={String(config.historyDays)}
                  onChange={(e) => void saveConfig({ historyDays: Number(e.target.value) })}
                >
                  {!HISTORY_OPTIONS.includes(config.historyDays) && (
                    <option value={String(config.historyDays)}>{config.historyDays} days</option>
                  )}
                  {HISTORY_OPTIONS.map((d) => (
                    <option key={d} value={String(d)}>
                      {d} days
                    </option>
                  ))}
                </Select>
                <span className="mt-1 block font-normal text-slate-500 dark:text-slate-400">
                  Max 90 days per request window.
                </span>
              </label>
            </div>
          )}
        </CardContent>
      </Card>

      <div className="space-y-4">
        <h2 className="text-base font-semibold text-slate-800 dark:text-slate-200">
          SimpleFIN connections ({connections.length})
        </h2>
        {connections.length === 0 ? (
          <p className="rounded-lg border border-dashed border-slate-300 p-6 text-center text-sm text-slate-500 dark:border-slate-700">
            No SimpleFIN connections yet. Paste a setup token above to connect.
          </p>
        ) : (
          connections.map((conn) => (
            <Card key={conn.connectionId} data-connection-id={conn.connectionId}>
              <CardHeader
                title={conn.label}
                description="Read-only SimpleFIN Bridge connection"
                action={
                  <Badge
                    variant={
                      conn.status === 'active'
                        ? 'success'
                        : conn.status === 'needs_reauth'
                          ? 'warning'
                          : 'neutral'
                    }
                  >
                    {conn.status}
                  </Badge>
                }
              />
              <CardContent className="space-y-3">
                <div className="flex flex-wrap items-center gap-4 text-xs text-slate-500 dark:text-slate-400">
                  <span>
                    Last sync: {conn.lastSyncAt ? new Date(conn.lastSyncAt).toLocaleString() : 'never'}
                  </span>
                  <span>{conn.linkedAccountCount} linked account(s)</span>
                  {conn.consecutiveErrors > 0 && (
                    <span>Consecutive errors: {conn.consecutiveErrors}</span>
                  )}
                  {conn.lastErrorMessage && (
                    <span className="text-amber-700 dark:text-amber-300">
                      Last error: {conn.lastErrorMessage}
                    </span>
                  )}
                </div>

                {conn.status === 'needs_reauth' && (
                  <div
                    role="alert"
                    className="space-y-3 rounded-xl border border-amber-300 bg-amber-50 p-4 dark:border-amber-800 dark:bg-amber-950/40"
                  >
                    <div className="flex items-start gap-2">
                      <ShieldAlert className="mt-0.5 h-4 w-4 text-amber-600" aria-hidden="true" />
                      <div className="text-sm text-amber-900 dark:text-amber-200">
                        <p className="font-medium">SimpleFIN connection needs re-authentication</p>
                        <p className="text-xs text-amber-800 dark:text-amber-300">
                          {conn.lastErrorMessage ??
                            'Get a fresh setup token from SimpleFIN Bridge and reconnect.'}
                        </p>
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                      <Input
                        type="password"
                        aria-label={`Reconnect SimpleFIN setup token`}
                        placeholder="Paste a fresh setup token"
                        value={reconnectTokens[conn.connectionId] ?? ''}
                        onChange={(e) =>
                          setReconnectTokens((prev) => ({
                            ...prev,
                            [conn.connectionId]: e.target.value,
                          }))
                        }
                        className="max-w-sm"
                      />
                      <Button
                        size="sm"
                        onClick={() => void reconnect(conn)}
                        disabled={
                          busy || (reconnectTokens[conn.connectionId] ?? '').trim() === ''
                        }
                      >
                        Reconnect
                      </Button>
                    </div>
                  </div>
                )}

                <div className="flex flex-wrap gap-2">
                  {conn.accounts.map((a) => {
                    const linked = a.linkedLocalAccountId !== null;
                    const statusLabel = linked
                      ? 'linked'
                      : a.trackingMode === 'ignored'
                        ? 'ignored'
                        : 'unmapped';
                    return (
                      <span
                        key={a.simplefinAccountId}
                        className="rounded-full bg-slate-100 px-3 py-1 text-xs text-slate-700 dark:bg-slate-800 dark:text-slate-200"
                      >
                        {a.name ?? a.simplefinAccountId}
                        {a.balanceMinor !== null
                          ? ` · ${formatMoneyMinor(a.balanceMinor, a.currency ?? currencyCode)}`
                          : ''}
                        {` · ${statusLabel}`}
                      </span>
                    );
                  })}
                </div>

                <div className="flex flex-wrap gap-2">
                  <Button
                    size="sm"
                    onClick={() => void runSync(conn.connectionId)}
                    disabled={busy}
                    aria-label={`Sync SimpleFIN connection ${conn.label}`}
                  >
                    <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" /> Sync now
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() =>
                      setMappingTarget({
                        connectionId: conn.connectionId,
                        institutionName: conn.label,
                      })
                    }
                  >
                    Map accounts
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setDisconnectMode('keep_history');
                      setDisconnectTarget(conn);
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

      {mappingTarget && (
        <SimpleFinMappingModal
          ipc={ipc}
          budgetId={budgetId}
          currencyCode={currencyCode}
          connectionId={mappingTarget.connectionId}
          institutionName={mappingTarget.institutionName}
          onClose={() => setMappingTarget(null)}
          onConfirmed={async () => {
            setNotice('SimpleFIN accounts mapped and initial sync finished.');
            await reload();
            onDataChanged?.();
          }}
        />
      )}

      {disconnectTarget && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="Disconnect SimpleFIN connection"
          className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
        >
          <Card className="animate-modal-in w-full max-w-lg">
            <CardHeader
              title={`Disconnect ${disconnectTarget.label}?`}
              description="The SimpleFIN setup/access token is removed from local storage. Local accounts stay in your budget either way."
            />
            <CardContent className="space-y-4">
              <label className="flex items-start gap-2 text-sm">
                <input
                  type="radio"
                  name="simplefin-disconnect-mode"
                  checked={disconnectMode === 'keep_history'}
                  onChange={() => setDisconnectMode('keep_history')}
                />
                <span>
                  <strong>Keep local transaction history</strong> — all imported SimpleFIN,
                  manual, and other-provider transactions stay intact; the bank link is removed.
                </span>
              </label>
              <label className="flex items-start gap-2 text-sm">
                <input
                  type="radio"
                  name="simplefin-disconnect-mode"
                  checked={disconnectMode === 'delete_imported_history'}
                  onChange={() => setDisconnectMode('delete_imported_history')}
                />
                <span>
                  <strong>Also delete imported SimpleFIN transactions</strong> — deletes only rows
                  with source = SimpleFIN from accounts linked through this connection. Manual and
                  other-provider rows are kept. Recorded as an undoable batch.
                </span>
              </label>
              <div className="flex justify-end gap-2">
                <Button variant="secondary" onClick={() => setDisconnectTarget(null)}>
                  Cancel
                </Button>
                <Button
                  variant="destructive"
                  disabled={busy}
                  onClick={() => void confirmDisconnect()}
                >
                  Disconnect
                </Button>
              </div>
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );
}
