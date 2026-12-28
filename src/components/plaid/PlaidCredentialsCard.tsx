import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { CheckCircle2, ExternalLink, KeyRound, ShieldCheck } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type { PlaidConfigView } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input } from '../ui/input';

export function PlaidCredentialsCard({
  ipc,
  showSettings = false,
  onSaved,
}: {
  ipc: IpcBridge;
  showSettings?: boolean;
  onSaved?: () => void | Promise<void>;
}) {
  const [config, setConfig] = useState<PlaidConfigView | null>(null);
  const [clientId, setClientId] = useState('');
  const [secret, setSecret] = useState('');
  const [countryCodes, setCountryCodes] = useState('US');
  const [daysRequested, setDaysRequested] = useState('365');
  const [intervalMinutes, setIntervalMinutes] = useState('240');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const cfg = await ipc.plaidGetConfig();
      setConfig(cfg);
      setClientId(cfg.clientId ?? '');
      setCountryCodes(cfg.countryCodes.join(', '));
      setDaysRequested(String(cfg.daysRequested));
      setIntervalMinutes(String(cfg.syncIntervalMinutes));
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc]);

  useEffect(() => {
    void load();
  }, [load]);

  async function saveCredentials(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      if (clientId.trim()) {
        await ipc.plaidSaveConfig({ clientId: clientId.trim() });
      }
      if (secret.trim()) {
        // Secret is sent straight to Rust SecretStore and cleared from React state immediately.
        await ipc.plaidSaveSecret(secret);
        setSecret('');
      }
      await load();
      setNotice('Plaid credentials saved. Secret stored in OS keychain (only last4 shown).');
      await onSaved?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function toggleEnvironment(env: string) {
    setBusy(true);
    setError(null);
    setSecret('');
    try {
      await ipc.plaidSaveConfig({ environment: env });
      await load();
      await onSaved?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function clearSecret() {
    setBusy(true);
    setError(null);
    try {
      await ipc.plaidClearSecret();
      setSecret('');
      await load();
      await onSaved?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function testCredentials() {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      if (clientId.trim()) {
        await ipc.plaidSaveConfig({ clientId: clientId.trim() });
      }
      const res = await ipc.plaidTestCredentials();
      setNotice(`Credentials OK (${res.environment}): ${res.institutionSampleCount} sample institution returned.`);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function saveAdvanced(patch: Parameters<IpcBridge['plaidSaveConfig']>[0], label: string) {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const next = await ipc.plaidSaveConfig(patch);
      setConfig(next);
      setNotice(`${label} updated.`);
      await onSaved?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function openDashboard() {
    try {
      await ipc.openExternalHttpsUrl('https://dashboard.plaid.com');
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  return (
    <Card>
      <CardHeader
        title="Plaid credentials & connection settings"
        description="Bring your own Plaid developer team credentials. Calls go directly from this computer to Plaid — never through a byok-budget server."
        action={<KeyRound className="h-4 w-4 text-slate-400" aria-hidden="true" />}
      />
      <CardContent className="space-y-4">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className="font-medium text-slate-600 dark:text-slate-300">Environment:</span>
          <Button
            size="sm"
            variant={config?.environment !== 'production' ? 'primary' : 'secondary'}
            onClick={() => void toggleEnvironment('sandbox')}
            disabled={busy}
          >
            Sandbox (test banks)
          </Button>
          <Button
            size="sm"
            variant={config?.environment === 'production' ? 'primary' : 'secondary'}
            onClick={() => void toggleEnvironment('production')}
            disabled={busy}
          >
            Production (real banks)
          </Button>
          {config?.hasSecret && (
            <Badge variant="success">
              <CheckCircle2 className="mr-1 h-3 w-3" aria-hidden="true" />
              Secret stored · last4 {config.secretLast4}
            </Badge>
          )}
          {!config?.hasSecret && <Badge variant="warning">No secret saved for {config?.environment ?? 'env'}</Badge>}
          {config?.configured && <Badge variant="accent">Ready to link</Badge>}
        </div>

        <div className="flex items-start gap-2 rounded-lg bg-slate-50 p-3 text-xs text-slate-600 dark:bg-slate-950 dark:text-slate-400">
          <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-accent-600" aria-hidden="true" />
          <p>
            Plaid secret and Item access tokens are kept in the OS keychain only — never in SQLite, logs, or the webview.
            Bank linking uses Hosted Link in your system browser so our Content Security Policy stays locked down.
          </p>
        </div>

        {error && (
          <p role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
            {error}
          </p>
        )}
        {notice && (
          <p role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-200">
            {notice}
          </p>
        )}

        <form onSubmit={(e) => void saveCredentials(e)} className="grid grid-cols-1 gap-4 md:grid-cols-2">
          <div>
            <label htmlFor="plaid-client-id" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
              Plaid client_id ({config?.environment ?? 'sandbox'})
            </label>
            <Input
              id="plaid-client-id"
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
              placeholder="e.g. 65f... your Plaid team client_id"
              autoComplete="off"
            />
          </div>
          <div>
            <label htmlFor="plaid-secret-input" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
              Plaid secret ({config?.environment ?? 'sandbox'}) — cleared after saving
            </label>
            <Input
              id="plaid-secret-input"
              type="password"
              value={secret}
              onChange={(e) => setSecret(e.target.value)}
              placeholder={config?.hasSecret ? 'Enter new secret to replace stored one' : 'Paste Plaid secret'}
              autoComplete="new-password"
            />
          </div>
          <div className="md:col-span-2 flex flex-wrap gap-2">
            <Button type="submit" size="sm" disabled={busy || (!clientId.trim() && !secret.trim())}>
              Save credentials
            </Button>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              disabled={busy || (!config?.hasSecret && !secret.trim())}
              onClick={() => void testCredentials()}
            >
              Test credentials
            </Button>
            {config?.hasSecret && (
              <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={() => void clearSecret()}>
                Clear saved secret
              </Button>
            )}
            <Button type="button" size="sm" variant="ghost" onClick={() => void openDashboard()}>
              <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" /> Open Plaid Dashboard
            </Button>
          </div>
        </form>

        {showSettings && config && (
          <div className="space-y-3 border-t border-slate-100 pt-4 dark:border-slate-800">
            <h3 className="text-sm font-semibold text-slate-800 dark:text-slate-200">Sync & categorization options</h3>
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
              <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                History window (days, 30–730)
                <div className="mt-1 flex gap-2">
                  <Input
                    type="number"
                    min={30}
                    max={730}
                    aria-label="Plaid days requested"
                    value={daysRequested}
                    onChange={(e) => setDaysRequested(e.target.value)}
                  />
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    onClick={() => void saveAdvanced({ daysRequested: Number(daysRequested) }, 'Days requested')}
                  >
                    Apply
                  </Button>
                </div>
              </label>
              <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                Country codes (comma separated)
                <div className="mt-1 flex gap-2">
                  <Input
                    aria-label="Plaid country codes"
                    value={countryCodes}
                    onChange={(e) => setCountryCodes(e.target.value)}
                    placeholder="US"
                  />
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    onClick={() =>
                      void saveAdvanced(
                        {
                          countryCodes: countryCodes
                            .split(',')
                            .map((c) => c.trim().toUpperCase())
                            .filter(Boolean),
                        },
                        'Country codes',
                      )
                    }
                  >
                    Apply
                  </Button>
                </div>
              </label>
              <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                Sync interval (minutes, min 15)
                <div className="mt-1 flex gap-2">
                  <Input
                    type="number"
                    min={15}
                    aria-label="Plaid sync interval minutes"
                    value={intervalMinutes}
                    onChange={(e) => setIntervalMinutes(e.target.value)}
                  />
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    onClick={() => void saveAdvanced({ syncIntervalMinutes: Number(intervalMinutes) }, 'Sync interval')}
                  >
                    Apply
                  </Button>
                </div>
              </label>
            </div>
            <div className="grid grid-cols-1 gap-2 text-sm sm:grid-cols-2">
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={config.autoSyncEnabled}
                  onChange={(e) => void saveAdvanced({ autoSyncEnabled: e.target.checked }, 'Auto-sync')}
                />
                Auto-sync on schedule & app launch
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={config.learnPfcMappings}
                  onChange={(e) => void saveAdvanced({ learnPfcMappings: e.target.checked }, 'Learn PFC mappings')}
                />
                Learn PFC → category from my categorizations
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={config.autoAiOnSync}
                  onChange={(e) => void saveAdvanced({ autoAiOnSync: e.target.checked }, 'Auto AI on sync')}
                />
                AI categorization runs automatically on new Plaid rows (core AI)
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={config.usePlaidRecurring}
                  onChange={(e) => void saveAdvanced({ usePlaidRecurring: e.target.checked }, 'Plaid recurring enrichment')}
                />
                Use Plaid recurring streams enrichment (may incur per-item fees)
              </label>
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
