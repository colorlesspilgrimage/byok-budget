import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { ArrowDown, ArrowUp, Pencil, Play, Plus, Trash2, X } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor, parseMoneyToMinor } from '../../lib/money';
import type {
  CategoryTree,
  Rule,
  RuleActions,
  RuleCondition,
  RuleConditions,
  RuleDryRunResult,
  RuleScopeInput,
  RuleScopeKind,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

interface CondDraft {
  field: string;
  op: string;
  value: string;
  value2: string;
}

function opsForField(field: string): string[] {
  if (field === 'amount') return ['gt', 'lt', 'between', 'equals'];
  if (field === 'account_id') return ['equals', 'in'];
  return ['contains', 'equals', 'starts_with', 'regex', 'in'];
}

function toCondDrafts(c: RuleConditions): CondDraft[] {
  return c.conditions.map((cond) => ({
    field: cond.field,
    op: cond.op,
    value: cond.field === 'amount' && typeof cond.value === 'number' ? String(cond.value / 100) : String(cond.value ?? ''),
    value2: cond.value2 !== undefined && cond.value2 !== null ? String(cond.value2) : '',
  }));
}

function safeParseConditions(json: string): RuleConditions {
  try {
    const parsed = JSON.parse(json) as RuleConditions;
    if (parsed && Array.isArray(parsed.conditions)) return parsed;
  } catch {
    // ignore
  }
  return { match: 'all', conditions: [] };
}

function safeParseActions(json: string): RuleActions {
  try {
    const parsed = JSON.parse(json) as RuleActions;
    if (parsed && typeof parsed === 'object') return parsed;
  } catch {
    // ignore
  }
  return {};
}

export function RulesPage({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
}: {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const [rules, setRules] = useState<Rule[]>([]);
  const [tree, setTree] = useState<CategoryTree | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState<Rule | 'new' | null>(null);
  const [scopeKind, setScopeKind] = useState<RuleScopeKind>('all_uncategorized');
  const [dryRun, setDryRun] = useState<RuleDryRunResult | null>(null);

  const catName = useCallback(
    (id?: string | null) => {
      if (!id) return 'Uncategorized';
      return tree?.categories.find((c) => c.id === id)?.name ?? 'Unknown category';
    },
    [tree],
  );

  const refresh = useCallback(async () => {
    try {
      const [r, t] = await Promise.all([ipc.listRules(budgetId), ipc.listCategoryTree(budgetId)]);
      setRules(r);
      setTree(t);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc, budgetId]);

  useEffect(() => {
    setDryRun(null);
    void refresh();
  }, [refresh]);

  function currentScope(): RuleScopeInput {
    return { scope: scopeKind };
  }

  async function runDryRun() {
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const res = await ipc.applyRulesDryRun(budgetId, currentScope());
      setDryRun(res);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function commitApply() {
    setBusy(true);
    setError(null);
    try {
      const res = await ipc.applyRules(budgetId, currentScope(), dryRun?.dryRunHash ?? null);
      setStatus(`Applied rules to ${res.updatedCount} transaction(s) in an undoable batch.`);
      setDryRun(null);
      await refresh();
    } catch (err) {
      setError(formatIpcError(err));
      await runDryRun();
    } finally {
      setBusy(false);
    }
  }

  async function handleToggle(rule: Rule) {
    setBusy(true);
    setDryRun(null);
    try {
      await ipc.toggleRule(rule.id, rule.enabled !== 1);
      await refresh();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleDelete(rule: Rule) {
    setBusy(true);
    setDryRun(null);
    try {
      await ipc.deleteRule(rule.id);
      await refresh();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleMove(index: number, delta: -1 | 1) {
    const target = index + delta;
    if (target < 0 || target >= rules.length) return;
    const ids = rules.map((r) => r.id);
    const [moved] = ids.splice(index, 1);
    ids.splice(target, 0, moved);
    setBusy(true);
    setDryRun(null);
    try {
      const updated = await ipc.reorderRules(budgetId, ids);
      setRules(updated);
      await refresh();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  function describe(r: Rule): string {
    const c = safeParseConditions(r.conditionsJson);
    const a = safeParseActions(r.actionsJson);
    const conds = c.conditions
      .map((cond) => {
        const val = cond.field === 'amount' ? `${cond.value}` : `"${String(cond.value ?? '')}"`;
        const val2 = cond.op === 'between' ? ` and "${String(cond.value2 ?? '')}"` : '';
        return `${cond.field.replace('_', ' ')} ${cond.op} ${val}${val2}`;
      })
      .join(c.match === 'any' ? ' OR ' : ' AND ');
    const acts: string[] = [];
    if (a.category_id) acts.push(`set category ${catName(a.category_id)}`);
    if (a.payee_name) acts.push(`rename payee to "${a.payee_name}"`);
    if (a.memo !== undefined && a.memo !== null) acts.push('set memo');
    if (typeof a.mark_cleared === 'boolean') acts.push(a.mark_cleared ? 'mark cleared' : 'mark uncleared');
    return `If ${conds || '(no conditions)'} → ${acts.join(', ') || 'no actions'}`;
  }

  return (
    <div className="mx-auto max-w-5xl space-y-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">Rules</h1>
          <p className="text-sm text-slate-500 dark:text-slate-400">
            Deterministic first-match-wins rules run by priority. Precedence: explicit category → rules → merchant memory → Uncategorized.
          </p>
        </div>
        <Button onClick={() => setEditing('new')}>
          <Plus className="h-4 w-4" aria-hidden="true" /> New rule
        </Button>
      </div>

      {error && (
        <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
          {error}
        </div>
      )}
      {status && (
        <div role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300">
          {status}
        </div>
      )}

      <Card>
        <CardHeader title="Rule priority" description="Top rules win first. Use arrows to change order." />
        <CardContent>
          {rules.length === 0 ? (
            <p className="text-sm text-slate-500 dark:text-slate-400">
              No rules yet. Create one here or use “Save as rule” on any ledger transaction.
            </p>
          ) : (
            <ul className="space-y-2">
              {rules.map((r, idx) => (
                <li
                  key={r.id}
                  data-testid={`rule-row-${r.id}`}
                  className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-slate-200 px-3 py-2.5 dark:border-slate-800"
                >
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-medium text-slate-900 dark:text-slate-100">{r.name}</span>
                      <Badge variant="neutral">Priority {r.priority}</Badge>
                      <Badge variant="neutral">{r.hitCount} hits</Badge>
                      {r.enabled !== 1 && <Badge variant="warning">Disabled</Badge>}
                    </div>
                    <p className="text-xs text-slate-500 dark:text-slate-400">{describe(r)}</p>
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <label className="mr-1 flex items-center gap-1.5 text-xs text-slate-600 dark:text-slate-300">
                      <input
                        type="checkbox"
                        aria-label={`Enable ${r.name}`}
                        checked={r.enabled === 1}
                        onChange={() => void handleToggle(r)}
                      />
                      Enabled
                    </label>
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={`Move ${r.name} up`}
                      disabled={busy || idx === 0}
                      onClick={() => void handleMove(idx, -1)}
                    >
                      <ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={`Move ${r.name} down`}
                      disabled={busy || idx === rules.length - 1}
                      onClick={() => void handleMove(idx, 1)}
                    >
                      <ArrowDown className="h-3.5 w-3.5" aria-hidden="true" />
                    </Button>
                    <Button size="sm" variant="secondary" onClick={() => setEditing(r)}>
                      <Pencil className="h-3.5 w-3.5" aria-hidden="true" /> Edit
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={`Delete ${r.name}`}
                      disabled={busy}
                      onClick={() => void handleDelete(r)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-red-600" aria-hidden="true" />
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Dry run & apply rules"
          description="Preview matches before applying. Applying writes an undoable change batch with source 'rule'."
          action={
            <div className="flex flex-wrap items-center gap-2">
              <label htmlFor="rule-scope" className="sr-only">Rule scope</label>
              <Select
                id="rule-scope"
                value={scopeKind}
                onChange={(e) => {
                  setScopeKind(e.target.value as RuleScopeKind);
                  setDryRun(null);
                }}
              >
                <option value="all_uncategorized">Uncategorized transactions</option>
                <option value="all">All non-transfer transactions</option>
              </Select>
              <Button variant="secondary" size="sm" disabled={busy} onClick={() => void runDryRun()}>
                <Play className="h-3.5 w-3.5" aria-hidden="true" /> Dry run
              </Button>
            </div>
          }
        />
        <CardContent>
          {!dryRun ? (
            <p className="text-sm text-slate-500 dark:text-slate-400">
              Run a dry run to see how many existing transactions match enabled rules.
            </p>
          ) : (
            <div className="space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
                <div>
                  <span className="font-semibold">{dryRun.matchedCount}</span> transaction(s) would change
                  {dryRun.proposedChanges.length < dryRun.matchedCount && (
                    <span className="text-xs text-slate-500"> (showing first {dryRun.proposedChanges.length})</span>
                  )}
                  <span className="ml-2 font-mono text-[11px] text-slate-400">
                    hash {dryRun.dryRunHash.slice(0, 12)}…
                  </span>
                </div>
                <Button size="sm" disabled={busy || dryRun.matchedCount === 0} onClick={() => void commitApply()}>
                  Apply to {dryRun.matchedCount} transaction(s)
                </Button>
              </div>
              {dryRun.proposedChanges.length > 0 && (
                <div className="max-h-64 overflow-auto rounded-lg border border-slate-100 dark:border-slate-800">
                  <table className="w-full text-left text-xs">
                    <thead className="sticky top-0 bg-slate-50 dark:bg-slate-800">
                      <tr>
                        <th className="px-3 py-2">Date</th>
                        <th className="px-3 py-2">Payee</th>
                        <th className="px-3 py-2 text-right">Amount</th>
                        <th className="px-3 py-2">Category change</th>
                        <th className="px-3 py-2">Rule</th>
                      </tr>
                    </thead>
                    <tbody>
                      {dryRun.proposedChanges.map((c, i) => (
                        <tr key={`${c.transactionId}-${i}`} className="border-t border-slate-100 dark:border-slate-800">
                          <td className="px-3 py-1.5">{c.postedDate}</td>
                          <td className="px-3 py-1.5">{c.rawPayee}</td>
                          <td className="px-3 py-1.5 text-right font-mono">
                            {formatMoneyMinor(c.amountMinor, currencyCode, true)}
                          </td>
                          <td className="px-3 py-1.5">
                            {c.beforeCategoryName ?? 'Uncategorized'} → {c.afterCategoryName ?? catName(c.afterCategoryId)}
                            {c.afterPayeeName ? ` (payee → ${c.afterPayeeName})` : ''}
                          </td>
                          <td className="px-3 py-1.5">{c.ruleName}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}
        </CardContent>
      </Card>

      {editing !== null && (
        <RuleEditorModal
          rule={editing === 'new' ? null : editing}
          tree={tree}
          onClose={() => setEditing(null)}
          onSave={async (draft) => {
            setBusy(true);
            setError(null);
            try {
              if (editing === 'new') {
                await ipc.createRule({ ...draft, budgetId });
              } else {
                await ipc.updateRule(editing.id, {
                  name: draft.name,
                  conditions: draft.conditions,
                  actions: draft.actions,
                  enabled: draft.enabled,
                });
              }
              setEditing(null);
              setDryRun(null);
              await refresh();
            } finally {
              setBusy(false);
            }
          }}
        />
      )}
    </div>
  );
}

function RuleEditorModal({
  rule,
  tree,
  onClose,
  onSave,
}: {
  rule: Rule | null;
  tree: CategoryTree | null;
  onClose: () => void;
  onSave: (draft: {
    name: string;
    conditions: RuleConditions;
    actions: RuleActions;
    enabled: boolean;
  }) => Promise<void>;
}) {
  const initialCond: RuleConditions = rule
    ? safeParseConditions(rule.conditionsJson)
    : { match: 'all', conditions: [{ field: 'raw_payee', op: 'contains', value: '' }] };
  const initialAct = rule ? safeParseActions(rule.actionsJson) : {};
  const [name, setName] = useState(rule?.name ?? '');
  const [match, setMatch] = useState<'all' | 'any'>(initialCond.match === 'any' ? 'any' : 'all');
  const [conds, setConds] = useState<CondDraft[]>(toCondDrafts(initialCond));
  const [categoryId, setCategoryId] = useState(initialAct.category_id ?? '');
  const [payeeName, setPayeeName] = useState(initialAct.payee_name ?? '');
  const [memo, setMemo] = useState(initialAct.memo ?? '');
  const [markCleared, setMarkCleared] = useState(
    typeof initialAct.mark_cleared === 'boolean' ? String(initialAct.mark_cleared) : '',
  );
  const [enabled, setEnabled] = useState(rule ? rule.enabled === 1 : true);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const categories = (tree?.categories ?? []).filter(
    (c) => c.isArchived === 0 && c.isCreditCardPayment === 0 && c.name !== 'Uncategorized',
  );

  function updateCond(idx: number, patch: Partial<CondDraft>) {
    setConds((rows) =>
      rows.map((r, i) => {
        if (i !== idx) return r;
        const next = { ...r, ...patch };
        if (patch.field && patch.field !== r.field) {
          next.op = opsForField(patch.field)[0];
          next.value2 = '';
        }
        return next;
      }),
    );
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (conds.length === 0) {
      setError('Add at least one condition.');
      return;
    }
    const conditions: RuleCondition[] = [];
    for (const c of conds) {
      if (c.field === 'amount') {
        const m = parseMoneyToMinor(c.value);
        if (m === null) {
          setError(`Invalid amount value '${c.value}'`);
          return;
        }
        const val: string | number = c.value.trim();
        const entry: RuleCondition = { field: c.field, op: c.op, value: val };
        if (c.op === 'between') {
          if (parseMoneyToMinor(c.value2) === null) {
            setError('Between condition needs a valid second amount');
            return;
          }
          entry.value2 = c.value2.trim();
        }
        conditions.push(entry);
      } else {
        if (!c.value.trim()) {
          setError('Condition value must not be empty');
          return;
        }
        conditions.push({ field: c.field, op: c.op, value: c.value.trim() });
      }
    }

    const actions: RuleActions = {};
    if (categoryId) actions.category_id = categoryId;
    if (payeeName.trim()) actions.payee_name = payeeName.trim();
    if (memo.trim()) actions.memo = memo;
    if (markCleared !== '') actions.mark_cleared = markCleared === 'true';
    if (Object.keys(actions).length === 0) {
      setError('Choose at least one action (category, rename payee, memo, or cleared flag).');
      return;
    }
    setSaving(true);
    try {
      await onSave({
        name: name.trim(),
        conditions: { match, conditions },
        actions,
        enabled,
      });
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div role="dialog" aria-modal="true" aria-label={rule ? 'Edit rule' : 'Create rule'} className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/50 p-4">
      <form onSubmit={(e) => void submit(e)} className="animate-modal-in max-h-[92vh] w-full max-w-2xl space-y-4 overflow-y-auto rounded-2xl border border-slate-200 bg-white p-6 shadow-xl dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between">
          <h2 className="text-base font-semibold text-slate-900 dark:text-slate-100">{rule ? 'Edit rule' : 'Create rule'}</h2>
          <Button type="button" size="sm" variant="ghost" aria-label="Close rule editor" onClick={onClose}>
            <X className="h-4 w-4" aria-hidden="true" />
          </Button>
        </div>

        {error && (
          <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">{error}</div>
        )}

        <div className="grid gap-3 sm:grid-cols-2">
          <div>
            <label htmlFor="rule-name" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Rule name</label>
            <Input id="rule-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Coffee shops" className="w-full" />
          </div>
          <div className="flex items-end gap-4">
            <div className="flex-1">
              <label htmlFor="rule-match" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Match mode</label>
              <Select id="rule-match" value={match} onChange={(e) => setMatch(e.target.value as 'all' | 'any')} className="w-full">
                <option value="all">ALL conditions must match</option>
                <option value="any">ANY condition can match</option>
              </Select>
            </div>
            <label className="flex items-center gap-2 pb-2 text-xs">
              <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} /> Enabled
            </label>
          </div>
        </div>

        <div className="space-y-2">
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold uppercase tracking-wide text-slate-500">Conditions</span>
            <Button type="button" size="sm" variant="secondary" onClick={() => setConds((r) => [...r, { field: 'raw_payee', op: 'contains', value: '', value2: '' }])}>
              <Plus className="h-3.5 w-3.5" aria-hidden="true" /> Add condition
            </Button>
          </div>
          {conds.map((c, idx) => (
            <div key={idx} className="grid grid-cols-12 items-center gap-2">
              <Select aria-label={`Condition ${idx + 1} field`} value={c.field} onChange={(e) => updateCond(idx, { field: e.target.value })} className="col-span-3">
                <option value="payee">payee</option>
                <option value="raw_payee">raw payee</option>
                <option value="memo">memo</option>
                <option value="amount">amount</option>
                <option value="account_id">account</option>
              </Select>
              <Select aria-label={`Condition ${idx + 1} operator`} value={c.op} onChange={(e) => updateCond(idx, { op: e.target.value })} className="col-span-2">
                {opsForField(c.field).map((op) => <option key={op} value={op}>{op}</option>)}
              </Select>
              <Input
                aria-label={`Condition ${idx + 1} value`}
                placeholder={c.field === 'amount' ? 'e.g. 25.00' : 'value'}
                value={c.value}
                onChange={(e) => updateCond(idx, { value: e.target.value })}
                className="col-span-4"
              />
              {c.op === 'between' ? (
                <Input aria-label={`Condition ${idx + 1} value 2`} placeholder="and" value={c.value2} onChange={(e) => updateCond(idx, { value2: e.target.value })} className="col-span-2" />
              ) : (
                <span className="col-span-2" />
              )}
              <Button type="button" size="sm" variant="ghost" aria-label={`Remove condition ${idx + 1}`} disabled={conds.length <= 1} onClick={() => setConds((rows) => rows.filter((_, i) => i !== idx))} className="col-span-1">
                <X className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
            </div>
          ))}
        </div>

        <div className="space-y-3 border-t border-slate-100 pt-3 dark:border-slate-800">
          <span className="text-xs font-semibold uppercase tracking-wide text-slate-500">Actions</span>
          <div className="grid gap-3 sm:grid-cols-2">
            <div>
              <label htmlFor="action-category" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Set category</label>
              <Select id="action-category" value={categoryId} onChange={(e) => setCategoryId(e.target.value)} className="w-full">
                <option value="">— Do not change —</option>
                {categories.map((c) => (
                  <option key={c.id} value={c.id}>{c.isIncome === 1 ? `(Income) ${c.name}` : c.name}</option>
                ))}
              </Select>
            </div>
            <div>
              <label htmlFor="action-payee" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Rename payee (optional)</label>
              <Input id="action-payee" value={payeeName} onChange={(e) => setPayeeName(e.target.value)} className="w-full" />
            </div>
            <div>
              <label htmlFor="action-memo" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Set memo (optional)</label>
              <Input id="action-memo" value={memo} onChange={(e) => setMemo(e.target.value)} className="w-full" />
            </div>
            <div>
              <label htmlFor="action-cleared" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Cleared status</label>
              <Select id="action-cleared" value={markCleared} onChange={(e) => setMarkCleared(e.target.value)} className="w-full">
                <option value="">— Do not change —</option>
                <option value="true">Mark cleared</option>
                <option value="false">Mark uncleared</option>
              </Select>
            </div>
          </div>
        </div>

        <div className="flex justify-end gap-2 pt-2">
          <Button type="button" variant="secondary" onClick={onClose}>Cancel</Button>
          <Button type="submit" disabled={saving}>{rule ? 'Save changes' : 'Create rule'}</Button>
        </div>
      </form>
    </div>
  );
}
