import { pickCsvFile } from '../../lib/dialogs';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { ArrowLeft, ArrowRight, CheckCircle2, FileSpreadsheet, Upload } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type {
  AccountWithBalance,
  CommitCsvImportResult,
  CsvMapping,
  CsvPreset,
  CsvPreview,
  ImportBatch,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { notifyChanged } from '../../lib/actions';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

const DATE_FORMATS = ['auto', 'YYYY-MM-DD', 'MM/DD/YYYY', 'DD/MM/YYYY', 'MMM D, YYYY'];

export function ImportWizard({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
  onDataChanged,
}: {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
  onDataChanged?: () => void | Promise<void>;
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const [accounts, setAccounts] = useState<AccountWithBalance[]>([]);
  const [presets, setPresets] = useState<CsvPreset[]>([]);
  const [batches, setBatches] = useState<ImportBatch[]>([]);
  const [step, setStep] = useState<1 | 2 | 3 | 4>(1);
  const [accountId, setAccountId] = useState('');
  const [presetId, setPresetId] = useState('generic');
  const [mapping, setMapping] = useState<CsvMapping>({ presetId: 'generic', dateFormat: 'auto', signConvention: 'positive_is_inflow' });
  const [csvText, setCsvText] = useState<string | null>(null);
  const [filePath, setFilePath] = useState<string | null>(null);
  const [pasteBuffer, setPasteBuffer] = useState('');
  const [preview, setPreview] = useState<CsvPreview | null>(null);
  const [importPossible, setImportPossible] = useState(false);
  const [applyRules, setApplyRules] = useState(true);
  const [label, setLabel] = useState('');
  const [commitResult, setCommitResult] = useState<CommitCsvImportResult | null>(null);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refreshBatches = useCallback(async () => {
    try {
      setBatches(await ipc.listImportBatches(budgetId));
    } catch {
      // Non-fatal for mock/partial bridges.
    }
  }, [ipc, budgetId]);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const [accts, p] = await Promise.all([ipc.listAccounts(budgetId), ipc.csvPresets()]);
        if (!active) return;
        const open = accts.filter((a) => a.isClosed !== 1);
        setAccounts(open);
        setAccountId((cur) => (cur && open.some((a) => a.id === cur) ? cur : (open.find((a) => a.type === 'checking') ?? open[0])?.id ?? ''));
        setPresets(p);
        setBatches(await ipc.listImportBatches(budgetId));
      } catch (err) {
        if (active) setError(formatIpcError(err));
      }
    })();
    return () => {
      active = false;
    };
  }, [ipc, budgetId]);

  async function runPreview(m: CsvMapping, text = csvText, path = filePath) {
    if (!accountId) {
      setError('Select a target account first.');
      return null;
    }
    if (!text && !path) {
      setError('Choose a CSV file or paste CSV content first.');
      return null;
    }
    setBusy(true);
    setError(null);
    try {
      const p = text
        ? await ipc.previewCsvText(text, accountId, m)
        : await ipc.previewCsvFile(path as string, accountId, m);
      setPreview(p);
      setMapping(p.mapping);
      return p;
    } catch (err) {
      setError(formatIpcError(err));
      setPreview(null);
      return null;
    } finally {
      setBusy(false);
    }
  }

  async function handlePickFile() {
    setError(null);
    try {
      const path = await pickCsvFile();
      if (!path) {
        setStatusMsg('No file selected (native picker unavailable in browser preview — paste CSV text below).');
        return;
      }
      setFilePath(path);
      setCsvText(null);
      setLabel(path.split('/').pop() ?? path);
      const p = await runPreview({ ...mapping, presetId }, null, path);
      if (p) setStep(2);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function handleUsePastedText() {
    const text = pasteBuffer.trim() ? pasteBuffer : null;
    if (!text) {
      setError('Paste CSV content into the text area or choose a file.');
      return;
    }
    setCsvText(text);
    setFilePath(null);
    if (!label.trim()) setLabel('Pasted CSV');
    const p = await runPreview({ ...mapping, presetId }, text, null);
    if (p) setStep(2);
  }

  function updateMappingField<K extends keyof CsvMapping>(key: K, value: CsvMapping[K]) {
    setMapping((m) => ({ ...m, [key]: value }));
  }

  const splitMode = Boolean(mapping.debit || mapping.credit) && !mapping.amount;

  async function handleCommit() {
    setBusy(true);
    setError(null);
    try {
      const res = await ipc.commitCsvImport({
        accountId,
        path: csvText ? null : filePath,
        text: csvText,
        mapping,
        importPossibleDuplicates: importPossible,
        applyRules,
        label: label.trim() || undefined,
      });
      setCommitResult(res);
      setStep(4);
      await refreshBatches();
      await notifyChanged(ipc, ['transactions', 'accounts', 'categories', 'goals', 'budgetMonth'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRollback(batchId: string) {
    setBusy(true);
    setError(null);
    setStatusMsg(null);
    try {
      const r = await ipc.rollbackImportBatch(batchId);
      setStatusMsg(
        `Rolled back batch: deleted ${r.deletedCount} transaction(s)` +
          (r.skippedCount > 0 ? `, skipped ${r.skippedCount} (reconciled or edited).` : '.'),
      );
      await refreshBatches();
      await notifyChanged(ipc, ['transactions', 'accounts', 'categories', 'goals', 'budgetMonth'], onDataChanged);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  const kindBadge = useMemo(() => {
    const styles: Record<string, { label: string; variant: 'success' | 'neutral' | 'warning' }> = {
      new: { label: 'New', variant: 'success' },
      exact: { label: 'Duplicate (skip)', variant: 'neutral' },
      possible: { label: 'Possible dup', variant: 'warning' },
      error: { label: 'Error', variant: 'neutral' },
    };
    return styles;
  }, []);

  return (
    <div className="mx-auto max-w-5xl space-y-6">
      <div>
        <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">Import CSV</h1>
        <p className="text-sm text-slate-500 dark:text-slate-400">
          Four steps: pick an account &amp; file, map columns and signs, review duplicates, and commit safely.
        </p>
      </div>

      <ol aria-label="Import steps" className="grid grid-cols-2 gap-2 sm:grid-cols-4">
        {[
          [1, 'Source & account'],
          [2, 'Map & preview'],
          [3, 'Duplicates & commit'],
          [4, 'Result'],
        ].map(([n, title]) => (
          <li
            key={n}
            aria-current={step === n ? 'step' : undefined}
            className={`rounded-lg border px-3 py-2 text-xs font-medium ${
              step === n
                ? 'border-accent-600 bg-accent-50 text-accent-900 dark:border-accent-500 dark:bg-accent-950 dark:text-accent-200'
                : 'border-slate-200 bg-white text-slate-500 dark:border-slate-800 dark:bg-slate-900 dark:text-slate-400'
            }`}
          >
            Step {n} · {title}
          </li>
        ))}
      </ol>

      {error && (
        <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
          {error}
        </div>
      )}
      {statusMsg && (
        <div role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300">
          {statusMsg}
        </div>
      )}

      {step === 1 && (
        <Card>
          <CardHeader title="1. Choose target account and CSV source" description="Amounts are converted to each account's balance impact before importing." />
          <CardContent className="space-y-4">
            <div className="grid gap-4 sm:grid-cols-2">
              <div>
                <label htmlFor="import-account" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Target account
                </label>
                <Select id="import-account" value={accountId} onChange={(e) => setAccountId(e.target.value)} className="w-full">
                  {accounts.length === 0 && <option value="">No accounts in budget</option>}
                  {accounts.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name} ({a.type.replace('_', ' ')})
                    </option>
                  ))}
                </Select>
              </div>
              <div>
                <label htmlFor="import-preset" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Bank preset
                </label>
                <Select
                  id="import-preset"
                  value={presetId}
                  onChange={(e) => {
                    const id = e.target.value;
                    setPresetId(id);
                    const p = presets.find((x) => x.id === id);
                    setMapping(p ? { ...p.mapping } : { presetId: id });
                  }}
                  className="w-full"
                >
                  {(presets.length > 0 ? presets : [{ id: 'generic', name: 'Generic CSV', description: '', mapping: {} }]).map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </Select>
                <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                  {presets.find((p) => p.id === presetId)?.description}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-3">
              <Button onClick={() => void handlePickFile()} disabled={busy || !accountId}>
                <FileSpreadsheet className="h-4 w-4" aria-hidden="true" /> Choose CSV file…
              </Button>
              {filePath && <span className="text-xs text-slate-500">{filePath}</span>}
            </div>

            <div className="space-y-2 border-t border-slate-100 pt-4 dark:border-slate-800">
              <label htmlFor="csv-paste" className="block text-xs font-medium text-slate-600 dark:text-slate-300">
                Or paste CSV text (UTF-8)
              </label>
              <textarea
                id="csv-paste"
                aria-label="Paste CSV text"
                rows={7}
                value={pasteBuffer}
                onChange={(e) => setPasteBuffer(e.target.value)}
                placeholder={'Transaction Date,Description,Amount\n2025-06-01,Coffee Shop,-4.50'}
                className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
              />
              <div className="flex justify-end">
                <Button variant="secondary" onClick={() => void handleUsePastedText()} disabled={busy || !accountId}>
                  Preview pasted CSV <ArrowRight className="h-4 w-4" aria-hidden="true" />
                </Button>
              </div>
            </div>
          </CardContent>
        </Card>
      )}

      {step === 2 && preview && (
        <Card>
          <CardHeader
            title="2. Column mapping & balance impact preview"
            description={`Detected ${preview.encoding}, delimiter "${preview.delimiter === '\t' ? '\\t' : preview.delimiter}", date format ${preview.dateFormat}.`}
            action={
              <Button variant="secondary" size="sm" onClick={() => void runPreview(mapping)}>
                Re-run preview
              </Button>
            }
          />
          <CardContent className="space-y-4">
            <div className="grid gap-3 sm:grid-cols-3">
              <MapSelect label="Date column" id="map-date" headers={preview.headers} value={mapping.date ?? ''} onChange={(v) => updateMappingField('date', v || null)} />
              <MapSelect label="Payee / description column" id="map-payee" headers={preview.headers} value={mapping.payee ?? ''} optional onChange={(v) => updateMappingField('payee', v || null)} />
              <MapSelect label="Memo column" id="map-memo" headers={preview.headers} value={mapping.memo ?? ''} optional onChange={(v) => updateMappingField('memo', v || null)} />
            </div>

            <div className="flex items-center gap-3 text-xs">
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={splitMode}
                  onChange={(e) => {
                    if (e.target.checked) {
                      updateMappingField('amount', null);
                      setMapping((m) => ({ ...m, amount: null, debit: m.debit ?? null, credit: m.credit ?? null }));
                    } else {
                      setMapping((m) => ({ ...m, debit: null, credit: null, amount: m.amount ?? null }));
                    }
                  }}
                />
                Separate Debit and Credit columns
              </label>
            </div>

            <div className="grid gap-3 sm:grid-cols-3">
              {splitMode ? (
                <>
                  <MapSelect label="Debit (money out)" id="map-debit" headers={preview.headers} value={mapping.debit ?? ''} onChange={(v) => updateMappingField('debit', v || null)} />
                  <MapSelect label="Credit (money in)" id="map-credit" headers={preview.headers} value={mapping.credit ?? ''} onChange={(v) => updateMappingField('credit', v || null)} />
                </>
              ) : (
                <MapSelect label="Amount column" id="map-amount" headers={preview.headers} value={mapping.amount ?? ''} onChange={(v) => updateMappingField('amount', v || null)} />
              )}
              <div>
                <label htmlFor="map-date-format" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Date format</label>
                <Select id="map-date-format" value={mapping.dateFormat ?? 'auto'} onChange={(e) => updateMappingField('dateFormat', e.target.value)} className="w-full">
                  {DATE_FORMATS.map((f) => <option key={f} value={f}>{f}</option>)}
                </Select>
              </div>
              <div>
                <label htmlFor="map-sign" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Sign convention</label>
                <Select
                  id="map-sign"
                  value={mapping.signConvention ?? 'positive_is_inflow'}
                  onChange={(e) => updateMappingField('signConvention', e.target.value)}
                  className="w-full"
                >
                  <option value="positive_is_inflow">Positive = inflow (+ balance)</option>
                  <option value="positive_is_outflow">Positive = outflow (credit card charges)</option>
                </Select>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              <StatPill label="New rows" value={preview.newCount} />
              <StatPill label="Exact duplicates" value={preview.exactCount} />
              <StatPill label="Possible duplicates" value={preview.possibleCount} />
              <StatPill label="Rows with errors" value={preview.errorCount} />
            </div>

            <div className="max-h-72 overflow-auto rounded-lg border border-slate-200 dark:border-slate-800">
              <table className="w-full text-left text-xs">
                <thead className="sticky top-0 bg-slate-50 text-slate-600 dark:bg-slate-800 dark:text-slate-300">
                  <tr>
                    <th className="px-3 py-2">Row</th>
                    <th className="px-3 py-2">Date</th>
                    <th className="px-3 py-2">Payee</th>
                    <th className="px-3 py-2">Memo</th>
                    <th className="px-3 py-2 text-right">Balance impact</th>
                    <th className="px-3 py-2">Status</th>
                  </tr>
                </thead>
                <tbody>
                  {preview.rows.slice(0, 100).map((r) => {
                    const kb = kindBadge[r.kind] ?? kindBadge.new;
                    return (
                      <tr key={r.rowIndex} className="border-t border-slate-100 dark:border-slate-800">
                        <td className="px-3 py-1.5">{r.rowIndex + 1}</td>
                        <td className="px-3 py-1.5">{r.date ?? '—'}</td>
                        <td className="px-3 py-1.5">{r.payee || '—'}</td>
                        <td className="px-3 py-1.5">{r.memo || '—'}</td>
                        <td className="px-3 py-1.5 text-right font-mono">
                          {r.balanceImpactMinor !== null ? formatMoneyMinor(r.balanceImpactMinor, currencyCode, true) : '—'}
                        </td>
                        <td className="px-3 py-1.5" title={r.message ?? undefined}>
                          <Badge variant={r.kind === 'error' ? 'warning' : kb.variant}>{r.kind === 'error' ? r.message ?? 'Error' : kb.label}</Badge>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>

            <div className="flex justify-between">
              <Button variant="secondary" onClick={() => setStep(1)}>
                <ArrowLeft className="h-4 w-4" aria-hidden="true" /> Back
              </Button>
              <Button onClick={() => setStep(3)} disabled={preview.newCount + preview.possibleCount === 0}>
                Next: Duplicates &amp; commit <ArrowRight className="h-4 w-4" aria-hidden="true" />
              </Button>
            </div>
          </CardContent>
        </Card>
      )}

      {step === 3 && preview && (
        <Card>
          <CardHeader title="3. Confirm duplicate handling and import options" />
          <CardContent className="space-y-4">
            <p className="text-sm text-slate-600 dark:text-slate-300">
              {preview.newCount} new transaction(s) ready to import. Exact duplicates (same date, amount, and normalized payee)
              are always skipped.
            </p>
            <label className="flex items-start gap-2 text-sm">
              <input type="checkbox" checked={importPossible} onChange={(e) => setImportPossible(e.target.checked)} className="mt-1" />
              <span>
                Import {preview.possibleCount} possible duplicate(s) anyway (matches within ±3 days with similar payee).
                Leave unchecked to skip them.
              </span>
            </label>
            <label className="flex items-start gap-2 text-sm">
              <input type="checkbox" checked={applyRules} onChange={(e) => setApplyRules(e.target.checked)} className="mt-1" />
              <span>Apply categorization rules and merchant memory to imported transactions</span>
            </label>
            <div>
              <label htmlFor="import-label" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Import batch label</label>
              <Input id="import-label" value={label} onChange={(e) => setLabel(e.target.value)} placeholder="e.g. Chase Checking June 2025" className="w-full" />
            </div>
            <div className="flex justify-between">
              <Button variant="secondary" onClick={() => setStep(2)}>
                <ArrowLeft className="h-4 w-4" aria-hidden="true" /> Back
              </Button>
              <Button onClick={() => void handleCommit()} disabled={busy}>
                <Upload className="h-4 w-4" aria-hidden="true" /> Commit import
              </Button>
            </div>
          </CardContent>
        </Card>
      )}

      {step === 4 && commitResult && (
        <Card>
          <CardHeader title="4. Import complete" description="The import was recorded as a single undoable change batch." />
          <CardContent className="space-y-4">
            <div className="flex items-center gap-2 text-emerald-700 dark:text-emerald-300">
              <CheckCircle2 className="h-5 w-5" aria-hidden="true" />
              <span className="font-medium">Imported {commitResult.importedCount} transaction(s)</span>
            </div>
            <ul className="space-y-1 text-sm text-slate-600 dark:text-slate-300">
              <li>Skipped exact duplicates: {commitResult.skippedExactCount}</li>
              <li>Skipped possible duplicates: {commitResult.skippedPossibleCount}</li>
              <li>Rows with errors (not imported): {commitResult.errorRowCount}</li>
              <li>Batch ID: <code className="font-mono text-xs">{commitResult.batchId}</code></li>
            </ul>
            <div className="flex flex-wrap gap-2">
              <Button variant="secondary" onClick={() => {
                setStep(1);
                setPreview(null);
                setCommitResult(null);
                setCsvText(null);
                setFilePath(null);
                setPasteBuffer('');
              }}>
                Import another CSV
              </Button>
            </div>
          </CardContent>
        </Card>
      )}

      <Card>
        <CardHeader title="Import history" description="Roll back an import batch; reconciled or user-edited rows are protected and skipped with reasons." />
        <CardContent>
          {batches.length === 0 ? (
            <p className="text-sm text-slate-500 dark:text-slate-400">No CSV imports into this budget yet.</p>
          ) : (
            <div className="space-y-2">
              {batches.map((b) => (
                <div key={b.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-slate-100 px-3 py-2 text-xs dark:border-slate-800">
                  <div>
                    <span className="font-medium text-slate-800 dark:text-slate-100">{b.label || b.id}</span>
                    <span className="ml-2 text-slate-500">imported {b.importedCount}, skipped {b.skippedDuplicateCount}</span>
                    {b.status === 'rolled_back' && (
                      <Badge variant="neutral" className="ml-2">Rolled back</Badge>
                    )}
                  </div>
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy || b.status === 'rolled_back'}
                    onClick={() => void handleRollback(b.id)}
                  >
                    Roll back
                  </Button>
                </div>
              ))}
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}

function MapSelect({
  label,
  id,
  headers,
  value,
  optional = false,
  onChange,
}: {
  label: string;
  id: string;
  headers: string[];
  value: string;
  optional?: boolean;
  onChange: (value: string) => void;
}) {
  return (
    <div>
      <label htmlFor={id} className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">{label}</label>
      <Select id={id} value={value} onChange={(e) => onChange(e.target.value)} className="w-full">
        <option value="">{optional ? '— None —' : '— Auto-detect —'}</option>
        {headers.map((h, i) => (
          <option key={`${h}-${i}`} value={h}>{h}</option>
        ))}
      </Select>
    </div>
  );
}

function StatPill({ label, value }: { label: string; value: number }) {
  return (
    <div className="rounded-lg bg-slate-100 px-3 py-2 dark:bg-slate-800">
      <div className="text-[11px] text-slate-500 dark:text-slate-400">{label}</div>
      <div className="text-lg font-semibold text-slate-900 dark:text-slate-100">{value}</div>
    </div>
  );
}

