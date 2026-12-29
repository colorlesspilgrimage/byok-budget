import { useState, type FormEvent, type ReactNode } from 'react';
import { CheckCircle2, Database, Eye, EyeOff, KeyRound, Lock, ShieldCheck, Trash2 } from 'lucide-react';
import type { IpcBridge } from '../lib/ipc';
import { formatIpcError } from '../lib/ipc';
import type { AppHealth, Budget, SecretPutStatus } from '../types';
import { BackupRestoreCard, DemoDataCard, ExportCard } from './settings/DataManagementCards';
import { DesktopBehaviorCard, UpdatesAboutCard } from './settings/DesktopCards';
import { AppearanceCard } from './settings/AppearanceCard';
import { Badge } from './ui/badge';
import { Button } from './ui/button';
import { Card, CardContent, CardHeader } from './ui/card';
import { Input } from './ui/input';
import { PlaidCredentialsCard } from './plaid/PlaidCredentialsCard';
import { useResolvedIpc } from '../lib/workspace';

export function SettingsPage({
  ipc: ipcProp,
  health,
  healthError,
  onRefreshHealth,
  activeBudget,
  onBudgetsChanged,
  onReopenOnboarding,
  updatesCheckTrigger = 0,
}: {
  ipc?: IpcBridge;
  health: AppHealth | null;
  healthError: string | null;
  onRefreshHealth: () => Promise<void>;
  activeBudget?: Budget | null;
  onBudgetsChanged?: (selectBudgetId?: string) => Promise<void> | void;
  onReopenOnboarding?: () => void;
  updatesCheckTrigger?: number;
}) {
  const ipc = useResolvedIpc(ipcProp);
  return (
    <div className="mx-auto max-w-3xl space-y-6">
      <div>
        <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">Settings</h1>
        <p className="text-sm text-slate-500 dark:text-slate-400">
          Appearance, local storage health, secret storage backend, and vault verification.
        </p>
      </div>

      <AppearanceCard />
      <SystemHealthCard health={health} error={healthError} onRefresh={onRefreshHealth} />
      {health?.secretVaultLocked && (
        <VaultUnlockCard ipc={ipc} onUnlocked={onRefreshHealth} />
      )}
      <PlaidCredentialsCard ipc={ipc} showSettings />
      <SecretVaultCard
        ipc={ipc}
        vaultLocked={health?.secretVaultLocked ?? false}
      />
      <ExportCard ipc={ipc} budgetId={activeBudget?.id ?? null} onBudgetsChanged={onBudgetsChanged} />
      <BackupRestoreCard ipc={ipc} onBudgetsChanged={onBudgetsChanged} onRefreshHealth={onRefreshHealth} />
      <DemoDataCard ipc={ipc} activeBudget={activeBudget} onBudgetsChanged={onBudgetsChanged} />
      <DesktopBehaviorCard ipc={ipc} onReopenOnboarding={() => onReopenOnboarding?.()} />
      <UpdatesAboutCard ipc={ipc} version={health?.version ?? null} checkTrigger={updatesCheckTrigger} />
    </div>
  );
}

function SystemHealthCard({
  health,
  error,
  onRefresh,
}: {
  health: AppHealth | null;
  error: string | null;
  onRefresh: () => Promise<void>;
}) {
  return (
    <Card>
      <CardHeader
        title="System health"
        description="Live status reported by the Rust core."
        action={
          <Button size="sm" variant="secondary" onClick={() => void onRefresh()}>
            Refresh
          </Button>
        }
      />
      <CardContent>
        {error && (
          <div role="alert" className="mb-4 rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
            {error}
          </div>
        )}
        {!health ? (
          <p className="text-sm text-slate-500">Loading health status…</p>
        ) : (
          <dl className="grid grid-cols-1 gap-x-8 gap-y-3 sm:grid-cols-2">
            <HealthField label="App version" value={health.version} />
            <HealthField
              label="Database"
              value={
                <span className="inline-flex items-center gap-1.5">
                  <Database className="h-3.5 w-3.5 text-emerald-600" aria-hidden="true" />
                  {health.dbReady ? 'Ready' : 'Not ready'}
                </span>
              }
            />
            <div className="sm:col-span-2">
              <dt className="text-xs font-medium text-slate-500 dark:text-slate-400">SQLite path</dt>
              <dd className="mt-0.5 font-mono text-xs break-all text-slate-800 dark:text-slate-200">
                {health.dbPath}
              </dd>
            </div>
            <HealthField label="Migrations applied" value={String(health.migrationCount)} />
            <HealthField
              label="Secret backend"
              value={
                <Badge variant={health.secretBackend === 'keyring' ? 'success' : 'warning'}>
                  {health.secretBackend === 'keyring' ? 'OS keychain' : 'Encrypted file'}
                </Badge>
              }
            />
          </dl>
        )}
      </CardContent>
    </Card>
  );
}

function HealthField({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div>
      <dt className="text-xs font-medium text-slate-500 dark:text-slate-400">{label}</dt>
      <dd className="mt-0.5 text-sm text-slate-900 dark:text-slate-100">{value}</dd>
    </div>
  );
}

function VaultUnlockCard({
  ipc,
  onUnlocked,
}: {
  ipc: IpcBridge;
  onUnlocked: () => Promise<void>;
}) {
  const [passphrase, setPassphrase] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function onSubmit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await ipc.unlockVault(passphrase);
      setPassphrase('');
      await onUnlocked();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <CardHeader
        title="Unlock encrypted secret vault"
        description="OS keychain is unavailable. Enter your vault passphrase to unlock secrets.enc."
      />
      <CardContent>
        <form onSubmit={(e) => void onSubmit(e)} className="flex flex-wrap items-end gap-3">
          <div className="min-w-60 flex-1">
            <label htmlFor="vault-passphrase" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
              Vault passphrase
            </label>
            <Input
              id="vault-passphrase"
              type="password"
              value={passphrase}
              onChange={(e) => setPassphrase(e.target.value)}
              autoComplete="current-password"
            />
          </div>
          <Button type="submit" disabled={busy || passphrase.length === 0}>
            <Lock className="h-3.5 w-3.5" aria-hidden="true" /> Unlock
          </Button>
        </form>
        {error && (
          <p role="alert" className="mt-3 text-sm text-red-600 dark:text-red-400">
            {error}
          </p>
        )}
      </CardContent>
    </Card>
  );
}

export function SecretVaultCard({
  ipc,
  vaultLocked,
}: {
  ipc: IpcBridge;
  vaultLocked: boolean;
}) {
  const [label, setLabel] = useState('openai-test');
  const [secret, setSecret] = useState('');
  const [showSecret, setShowSecret] = useState(false);
  const [saved, setSaved] = useState<SecretPutStatus | null>(null);
  const [hasStatus, setHasStatus] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function onSave(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      const result = await ipc.secretPutStatus(label, secret);
      setSaved(result);
      setHasStatus(true);
      // Clear plaintext from React state immediately; never display it again.
      setSecret('');
    } catch (err) {
      setError(formatIpcError(err));
      setSaved(null);
    } finally {
      setBusy(false);
    }
  }

  async function onCheckHas() {
    setError(null);
    try {
      setHasStatus(await ipc.secretHas(label));
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function onDelete() {
    setError(null);
    try {
      await ipc.secretDelete(label);
      setSaved(null);
      setHasStatus(false);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  return (
    <Card>
      <CardHeader
        title="Secret Vault test"
        description="Verify keychain or encrypted-file storage without ever returning the secret value to the UI."
        action={<KeyRound className="h-4 w-4 text-slate-400" aria-hidden="true" />}
      />
      <CardContent className="space-y-4">
        <div className="flex items-start gap-2 rounded-lg bg-slate-50 p-3 text-xs text-slate-600 dark:bg-slate-950 dark:text-slate-400">
          <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-accent-600" aria-hidden="true" />
          <p>
            Entries are stored under the isolated <code className="font-mono">vault:</code> namespace
            (reserved prefixes like <code className="font-mono">plaid:</code> cannot be overwritten).
            Only the last 4 characters are returned after saving.
          </p>
        </div>

        <form onSubmit={(e) => void onSave(e)} className="space-y-3">
          <div>
            <label htmlFor="vault-label" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
              Entry label
            </label>
            <Input
              id="vault-label"
              value={label}
              onChange={(e) => {
                setLabel(e.target.value);
                setSaved(null);
                setHasStatus(null);
              }}
              placeholder="e.g. openai-test"
              maxLength={64}
            />
          </div>
          <div>
            <label htmlFor="vault-secret" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
              Secret value
            </label>
            <div className="relative">
              <Input
                id="vault-secret"
                type={showSecret ? 'text' : 'password'}
                value={secret}
                onChange={(e) => setSecret(e.target.value)}
                placeholder="Paste a test key…"
                autoComplete="off"
                className="pr-10"
              />
              <button
                type="button"
                onClick={() => setShowSecret((s) => !s)}
                aria-label={showSecret ? 'Hide secret input' : 'Show secret input'}
                className="absolute inset-y-0 right-2 my-auto h-7 w-7 text-slate-500 hover:text-slate-800 dark:hover:text-slate-200 cursor-pointer"
              >
                {showSecret ? <EyeOff className="h-4 w-4 mx-auto" /> : <Eye className="h-4 w-4 mx-auto" />}
              </button>
            </div>
          </div>

          {error && (
            <p role="alert" className="text-sm text-red-600 dark:text-red-400">
              {error}
            </p>
          )}

          <div className="flex flex-wrap items-center gap-2">
            <Button type="submit" disabled={busy || vaultLocked || !label.trim() || !secret}>
              Save secret
            </Button>
            <Button type="button" variant="secondary" onClick={() => void onCheckHas()} disabled={!label.trim() || vaultLocked}>
              Check exists
            </Button>
            <Button type="button" variant="destructive" onClick={() => void onDelete()} disabled={!label.trim() || vaultLocked}>
              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" /> Delete
            </Button>
          </div>
        </form>

        <div className="flex flex-wrap items-center gap-3 border-t border-slate-100 pt-4 text-xs dark:border-slate-800">
          {saved && (
            <Badge variant="success">
              <CheckCircle2 className="mr-1 h-3 w-3" aria-hidden="true" />
              Stored · last4: {saved.last4}
            </Badge>
          )}
          {hasStatus !== null && (
            <Badge variant={hasStatus ? 'accent' : 'neutral'}>
              {hasStatus ? 'Present in vault' : 'Not found in vault'}
            </Badge>
          )}
          {!saved && hasStatus === null && (
            <span className="text-slate-400">Save or check a label to see its metadata status.</span>
          )}
        </div>
      </CardContent>
    </Card>
  );
}
