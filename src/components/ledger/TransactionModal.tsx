import { useEffect, useState } from 'react';
import { Trash2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type { AccountWithBalance, CategoryTree, TransactionView } from '../../types';
import { Button } from '../ui/button';
import { Input, Select } from '../ui/input';
import { GroupedCategoryOptions, SplitRowsEditor } from './TransactionFormSections';
import { useTransactionForm } from './useTransactionForm';

export interface TransactionModalProps {
  ipc: IpcBridge;
  budgetId: string;
  accounts: AccountWithBalance[];
  currencyCode: string;
  existing?: TransactionView | null;
  defaultAccountId?: string | null;
  onClose: () => void;
  onSaved: () => void | Promise<void>;
}

export function TransactionModal(props: TransactionModalProps) {
  const { ipc, budgetId, onClose } = props;
  const [tree, setTree] = useState<CategoryTree | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const t = await ipc.listCategoryTree(budgetId);
        if (active) setTree(t);
      } catch (err) {
        if (active) setLoadError(formatIpcError(err));
      }
    })();
    return () => {
      active = false;
    };
  }, [ipc, budgetId]);

  return (
    <div className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/50 p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-label={props.existing ? 'Edit transaction' : 'New transaction'}
        className="animate-modal-in max-h-[92vh] w-full max-w-2xl overflow-y-auto rounded-2xl border border-slate-200 bg-white p-6 shadow-xl dark:border-slate-800 dark:bg-slate-900"
      >
        {loadError ? (
          <div className="space-y-4">
            <div
              role="alert"
              className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
            >
              {loadError}
            </div>
            <Button variant="secondary" onClick={onClose}>
              Close
            </Button>
          </div>
        ) : !tree ? (
          <p className="text-sm text-slate-500 dark:text-slate-400">Loading categories…</p>
        ) : (
          <TransactionForm {...props} tree={tree} />
        )}
      </div>
    </div>
  );
}

function TransactionForm({
  ipc,
  budgetId,
  accounts,
  existing,
  defaultAccountId,
  onClose,
  onSaved,
  tree,
}: TransactionModalProps & { tree: CategoryTree }) {
  const form = useTransactionForm({
    ipc,
    budgetId,
    accounts,
    existing,
    defaultAccountId,
    tree,
    onClose,
    onSaved,
  });
  const {
    isTransfer,
    isReconciled,
    accountId,
    date,
    setDate,
    kind,
    amount,
    setAmount,
    payee,
    setPayee,
    memo,
    setMemo,
    categoryId,
    setCategoryId,
    cleared,
    setCleared,
    isSplit,
    splitRows,
    canHaveIncome,
    categoryOptions,
    splitCategoryOptions,
    totalMinor,
    finiteSplitSum,
    error,
    busy,
    automationNotice,
  } = form;

  return (
    <form onSubmit={(e) => void form.handleSubmit(e)} className="space-y-4">
      <div className="flex items-start justify-between gap-4">
        <h2 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
          {existing ? 'Edit transaction' : 'New transaction'}
        </h2>
        <Button type="button" size="sm" variant="ghost" onClick={onClose} aria-label="Close modal">
          ✕
        </Button>
      </div>

      {error && (
        <div
          role="alert"
          className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
        >
          {error}
        </div>
      )}

      {isReconciled && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-amber-50 p-3 text-sm text-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
          <span>
            This transaction is reconciled. Amount, date, and splits are locked until you
            unreconcile it.
          </span>
          <Button
            type="button"
            size="sm"
            variant="secondary"
            disabled={busy}
            onClick={() => void form.handleUnreconcile()}
          >
            Unreconcile
          </Button>
        </div>
      )}

      {isTransfer && (
        <p className="rounded-lg bg-slate-100 p-2.5 text-xs text-slate-600 dark:bg-slate-800 dark:text-slate-300">
          Transfer leg
          {existing?.transferAccountName ? ` with ${existing.transferAccountName}` : ''}. Amount,
          date, and memo edits sync to the other leg; splits and categories are managed by the
          transfer.
        </p>
      )}

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
          Account
          <Select
            className="mt-1 w-full"
            value={accountId}
            disabled={Boolean(existing)}
            onChange={(e) => form.handleAccountChange(e.target.value)}
          >
            {accounts.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
          </Select>
        </label>

        <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
          Date
          <Input
            type="date"
            className="mt-1"
            value={date}
            disabled={isReconciled}
            onChange={(e) => setDate(e.target.value)}
            required
          />
        </label>
      </div>

      {!isTransfer && (
        <div className="flex items-center gap-2" role="group" aria-label="Transaction type">
          <Button
            type="button"
            size="sm"
            variant={kind === 'expense' ? 'primary' : 'secondary'}
            aria-pressed={kind === 'expense'}
            disabled={isReconciled}
            onClick={() => form.switchKind('expense')}
          >
            Expense
          </Button>
          {canHaveIncome && (
            <Button
              type="button"
              size="sm"
              variant={kind === 'income' ? 'primary' : 'secondary'}
              aria-pressed={kind === 'income'}
              disabled={isReconciled}
              onClick={() => form.switchKind('income')}
            >
              Income
            </Button>
          )}
        </div>
      )}

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div>
          <label
            htmlFor="txn-amount-input"
            className="block text-xs font-medium text-slate-700 dark:text-slate-300"
          >
            Amount
          </label>
          <Input
            id="txn-amount-input"
            className="mt-1"
            inputMode="decimal"
            placeholder="0.00"
            value={amount}
            disabled={isReconciled}
            onChange={(e) => setAmount(e.target.value)}
            required
          />
          <span className="mt-1 block text-[11px] text-slate-500 dark:text-slate-400">
            Enter positive magnitude ({kind === 'expense' ? 'stored as negative' : 'stored as positive'}).
          </span>
        </div>

        <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
          Payee
          <Input
            className="mt-1"
            value={payee}
            onChange={(e) => setPayee(e.target.value)}
            placeholder="Payee or source"
          />
        </label>
      </div>

      {!isTransfer && (
        <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
          Category
          <Select
            className="mt-1 w-full"
            value={categoryId}
            disabled={isReconciled || isSplit}
            onChange={(e) => setCategoryId(e.target.value)}
          >
            {!isSplit && (
              <GroupedCategoryOptions tree={tree} categories={categoryOptions} includeBlank />
            )}
          </Select>
        </label>
      )}

      <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
        Memo
        <Input
          className="mt-1"
          value={memo}
          onChange={(e) => setMemo(e.target.value)}
          placeholder="Optional note"
        />
      </label>

      <div className="flex flex-wrap items-center justify-between gap-3">
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-300">
          <input
            type="checkbox"
            checked={cleared}
            disabled={isReconciled}
            onChange={(e) => setCleared(e.target.checked)}
          />
          Cleared
        </label>

        <Button
          type="button"
          size="sm"
          variant={isSplit ? 'primary' : 'secondary'}
          disabled={isTransfer || isReconciled}
          aria-pressed={isSplit}
          onClick={form.toggleSplit}
        >
          Split transaction
        </Button>
      </div>

      {isSplit && !isTransfer && (
        <SplitRowsEditor
          tree={tree}
          rows={splitRows}
          options={splitCategoryOptions}
          disabled={isReconciled}
          totalMinor={totalMinor}
          finiteSplitSum={finiteSplitSum}
          onUpdate={form.updateSplitRow}
          onAdd={form.addSplitRow}
          onRemove={form.removeSplitRow}
        />
      )}

      {automationNotice && (
        <div role="status" className="rounded-lg bg-emerald-50 px-3 py-2 text-xs text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300">
          {automationNotice}
        </div>
      )}
      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-slate-100 pt-4 dark:border-slate-800">
        <div className="flex flex-wrap gap-2">
          {existing && (
            <Button
              type="button"
              size="sm"
              variant="destructive"
              disabled={isReconciled || busy}
              onClick={() => void form.handleDelete()}
            >
              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              Delete transaction
            </Button>
          )}
          {existing && !isTransfer && (
            <>
              <Button type="button" size="sm" variant="secondary" disabled={busy} onClick={() => void form.handleSaveAsRule()}>
                Save as rule
              </Button>
              <Button type="button" size="sm" variant="secondary" disabled={busy || isReconciled} onClick={() => void form.handleRememberPayee()}>
                Remember payee
              </Button>
            </>
          )}
        </div>
        <div className="flex gap-2">
          <Button type="button" variant="secondary" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={busy}>
            Save transaction
          </Button>
        </div>
      </div>
    </form>
  );
}
