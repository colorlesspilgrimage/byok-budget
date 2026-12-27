import { useEffect, useState, type FormEvent } from 'react';
import { Trash2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import {
  minorToDecimalString,
  parseMoneyToMinor,
  todayIsoDate,
  validateSplitAmounts,
} from '../../lib/money';
import {
  isCashAccountType,
  type AccountWithBalance,
  type Category,
  type CategoryTree,
  type SplitInput,
  type TransactionView,
} from '../../types';
import { Button } from '../ui/button';
import { Input, Select } from '../ui/input';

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

interface SplitRowState {
  categoryId: string;
  amount: string;
  memo: string;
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
  const activeCategories = tree.categories.filter((c) => c.isArchived === 0);
  const uncat =
    activeCategories.find((c) => c.name === 'Uncategorized' && c.isIncome === 0) ??
    activeCategories[0];
  const defaultIncome = activeCategories.find((c) => c.isIncome === 1);

  const isTransfer = Boolean(existing?.transferPairId);
  const isReconciled = existing?.isReconciled === 1;

  const initialAccountId =
    existing?.accountId ??
    defaultAccountId ??
    accounts.find((a) => a.includeInBudget === 1 && a.isClosed !== 1)?.id ??
    accounts[0]?.id ??
    '';

  const initialCategory = tree.categories.find((c) => c.id === existing?.categoryId);
  const initialKind: 'expense' | 'income' = existing
    ? isTransfer
      ? existing.amountMinor < 0
        ? 'expense'
        : 'income'
      : initialCategory
        ? initialCategory.isIncome === 1
          ? 'income'
          : 'expense'
        : existing.amountMinor > 0
          ? 'income'
          : 'expense'
    : 'expense';

  const [accountId, setAccountId] = useState(initialAccountId);
  const [date, setDate] = useState(existing?.postedDate ?? todayIsoDate());
  const [kind, setKind] = useState<'expense' | 'income'>(initialKind);
  const [amount, setAmount] = useState(
    existing ? minorToDecimalString(Math.abs(existing.amountMinor)) : '',
  );
  const [payee, setPayee] = useState(existing?.payeeName ?? existing?.rawPayee ?? '');
  const [memo, setMemo] = useState(existing?.memo ?? '');
  const [categoryId, setCategoryId] = useState<string>(
    existing?.categoryId ?? (initialKind === 'income' ? (defaultIncome?.id ?? '') : ''),
  );
  const [cleared, setCleared] = useState(existing ? existing.isCleared === 1 : false);
  const [isSplit, setIsSplit] = useState(Boolean(existing && existing.splits.length > 0));
  const [splitRows, setSplitRows] = useState<SplitRowState[]>(() =>
    existing && existing.splits.length > 0
      ? existing.splits.map((s) => ({
          categoryId: s.categoryId ?? uncat?.id ?? '',
          amount: minorToDecimalString(Math.abs(s.amountMinor)),
          memo: s.memo,
        }))
      : [
          { categoryId: uncat?.id ?? '', amount: '', memo: '' },
          { categoryId: uncat?.id ?? '', amount: '', memo: '' },
        ],
  );
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [automationNotice, setAutomationNotice] = useState<string | null>(null);

  const selectedAccount = accounts.find((a) => a.id === accountId);
  const canHaveIncome = selectedAccount ? isCashAccountType(selectedAccount.type) : true;

  const expenseCategories = activeCategories.filter(
    (c) => c.isIncome === 0 && c.isCreditCardPayment === 0,
  );
  const incomeCategories = activeCategories.filter((c) => c.isIncome === 1);
  const categoryOptions = kind === 'income' ? incomeCategories : expenseCategories;
  const splitCategoryOptions = activeCategories.filter(
    (c) => c.isCreditCardPayment === 0 && (canHaveIncome || c.isIncome === 0),
  );

  const parsedAmount = parseMoneyToMinor(amount);
  const magnitude = parsedAmount === null ? null : Math.abs(parsedAmount);
  const totalMinor = magnitude === null ? 0 : kind === 'expense' ? -magnitude : magnitude;
  const signedSplitAmounts = splitRows.map((r) => {
    const p = parseMoneyToMinor(r.amount);
    if (p === null) return NaN;
    const abs = Math.abs(p);
    return kind === 'expense' ? -abs : abs;
  });
  const finiteSplitSum = signedSplitAmounts.reduce(
    (acc, v) => acc + (Number.isFinite(v) ? v : 0),
    0,
  );

  const switchKind = (next: 'expense' | 'income') => {
    setKind(next);
    if (next === 'income') {
      const cur = tree.categories.find((c) => c.id === categoryId);
      if (!cur || cur.isIncome !== 1) setCategoryId(defaultIncome?.id ?? '');
    } else {
      const cur = tree.categories.find((c) => c.id === categoryId);
      if (cur && cur.isIncome === 1) setCategoryId('');
    }
  };

  const updateSplitRow = (index: number, patch: Partial<SplitRowState>) => {
    setSplitRows((rows) => rows.map((r, i) => (i === index ? { ...r, ...patch } : r)));
  };

  const renderGroupedOptions = (cats: Category[], includeBlank: boolean) => (
    <>
      {includeBlank && <option value="">Uncategorized (default)</option>}
      {tree.groups.map((g) => {
        const inGroup = cats.filter((c) => c.groupId === g.id);
        if (inGroup.length === 0) return null;
        return (
          <optgroup key={g.id} label={g.name}>
            {inGroup.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </optgroup>
        );
      })}
      {cats
        .filter((c) => !tree.groups.some((g) => g.id === c.groupId))
        .map((c) => (
          <option key={c.id} value={c.id}>
            {c.name}
          </option>
        ))}
    </>
  );

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!accountId) {
      setError('Select an account');
      return;
    }
    if (magnitude === null || magnitude === 0) {
      setError('Enter a valid non-zero amount');
      return;
    }

    let splitsPayload: SplitInput[] | undefined;
    if (isSplit && !isTransfer) {
      if (splitRows.length < 2) {
        setError('Add at least two split lines');
        return;
      }
      const splitError = validateSplitAmounts(totalMinor, signedSplitAmounts);
      if (splitError) {
        setError(splitError);
        return;
      }
      splitsPayload = splitRows.map((r, i) => ({
        categoryId: r.categoryId || uncat?.id || null,
        amountMinor: signedSplitAmounts[i],
        memo: r.memo.trim() ? r.memo.trim() : null,
      }));
    }

    setBusy(true);
    try {
      if (existing) {
        if (isReconciled) {
          await ipc.updateTransaction(existing.id, {
            memo: memo.trim(),
            payeeName: payee.trim(),
            isCleared: true,
          });
        } else if (isTransfer) {
          await ipc.updateTransaction(existing.id, {
            postedDate: date,
            amountMinor: totalMinor,
            payeeName: payee.trim(),
            memo: memo.trim(),
            isCleared: cleared,
          });
        } else if (isSplit && splitsPayload) {
          await ipc.updateTransaction(existing.id, {
            postedDate: date,
            amountMinor: totalMinor,
            payeeName: payee.trim(),
            memo: memo.trim(),
            isCleared: cleared,
            categoryId: null,
            splits: splitsPayload,
          });
        } else if (existing.splits.length > 0) {
          await ipc.updateTransaction(existing.id, {
            postedDate: date,
            amountMinor: totalMinor,
            payeeName: payee.trim(),
            memo: memo.trim(),
            isCleared: cleared,
            clearSplits: true,
          });
          if (categoryId) {
            await ipc.updateTransaction(existing.id, { categoryId });
          }
        } else {
          await ipc.updateTransaction(existing.id, {
            postedDate: date,
            amountMinor: totalMinor,
            payeeName: payee.trim(),
            memo: memo.trim(),
            isCleared: cleared,
            categoryId: categoryId || null,
            clearCategory: !categoryId,
          });
        }
      } else {
        await ipc.createTransaction({
          budgetId,
          accountId,
          postedDate: date,
          amountMinor: totalMinor,
          payeeName: payee.trim() ? payee.trim() : null,
          memo: memo.trim() ? memo.trim() : null,
          categoryId: isSplit ? null : categoryId || null,
          isCleared: cleared,
          ...(splitsPayload ? { splits: splitsPayload } : {}),
        });
      }
      await onSaved();
      onClose();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async () => {
    if (!existing) return;
    setBusy(true);
    try {
      await ipc.deleteTransaction(existing.id);
      await onSaved();
      onClose();
    } catch (err) {
      setError(formatIpcError(err));
      setBusy(false);
    }
  };

  const handleUnreconcile = async () => {
    if (!existing) return;
    setBusy(true);
    try {
      await ipc.unreconcileTransaction(existing.id);
      await onSaved();
      onClose();
    } catch (err) {
      setError(formatIpcError(err));
      setBusy(false);
    }
  };

  async function handleSaveAsRule() {
    if (!existing) return;
    setError(null);
    setAutomationNotice(null);
    setBusy(true);
    try {
      const rule = await ipc.createRuleFromTransaction(existing.id, categoryId || existing.categoryId || null);
      setAutomationNotice(`Saved rule "${rule.name}" — manage it on the Rules page.`);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRememberPayee() {
    if (!existing) return;
    setError(null);
    setAutomationNotice(null);
    const cid = categoryId || existing.categoryId;
    if (!cid) {
      setError('Choose a category first so this payee can be remembered with it.');
      return;
    }
    setBusy(true);
    try {
      await ipc.rememberMerchant(budgetId, existing.rawPayee, cid);
      const cat = tree.categories.find((c) => c.id === cid);
      setAutomationNotice(`Remembered payee "${existing.rawPayee}" -> ${cat?.name ?? 'category'} for future imports.`);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={(e) => void handleSubmit(e)} className="space-y-4">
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
            onClick={() => void handleUnreconcile()}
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
            onChange={(e) => {
              const nextId = e.target.value;
              setAccountId(nextId);
              const acct = accounts.find((a) => a.id === nextId);
              if (acct && !isCashAccountType(acct.type) && kind === 'income') {
                switchKind('expense');
              }
            }}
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
            onClick={() => switchKind('expense')}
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
              onClick={() => switchKind('income')}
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
            {!isSplit && renderGroupedOptions(categoryOptions, true)}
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
          onClick={() => setIsSplit((v) => !v)}
        >
          Split transaction
        </Button>
      </div>

      {isSplit && !isTransfer && (
        <div className="space-y-3 rounded-xl border border-slate-200 p-4 dark:border-slate-800">
          <div className="flex items-center justify-between text-xs text-slate-600 dark:text-slate-300">
            <span className="font-semibold">Splits</span>
            <span data-testid="split-remaining">
              Remaining: {minorToDecimalString(totalMinor - finiteSplitSum)} (total{' '}
              {minorToDecimalString(totalMinor)}, split sum {minorToDecimalString(finiteSplitSum)})
            </span>
          </div>

          {splitRows.map((row, i) => (
            <div key={i} className="grid grid-cols-1 gap-2 sm:grid-cols-12 sm:items-center">
              <div className="sm:col-span-5">
                <Select
                  aria-label={`Split category ${i + 1}`}
                  className="w-full"
                  value={row.categoryId}
                  disabled={isReconciled}
                  onChange={(e) => updateSplitRow(i, { categoryId: e.target.value })}
                >
                  {renderGroupedOptions(splitCategoryOptions, false)}
                </Select>
              </div>
              <div className="sm:col-span-3">
                <Input
                  aria-label={`Split amount ${i + 1}`}
                  inputMode="decimal"
                  placeholder="0.00"
                  value={row.amount}
                  disabled={isReconciled}
                  onChange={(e) => updateSplitRow(i, { amount: e.target.value })}
                />
              </div>
              <div className="sm:col-span-3">
                <Input
                  aria-label={`Split memo ${i + 1}`}
                  placeholder="Memo"
                  value={row.memo}
                  disabled={isReconciled}
                  onChange={(e) => updateSplitRow(i, { memo: e.target.value })}
                />
              </div>
              <div className="sm:col-span-1">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  aria-label={`Remove split ${i + 1}`}
                  disabled={isReconciled || splitRows.length <= 2}
                  onClick={() =>
                    setSplitRows((rows) => rows.filter((_, idx) => idx !== i))
                  }
                >
                  ✕
                </Button>
              </div>
            </div>
          ))}

          <Button
            type="button"
            size="sm"
            variant="secondary"
            disabled={isReconciled}
            onClick={() =>
              setSplitRows((rows) => [
                ...rows,
                { categoryId: uncat?.id ?? '', amount: '', memo: '' },
              ])
            }
          >
            Add split line
          </Button>
        </div>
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
              onClick={() => void handleDelete()}
            >
              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              Delete transaction
            </Button>
          )}
          {existing && !isTransfer && (
            <>
              <Button type="button" size="sm" variant="secondary" disabled={busy} onClick={() => void handleSaveAsRule()}>
                Save as rule
              </Button>
              <Button type="button" size="sm" variant="secondary" disabled={busy || isReconciled} onClick={() => void handleRememberPayee()}>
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
