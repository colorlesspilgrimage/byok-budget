import { useEffect, useState, type FormEvent } from 'react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { parsePositiveMoneyToMinor, todayIsoDate } from '../../lib/money';
import { isCashAccountType, type AccountWithBalance, type Category } from '../../types';
import { Button } from '../ui/button';
import { Input, Select } from '../ui/input';

export interface TransferModalProps {
  ipc: IpcBridge;
  budgetId: string;
  accounts: AccountWithBalance[];
  currencyCode: string;
  onClose: () => void;
  onSaved: () => void | Promise<void>;
}

export function TransferModal({
  ipc,
  budgetId,
  accounts,
  onClose,
  onSaved,
}: TransferModalProps) {
  const defaultFrom =
    accounts.find(
      (a) => a.type !== 'credit_card' && a.includeInBudget === 1 && a.isClosed !== 1,
    )?.id ??
    accounts.find((a) => a.type !== 'credit_card')?.id ??
    accounts[0]?.id ??
    '';

  const [fromAccountId, setFromAccountId] = useState(defaultFrom);
  const [toAccountId, setToAccountId] = useState(
    () => accounts.find((a) => a.id !== defaultFrom)?.id ?? '',
  );
  const [amount, setAmount] = useState('');
  const [date, setDate] = useState(todayIsoDate());
  const [memo, setMemo] = useState('');
  const [cleared, setCleared] = useState(false);
  const [categoryId, setCategoryId] = useState('');
  const [categories, setCategories] = useState<Category[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const tree = await ipc.listCategoryTree(budgetId);
        if (active) setCategories(tree.categories.filter((c) => c.isArchived === 0));
      } catch (err) {
        if (active) setError(formatIpcError(err));
      }
    })();
    return () => {
      active = false;
    };
  }, [ipc, budgetId]);

  const from = accounts.find((a) => a.id === fromAccountId);
  const to = accounts.find((a) => a.id === toAccountId);
  const fromObCash = Boolean(from && from.includeInBudget === 1 && isCashAccountType(from.type));
  const toObCash = Boolean(to && to.includeInBudget === 1 && isCashAccountType(to.type));
  const needsCategory =
    (fromObCash && Boolean(to && to.includeInBudget === 0)) ||
    (toObCash && Boolean(from && from.includeInBudget === 0));

  const transferCategoryOptions = categories.filter(
    (c) =>
      c.isCreditCardPayment === 0 &&
      (fromObCash && !toObCash ? c.isIncome === 0 : true),
  );

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!from || !to) {
      setError('Select both a source and destination account');
      return;
    }
    if (from.type === 'credit_card') {
      setError('Transfers out of a credit card (CC source) are not supported. Pay a card from a cash account.');
      return;
    }
    if (from.id === to.id) {
      setError('Cannot transfer between the same account');
      return;
    }
    const amountMinor = parsePositiveMoneyToMinor(amount);
    if (amountMinor === null) {
      setError('Enter a positive transfer amount');
      return;
    }
    if (needsCategory && !categoryId) {
      setError('A category is required on the on-budget leg for transfers involving off-budget accounts');
      return;
    }
    setBusy(true);
    try {
      await ipc.createTransfer({
        budgetId,
        fromAccountId,
        toAccountId,
        amountMinor,
        postedDate: date,
        memo: memo.trim() ? memo.trim() : null,
        categoryId: needsCategory ? categoryId : null,
        isCleared: cleared,
      });
      await onSaved();
      onClose();
    } catch (err) {
      setError(formatIpcError(err));
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/50 p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="New transfer"
        className="animate-modal-in w-full max-w-lg rounded-2xl border border-slate-200 bg-white p-6 shadow-xl dark:border-slate-800 dark:bg-slate-900"
      >
        <h2 className="text-lg font-semibold text-slate-900 dark:text-slate-100">New transfer</h2>
        <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
          Move money between accounts. Credit card payments must come from an on-budget cash account.
        </p>

        <form onSubmit={(e) => void handleSubmit(e)} className="mt-4 space-y-4">
          {error && (
            <div
              role="alert"
              className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
            >
              {error}
            </div>
          )}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
              From account
              <Select
                className="mt-1 w-full"
                value={fromAccountId}
                onChange={(e) => setFromAccountId(e.target.value)}
              >
                {accounts.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))}
              </Select>
            </label>

            <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
              To account
              <Select
                className="mt-1 w-full"
                value={toAccountId}
                onChange={(e) => setToAccountId(e.target.value)}
              >
                {accounts.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))}
              </Select>
            </label>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
              Transfer amount
              <Input
                className="mt-1"
                inputMode="decimal"
                placeholder="0.00"
                value={amount}
                onChange={(e) => setAmount(e.target.value)}
                required
              />
            </label>

            <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
              Transfer date
              <Input
                type="date"
                className="mt-1"
                value={date}
                onChange={(e) => setDate(e.target.value)}
                required
              />
            </label>
          </div>

          <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
            Transfer memo
            <Input
              className="mt-1"
              value={memo}
              onChange={(e) => setMemo(e.target.value)}
              placeholder="Optional memo"
            />
          </label>

          {needsCategory && (
            <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
              Transfer category
              <Select
                className="mt-1 w-full"
                value={categoryId}
                onChange={(e) => setCategoryId(e.target.value)}
              >
                <option value="">Select a category…</option>
                {transferCategoryOptions.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </Select>
            </label>
          )}

          <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-300">
            <input
              type="checkbox"
              checked={cleared}
              onChange={(e) => setCleared(e.target.checked)}
            />
            Cleared
          </label>

          <div className="flex justify-end gap-2 border-t border-slate-100 pt-4 dark:border-slate-800">
            <Button type="button" variant="secondary" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={busy}>
              Create transfer
            </Button>
          </div>
        </form>
      </div>
    </div>
  );
}
