import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { Pencil, Plus } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import {
  formatMoneyMinor,
  minorToDecimalString,
  parseMoneyToMinor,
  todayIsoDate,
} from '../../lib/money';
import {
  ACCOUNT_TYPES,
  accountTypeLabel,
  type AccountType,
  type AccountWithBalance,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { ReconcileModal } from './ReconcileModal';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

export interface AccountsViewProps {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
  onOpenAccountTransactions?: (accountId: string) => void;
  onNavigateToBudget?: () => void;
}

export function AccountsView({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
  onOpenAccountTransactions,
  onNavigateToBudget,
}: AccountsViewProps) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const [accounts, setAccounts] = useState<AccountWithBalance[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [showClosed, setShowClosed] = useState(false);
  const [showAdd, setShowAdd] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [reconcileTarget, setReconcileTarget] = useState<AccountWithBalance | null>(null);

  const [name, setName] = useState('');
  const [type, setType] = useState<AccountType>('checking');
  const [startingBalance, setStartingBalance] = useState('0');
  const [startingDate, setStartingDate] = useState(todayIsoDate());
  const [includeInBudget, setIncludeInBudget] = useState(true);
  const [formError, setFormError] = useState<string | null>(null);

  const [editName, setEditName] = useState('');
  const [editStarting, setEditStarting] = useState('0');

  const refresh = useCallback(async () => {
    try {
      const list = await ipc.listAccounts(budgetId);
      setAccounts(list);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setLoading(false);
    }
  }, [ipc, budgetId]);

  useEffect(() => {
    setLoading(true);
    void refresh();
  }, [refresh]);

  const openAddForm = () => {
    setShowAdd((v) => !v);
    setEditingId(null);
    setFormError(null);
    setError(null);
  };

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    const minor = parseMoneyToMinor(startingBalance);
    if (minor === null) {
      setFormError('Enter a valid starting balance, e.g. 1000.00 or -250.00');
      return;
    }
    if (!name.trim()) {
      setFormError('Account name is required');
      return;
    }
    try {
      await ipc.createAccount({
        budgetId,
        name: name.trim(),
        type,
        startingBalanceMinor: minor,
        startingBalanceDate: startingDate,
        includeInBudget,
      });
      setName('');
      setStartingBalance('0');
      setStartingDate(todayIsoDate());
      setType('checking');
      setIncludeInBudget(true);
      setFormError(null);
      setShowAdd(false);
      await refresh();
    } catch (err) {
      setFormError(formatIpcError(err));
    }
  };

  const startEdit = (a: AccountWithBalance) => {
    setEditingId(a.id);
    setEditName(a.name);
    setEditStarting(minorToDecimalString(a.startingBalanceMinor));
    setShowAdd(false);
    setFormError(null);
    setError(null);
  };

  const handleEditSave = async (e: FormEvent, a: AccountWithBalance) => {
    e.preventDefault();
    const minor = parseMoneyToMinor(editStarting);
    if (minor === null || !editName.trim()) {
      setFormError('Enter a valid name and starting balance');
      return;
    }
    try {
      await ipc.updateAccount(a.id, {
        name: editName.trim(),
        startingBalanceMinor: minor,
      });
      setEditingId(null);
      setFormError(null);
      await refresh();
    } catch (err) {
      setFormError(formatIpcError(err));
    }
  };

  const handleToggleClosed = async (a: AccountWithBalance) => {
    try {
      await ipc.setAccountClosed(a.id, a.isClosed !== 1);
      await refresh();
    } catch (err) {
      setError(formatIpcError(err));
    }
  };

  const handleDelete = async (a: AccountWithBalance) => {
    try {
      await ipc.deleteAccount(a.id);
      setConfirmDeleteId(null);
      await refresh();
    } catch (err) {
      setConfirmDeleteId(null);
      setError(formatIpcError(err));
    }
  };

  const visible = accounts.filter((a) => showClosed || a.isClosed !== 1);
  const onBudget = visible.filter((a) => a.includeInBudget === 1);
  const offBudget = visible.filter((a) => a.includeInBudget !== 1);

  const renderAccount = (a: AccountWithBalance) => (
    <div
      key={a.id}
      data-account-id={a.id}
      className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900"
    >
      <div className="min-w-48">
        <div className="flex items-center gap-2">
          <h3 className="text-sm font-semibold text-slate-900 dark:text-slate-100">{a.name}</h3>
          {a.isClosed === 1 && <Badge variant="warning">Closed</Badge>}
          <Badge variant={a.includeInBudget === 1 ? 'accent' : 'neutral'}>
            {a.includeInBudget === 1 ? 'On budget' : 'Off budget'}
          </Badge>
        </div>
        <p className="mt-0.5 text-xs text-slate-500 dark:text-slate-400">
          <span>{accountTypeLabel(a.type)}</span> · Starting balance{' '}
          {formatMoneyMinor(a.startingBalanceMinor, currencyCode)}
        </p>
      </div>

      <div className="flex flex-wrap items-center gap-4">
        <div className="text-right">
          <p className="text-xs text-slate-500 dark:text-slate-400">Balance</p>
          <p className="text-base font-semibold text-slate-900 dark:text-slate-100">
            {formatMoneyMinor(a.balanceMinor, currencyCode)}
          </p>
        </div>
        <div className="flex flex-wrap gap-1.5">
          <Button size="sm" variant="secondary" onClick={() => onOpenAccountTransactions?.(a.id)}>
            Transactions
          </Button>
          <Button size="sm" variant="secondary" onClick={() => setReconcileTarget(a)}>
            Reconcile
          </Button>
          <Button size="sm" variant="ghost" onClick={() => void handleToggleClosed(a)}>
            {a.isClosed === 1 ? 'Reopen' : 'Close'}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => startEdit(a)}>
            <Pencil className="h-3.5 w-3.5" aria-hidden="true" />
            Edit
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setConfirmDeleteId(a.id)}>
            Delete
          </Button>
        </div>
      </div>

      {editingId === a.id && (
        <form
          onSubmit={(e) => void handleEditSave(e, a)}
          className="w-full space-y-3 border-t border-slate-100 pt-3 dark:border-slate-800"
        >
          {formError && (
            <div
              role="alert"
              className="rounded-lg bg-red-50 p-2 text-xs text-red-700 dark:bg-red-950 dark:text-red-300"
            >
              {formError}
            </div>
          )}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
              Name
              <Input
                className="mt-1"
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
                required
              />
            </label>
            <label className="block text-xs font-medium text-slate-600 dark:text-slate-300">
              Starting balance
              <Input
                className="mt-1"
                value={editStarting}
                onChange={(e) => setEditStarting(e.target.value)}
                required
              />
            </label>
          </div>
          <div className="flex gap-2">
            <Button type="submit" size="sm">
              Save changes
            </Button>
            <Button type="button" size="sm" variant="secondary" onClick={() => setEditingId(null)}>
              Cancel
            </Button>
          </div>
        </form>
      )}

      {confirmDeleteId === a.id && (
        <div className="flex w-full flex-wrap items-center gap-3 rounded-lg bg-red-50 p-3 text-sm text-red-800 dark:bg-red-950 dark:text-red-200">
          <span>
            Delete {a.name} and its transactions? (Cannot be undone if reconciled rows exist.)
          </span>
          <Button size="sm" variant="destructive" onClick={() => void handleDelete(a)}>
            Confirm delete
          </Button>
          <Button size="sm" variant="secondary" onClick={() => setConfirmDeleteId(null)}>
            Cancel
          </Button>
        </div>
      )}
    </div>
  );

  return (
    <div className="space-y-6">
      <Card>
        <CardHeader
          title="Accounts"
          description="On-budget cash and credit accounts plus off-budget tracking accounts."
          action={
            <div className="flex flex-wrap items-center gap-2">
              <label className="flex items-center gap-1.5 text-xs text-slate-600 dark:text-slate-300">
                <input
                  type="checkbox"
                  checked={showClosed}
                  onChange={(e) => setShowClosed(e.target.checked)}
                />
                Show closed accounts
              </label>
              {onNavigateToBudget && (
                <Button size="sm" variant="ghost" onClick={onNavigateToBudget}>
                  View budget
                </Button>
              )}
              <Button size="sm" onClick={openAddForm}>
                <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                + Add account
              </Button>
            </div>
          }
        />
        <CardContent className="space-y-6">
          {error && (
            <div
              role="alert"
              className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
            >
              {error}
            </div>
          )}

          {showAdd && (
            <form
              onSubmit={(e) => void handleCreate(e)}
              className="space-y-4 rounded-xl border border-accent-200 bg-accent-50/40 p-4 dark:border-accent-900 dark:bg-accent-950/20"
            >
              <h3 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                New account
              </h3>
              {formError && (
                <div
                  role="alert"
                  className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
                >
                  {formError}
                </div>
              )}
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
                  Name
                  <Input
                    className="mt-1"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder="e.g. Main Checking"
                    required
                  />
                </label>
                <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
                  Type
                  <Select
                    className="mt-1 w-full"
                    value={type}
                    onChange={(e) => {
                      const next = e.target.value as AccountType;
                      setType(next);
                      setIncludeInBudget(next !== 'loan');
                    }}
                  >
                    {ACCOUNT_TYPES.map((t) => (
                      <option key={t} value={t}>
                        {accountTypeLabel(t)}
                      </option>
                    ))}
                  </Select>
                </label>
                <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
                  Starting balance
                  <Input
                    className="mt-1"
                    value={startingBalance}
                    onChange={(e) => setStartingBalance(e.target.value)}
                    placeholder="0.00"
                    required
                  />
                </label>
                <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
                  Starting date
                  <Input
                    type="date"
                    className="mt-1"
                    value={startingDate}
                    onChange={(e) => setStartingDate(e.target.value)}
                    required
                  />
                </label>
              </div>
              <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-300">
                <input
                  type="checkbox"
                  aria-label="Include in budget"
                  checked={includeInBudget}
                  onChange={(e) => setIncludeInBudget(e.target.checked)}
                />
                Include in budget
              </label>
              <div className="flex gap-2">
                <Button type="submit" size="sm">
                  Create account
                </Button>
                <Button type="button" size="sm" variant="secondary" onClick={() => setShowAdd(false)}>
                  Cancel
                </Button>
              </div>
            </form>
          )}

          {loading ? (
            <p className="text-sm text-slate-500 dark:text-slate-400">Loading accounts…</p>
          ) : (
            <>
              <section className="space-y-3">
                <div className="flex items-center justify-between">
                  <h3 className="text-sm font-semibold text-slate-800 dark:text-slate-200">
                    On-budget accounts
                  </h3>
                  <span className="text-xs text-slate-500 dark:text-slate-400">
                    {onBudget.length} account{onBudget.length === 1 ? '' : 's'}
                  </span>
                </div>
                {onBudget.length === 0 ? (
                  <p className="text-sm text-slate-500 dark:text-slate-400">
                    No on-budget accounts yet.
                  </p>
                ) : (
                  onBudget.map(renderAccount)
                )}
              </section>

              <section className="space-y-3">
                <div className="flex items-center justify-between">
                  <h3 className="text-sm font-semibold text-slate-800 dark:text-slate-200">
                    Off-budget accounts
                  </h3>
                  <span className="text-xs text-slate-500 dark:text-slate-400">
                    {offBudget.length} account{offBudget.length === 1 ? '' : 's'}
                  </span>
                </div>
                {offBudget.length === 0 ? (
                  <p className="text-sm text-slate-500 dark:text-slate-400">
                    No off-budget tracking accounts.
                  </p>
                ) : (
                  offBudget.map(renderAccount)
                )}
              </section>
            </>
          )}
        </CardContent>
      </Card>

      {reconcileTarget && (
        <ReconcileModal
          ipc={ipc}
          account={reconcileTarget}
          currencyCode={currencyCode}
          onClose={() => setReconcileTarget(null)}
          onCompleted={refresh}
        />
      )}
    </div>
  );
}
