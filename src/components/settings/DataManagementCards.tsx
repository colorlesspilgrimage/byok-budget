import { pickSavePath, pickBackupFile } from '../../lib/dialogs';
import { useState, type ReactNode } from 'react';
import { Download, Eye, FileJson, FlaskConical, HardDriveDownload, HardDriveUpload, ShieldCheck, Sparkles, Trash2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { isDemoBudget, type Budget, type ImportFullJsonPreview } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input } from '../ui/input';
import { Input as TextInput } from '../ui/input';

const DEFAULT_PATH_PREFIX = '';

function defaultPath(name: string): string {
  return `${DEFAULT_PATH_PREFIX}${name}`;
}

export function ExportCard({
  ipc,
  budgetId,
  onBudgetsChanged,
}: {
  ipc: IpcBridge;
  budgetId?: string | null;
  onBudgetsChanged?: (selectBudgetId?: string) => Promise<void> | void;
}) {
  const [txnPath, setTxnPath] = useState(defaultPath('transactions.csv'));
  const [allocPath, setAllocPath] = useState(defaultPath('budget-allocations.csv'));
  const [catPath, setCatPath] = useState(defaultPath('categories.csv'));
  const [jsonPath, setJsonPath] = useState(defaultPath('budget-export.json'));
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [importPath, setImportPath] = useState(defaultPath('budget-export.json'));
  const [importPreview, setImportPreview] = useState<ImportFullJsonPreview | null>(null);
  const [newBudgetName, setNewBudgetName] = useState('');

  async function browse(target: 'txn' | 'alloc' | 'cat' | 'json') {
    setError(null);
    try {
      const picked =
        target === 'txn'
          ? await pickSavePath('transactions.csv', 'csv', 'CSV file')
          : target === 'alloc'
            ? await pickSavePath('budget-allocations.csv', 'csv', 'CSV file')
            : target === 'cat'
              ? await pickSavePath('categories.csv', 'csv', 'CSV file')
              : await pickSavePath('budget-export.json', 'json', 'JSON file');
      if (picked) {
        if (target === 'txn') setTxnPath(picked);
        else if (target === 'alloc') setAllocPath(picked);
        else if (target === 'cat') setCatPath(picked);
        else setJsonPath(picked);
      }
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function runExport(kind: 'txn' | 'alloc' | 'cat' | 'json') {
    if (!budgetId) {
      setError('Select a budget to export first.');
      return;
    }
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const res =
        kind === 'txn'
          ? await ipc.exportTransactionsCsv(budgetId, txnPath)
          : kind === 'alloc'
            ? await ipc.exportBudgetAllocationsCsv(budgetId, allocPath)
            : kind === 'cat'
              ? await ipc.exportCategoriesCsv(budgetId, catPath)
              : await ipc.exportFullJson(budgetId, jsonPath);
      setMessage(`Exported ${res.rowCount} row(s) to ${res.path}`);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function previewImport() {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const p = await ipc.importFullJsonPreview(importPath);
      setImportPreview(p);
      setNewBudgetName(`${p.sourceBudgetName} (Restored)`);
    } catch (err) {
      setError(formatIpcError(err));
      setImportPreview(null);
    } finally {
      setBusy(false);
    }
  }

  async function runImport() {
    setBusy(true);
    setError(null);
    try {
      const res = await ipc.importFullJson(importPath, newBudgetName.trim() || null);
      setMessage(`Imported into new budget "${res.budgetName}" (${res.accountCount} accounts, ${res.transactionCount} transactions).`);
      setImportPreview(null);
      await onBudgetsChanged?.(res.budgetId);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <CardHeader
        title="Export & full JSON round-trip"
        description="Export CSV files or a complete JSON snapshot of the active budget. Full JSON imports into a brand-new budget without any secrets."
      />
      <CardContent className="space-y-4">
        {(error || message) && (
          <div className="space-y-2">
            {error && <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">{error}</div>}
            {message && <div role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300">{message}</div>}
          </div>
        )}

        <div className="space-y-3">
          <ExportRow label="Transactions CSV (splits on one row with Split + details)" path={txnPath} onPath={setTxnPath} onBrowse={() => void browse('txn')} onExport={() => void runExport('txn')} disabled={busy || !budgetId} buttonLabel="Export transactions" icon={<Download className="h-3.5 w-3.5" aria-hidden="true" />} />
          <ExportRow label="Budget allocations CSV" path={allocPath} onPath={setAllocPath} onBrowse={() => void browse('alloc')} onExport={() => void runExport('alloc')} disabled={busy || !budgetId} buttonLabel="Export allocations" icon={<Download className="h-3.5 w-3.5" aria-hidden="true" />} />
          <ExportRow label="Categories CSV" path={catPath} onPath={setCatPath} onBrowse={() => void browse('cat')} onExport={() => void runExport('cat')} disabled={busy || !budgetId} buttonLabel="Export categories" icon={<Download className="h-3.5 w-3.5" aria-hidden="true" />} />
          <ExportRow label="Full budget JSON (format_version 1, no secrets)" path={jsonPath} onPath={setJsonPath} onBrowse={() => void browse('json')} onExport={() => void runExport('json')} disabled={busy || !budgetId} buttonLabel="Export full JSON" icon={<FileJson className="h-3.5 w-3.5" aria-hidden="true" />} />
        </div>

        <div className="space-y-3 border-t border-slate-100 pt-4 dark:border-slate-800">
          <h3 className="text-sm font-medium text-slate-800 dark:text-slate-100">Import full JSON as a new budget</h3>
          <div className="flex flex-wrap items-center gap-2">
            <label htmlFor="json-import-path" className="sr-only">JSON export file path</label>
            <TextInput id="json-import-path" value={importPath} onChange={(e) => setImportPath(e.target.value)} placeholder="Path to exported JSON" className="min-w-0 flex-1" />
            <Button variant="secondary" size="sm" disabled={busy || !importPath.trim()} onClick={() => void previewImport()}>
              <Eye className="h-3.5 w-3.5" aria-hidden="true" /> Preview
            </Button>
          </div>
          {importPreview && (
            <div className="space-y-2 rounded-lg border border-slate-200 bg-slate-50 p-3 text-xs dark:border-slate-800 dark:bg-slate-950/50">
              <p className="font-medium text-slate-800 dark:text-slate-200">
                {importPreview.sourceBudgetName} ({importPreview.currencyCode})
              </p>
              <p className="text-slate-600 dark:text-slate-400">
                {importPreview.accountCount} accounts · {importPreview.categoryCount} categories · {importPreview.transactionCount} transactions · {importPreview.splitCount} splits · {importPreview.ruleCount} rules
              </p>
              <div className="flex flex-wrap items-center gap-2 pt-1">
                <label htmlFor="json-import-name" className="sr-only">New budget name</label>
                <Input id="json-import-name" value={newBudgetName} onChange={(e) => setNewBudgetName(e.target.value)} placeholder="New budget name" className="flex-1" />
                <Button size="sm" disabled={busy} onClick={() => void runImport()}>Import as new budget</Button>
              </div>
            </div>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

function ExportRow({
  label,
  path,
  onPath,
  onBrowse,
  onExport,
  disabled,
  buttonLabel,
  icon,
}: {
  label: string;
  path: string;
  onPath: (v: string) => void;
  onBrowse: () => void;
  onExport: () => void;
  disabled?: boolean;
  buttonLabel: string;
  icon: ReactNode;
}) {
  return (
    <div className="space-y-1.5">
      <span className="block text-xs font-medium text-slate-600 dark:text-slate-300">{label}</span>
      <div className="flex flex-wrap items-center gap-2">
        <Input value={path} onChange={(e) => onPath(e.target.value)} aria-label={`${label} path`} className="min-w-0 flex-1" />
        <Button variant="ghost" size="sm" onClick={onBrowse}>Browse…</Button>
        <Button variant="secondary" size="sm" disabled={disabled || !path.trim()} onClick={onExport}>
          {icon} {buttonLabel}
        </Button>
      </div>
    </div>
  );
}

export function BackupRestoreCard({
  ipc,
  onBudgetsChanged,
  onRefreshHealth,
}: {
  ipc: IpcBridge;
  onBudgetsChanged?: (selectBudgetId?: string) => Promise<void> | void;
  onRefreshHealth?: () => Promise<void>;
}) {
  const [createPath, setCreatePath] = useState(defaultPath('byok-budget-backup.bbkp'));
  const [createPass, setCreatePass] = useState('');
  const [showCreatePass, setShowCreatePass] = useState(false);

  const [restorePath, setRestorePath] = useState('');
  const [restorePass, setRestorePass] = useState('');
  const [showRestorePass, setShowRestorePass] = useState(false);

  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmReplace, setConfirmReplace] = useState(false);

  const passValid = createPass.length >= 12;

  async function handleCreate() {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const res = await ipc.createEncryptedBackup(createPath, createPass);
      setMessage(`Encrypted backup saved to ${res.path} (${Math.ceil(res.sizeBytes / 1024)} KiB). Store your passphrase safely — it cannot be recovered.`);
      setCreatePass('');
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleInspect() {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const info = await ipc.inspectEncryptedBackup(restorePath, restorePass);
      setConfirmReplace(false);
      // Render via state below.
      setInspection(info);
    } catch (err) {
      setError(formatIpcError(err));
      setInspection(null);
    } finally {
      setBusy(false);
    }
  }

  const [inspection, setInspection] = useState<Awaited<ReturnType<IpcBridge['inspectEncryptedBackup']>> | null>(null);

  async function handleRestore() {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const res = await ipc.restoreEncryptedBackup(restorePath, restorePass, 'replace_current_database');
      setMessage(
        `Restored ${res.restoredBudgetCount} budget(s) (${res.restoredBudgetNames.join(', ')}). Pre-restore snapshot saved to ${res.preRestoreBackupPath}.`,
      );
      setInspection(null);
      setRestorePass('');
      setConfirmReplace(false);
      await onRefreshHealth?.();
      await onBudgetsChanged?.();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <CardHeader
        title="Backup & restore"
        description="Encrypted with Argon2id and AES-256-GCM (BBKP0001). Backups include every budget and never contain keyring secrets."
        action={<ShieldCheck className="h-5 w-5 text-accent-600" aria-hidden="true" />}
      />
      <CardContent className="space-y-6">
        {error && <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">{error}</div>}
        {message && <div role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300">{message}</div>}

        <div className="space-y-3">
          <h3 className="text-sm font-medium text-slate-800 dark:text-slate-100">Create encrypted backup</h3>
          <div>
            <label htmlFor="backup-create-path" className="mb-1 block text-xs text-slate-500">Backup file path (.bbkp)</label>
            <div className="flex flex-wrap items-center gap-2">
              <Input id="backup-create-path" value={createPath} onChange={(e) => setCreatePath(e.target.value)} className="min-w-0 flex-1" />
              <Button
                variant="ghost"
                size="sm"
                onClick={() => void pickSavePath('byok-budget-backup.bbkp', 'bbkp', 'Encrypted backup').then((p) => p && setCreatePath(p))}
              >
                Browse…
              </Button>
            </div>
          </div>
          <div>
            <label htmlFor="backup-create-pass" className="mb-1 block text-xs text-slate-500">
              Passphrase (at least 12 characters — you must remember this exact passphrase to restore)
            </label>
            <div className="flex items-center gap-2">
              <Input
                id="backup-create-pass"
                type={showCreatePass ? 'text' : 'password'}
                value={createPass}
                onChange={(e) => setCreatePass(e.target.value)}
                placeholder="Minimum 12 characters"
                className="flex-1"
              />
              <Button type="button" variant="ghost" size="sm" aria-label={showCreatePass ? 'Hide passphrase' : 'Show passphrase'} onClick={() => setShowCreatePass((s) => !s)}>
                <Eye className="h-4 w-4" aria-hidden="true" />
              </Button>
            </div>
            <p className={`mt-1 text-xs ${createPass.length > 0 && !passValid ? 'text-amber-600' : 'text-slate-400'}`}>
              {passValid ? `Strong length (${createPass.length} characters)` : `${createPass.length}/12 minimum characters`}
            </p>
          </div>
          <Button disabled={busy || !passValid || !createPath.trim()} onClick={() => void handleCreate()}>
            <HardDriveDownload className="h-4 w-4" aria-hidden="true" /> Create encrypted backup
          </Button>
        </div>

        <div className="space-y-3 border-t border-slate-100 pt-4 dark:border-slate-800">
          <h3 className="text-sm font-medium text-slate-800 dark:text-slate-100">Restore from encrypted backup</h3>
          <div>
            <label htmlFor="backup-restore-path" className="mb-1 block text-xs text-slate-500">Backup file (.bbkp)</label>
            <div className="flex flex-wrap items-center gap-2">
              <Input id="backup-restore-path" value={restorePath} onChange={(e) => { setRestorePath(e.target.value); setInspection(null); }} placeholder="Path to .bbkp backup" className="min-w-0 flex-1" />
              <Button
                variant="ghost"
                size="sm"
                onClick={() => void pickBackupFile().then((p) => {
                  if (p) {
                    setRestorePath(p);
                    setInspection(null);
                  }
                })}
              >
                Browse…
              </Button>
            </div>
          </div>
          <div>
            <label htmlFor="backup-restore-pass" className="mb-1 block text-xs text-slate-500">Backup passphrase</label>
            <div className="flex items-center gap-2">
              <Input
                id="backup-restore-pass"
                type={showRestorePass ? 'text' : 'password'}
                value={restorePass}
                onChange={(e) => setRestorePass(e.target.value)}
                placeholder="Passphrase used when creating the backup"
                className="flex-1"
              />
              <Button type="button" variant="ghost" size="sm" aria-label={showRestorePass ? 'Hide restore passphrase' : 'Show restore passphrase'} onClick={() => setShowRestorePass((s) => !s)}>
                <Eye className="h-4 w-4" aria-hidden="true" />
              </Button>
            </div>
          </div>
          <Button variant="secondary" size="sm" disabled={busy || !restorePath.trim() || !restorePass} onClick={() => void handleInspect()}>
            Inspect backup
          </Button>

          {inspection && (
            <div className="space-y-3 rounded-lg border border-slate-200 bg-slate-50 p-4 text-xs dark:border-slate-800 dark:bg-slate-950/50">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                  {inspection.budgetCount} budget(s): {inspection.budgetNames.join(', ')}
                </span>
                <Badge variant="accent">Schema v{inspection.schemaVersion}</Badge>
              </div>
              <dl className="grid grid-cols-2 gap-2 sm:grid-cols-3">
                <div><dt className="text-slate-500">Accounts</dt><dd className="font-medium">{inspection.accountCount}</dd></div>
                <div><dt className="text-slate-500">Transactions</dt><dd className="font-medium">{inspection.transactionCount}</dd></div>
                <div><dt className="text-slate-500">Categories</dt><dd className="font-medium">{inspection.categoryCount}</dd></div>
                <div><dt className="text-slate-500">Earliest txn</dt><dd className="font-medium">{inspection.earliestTxnDate ?? '—'}</dd></div>
                <div><dt className="text-slate-500">Latest txn</dt><dd className="font-medium">{inspection.latestTxnDate ?? '—'}</dd></div>
                <div><dt className="text-slate-500">Created</dt><dd className="font-medium">{inspection.createdAt.slice(0, 10)}</dd></div>
              </dl>
              <div className="rounded-lg bg-amber-50 p-3 text-amber-900 dark:bg-amber-950 dark:text-amber-200">
                <p className="font-semibold">Warning: replaces the current database</p>
                <p className="mt-0.5">All current budgets on disk will be replaced by this backup. A pre-restore safety snapshot is written automatically to the backups folder before replacing.</p>
              </div>
              <label className="flex items-center gap-2 font-medium text-slate-700 dark:text-slate-200">
                <input type="checkbox" checked={confirmReplace} onChange={(e) => setConfirmReplace(e.target.checked)} />
                I understand and want to replace the current database with this backup
              </label>
              <Button variant="destructive" size="sm" disabled={busy || !confirmReplace} onClick={() => void handleRestore()}>
                <HardDriveUpload className="h-3.5 w-3.5" aria-hidden="true" /> Restore backup (replace current database)
              </Button>
            </div>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

export function DemoDataCard({
  ipc,
  activeBudget,
  onBudgetsChanged,
}: {
  ipc: IpcBridge;
  activeBudget?: Budget | null;
  onBudgetsChanged?: (selectBudgetId?: string) => Promise<void> | void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  async function loadDemo() {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const b = await ipc.createDemoBudget();
      await onBudgetsChanged?.(b.id);
      setMessage(`Loaded synthetic demo budget "${b.name}" (marked with a DEMO DATA badge in the header).`);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function removeDemos() {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const r = await ipc.removeDemoBudgets();
      await onBudgetsChanged?.();
      setMessage(r.removedCount > 0 ? `Removed ${r.removedCount} demo budget(s): ${r.removedNames.join(', ')}. Your real budgets were untouched.` : 'No demo budgets found.');
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <CardHeader
        title="Demo data (synthetic)"
        description="Generate a six-month synthetic budget with checking, savings, a linked credit card, transfers, Costco splits, and seeded overspending."
        action={
          <div className="flex items-center gap-2">
            <FlaskConical className="h-4 w-4 text-slate-400" aria-hidden="true" />
            {isDemoBudget(activeBudget) && <Badge variant="warning">DEMO DATA</Badge>}
          </div>
        }
      />
      <CardContent className="space-y-3">
        {error && <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">{error}</div>}
        {message && <div role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300">{message}</div>}
        <div className="flex flex-wrap gap-2">
          <Button variant="secondary" disabled={busy} onClick={() => void loadDemo()}>
            <Sparkles className="h-4 w-4" aria-hidden="true" /> Load demo budget
          </Button>
          <Button variant="destructive" size="md" disabled={busy} onClick={() => void removeDemos()}>
            <Trash2 className="h-4 w-4" aria-hidden="true" /> Remove demo budgets
          </Button>
        </div>
        <p className="text-xs text-slate-500 dark:text-slate-400">
          Removing demo budgets only deletes budgets created as demo data. Personal and other budgets are never touched.
        </p>
      </CardContent>
    </Card>
  );
}
