import { useState, type FormEvent } from 'react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { minorToDecimalString, parseMoneyToMinor, todayIsoDate, validateSplitAmounts } from '../../lib/money';
import type {
  AccountWithBalance,
  Category,
  CategoryTree,
  CreateTransactionInput,
  SplitInput,
  TransactionView,
  UpdateTransactionInput,
} from '../../types';
import { isCashAccountType } from '../../types';

export type TransactionKind = 'expense' | 'income';

export interface SplitRowState {
  categoryId: string;
  amount: string;
  memo: string;
}

export interface TransactionFormContext {
  ipc: IpcBridge;
  budgetId: string;
  accounts: AccountWithBalance[];
  existing?: TransactionView | null;
  defaultAccountId?: string | null;
  tree: CategoryTree;
  onClose: () => void;
  onSaved: () => void | Promise<void>;
}

interface SaveFields {
  date: string;
  totalMinor: number;
  payee: string;
  memo: string;
  cleared: boolean;
  categoryId: string;
}

/** Edit-mode payload matrix: reconciled lock, transfer leg, splits, and atomic un-split. */
export function buildUpdatePayload(existing: TransactionView, isReconciled: boolean, isTransfer: boolean, isSplit: boolean, splitsPayload: SplitInput[] | undefined, fields: SaveFields): UpdateTransactionInput {
  if (isReconciled) {
    return { memo: fields.memo.trim(), payeeName: fields.payee.trim(), isCleared: true };
  }
  const base = {
    postedDate: fields.date,
    amountMinor: fields.totalMinor,
    payeeName: fields.payee.trim(),
    memo: fields.memo.trim(),
    isCleared: fields.cleared,
  };
  if (isTransfer) return base;
  if (isSplit && splitsPayload) return { ...base, categoryId: null, splits: splitsPayload };
  const category = { categoryId: fields.categoryId || null, clearCategory: !fields.categoryId };
  // Atomic un-split: clear old split rows in the same update that sets the category.
  return existing.splits.length > 0
    ? { ...base, clearSplits: true, ...category }
    : { ...base, ...category };
}

export function buildCreatePayload(budgetId: string, accountId: string, isSplit: boolean, splitsPayload: SplitInput[] | undefined, fields: SaveFields): CreateTransactionInput {
  return {
    budgetId,
    accountId,
    postedDate: fields.date,
    amountMinor: fields.totalMinor,
    payeeName: fields.payee.trim() ? fields.payee.trim() : null,
    memo: fields.memo.trim() ? fields.memo.trim() : null,
    categoryId: isSplit ? null : fields.categoryId || null,
    isCleared: fields.cleared,
    ...(splitsPayload ? { splits: splitsPayload } : {}),
  };
}

function initialKindFor(existing: TransactionView | null | undefined, isTransfer: boolean, initialCategory: Category | undefined): TransactionKind {
  if (!existing) return 'expense';
  if (isTransfer) return existing.amountMinor < 0 ? 'expense' : 'income';
  if (initialCategory) return initialCategory.isIncome === 1 ? 'income' : 'expense';
  return existing.amountMinor > 0 ? 'income' : 'expense';
}

export function useTransactionForm(ctx: TransactionFormContext) {
  const { ipc, budgetId, accounts, existing, defaultAccountId, tree, onClose, onSaved } = ctx;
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
  const initialKind = initialKindFor(existing, isTransfer, initialCategory);

  const [accountId, setAccountId] = useState(initialAccountId);
  const [date, setDate] = useState(existing?.postedDate ?? todayIsoDate());
  const [kind, setKind] = useState<TransactionKind>(initialKind);
  const [amount, setAmount] = useState(existing ? minorToDecimalString(Math.abs(existing.amountMinor)) : '');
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
  const expenseCategories = activeCategories.filter((c) => c.isIncome === 0 && c.isCreditCardPayment === 0);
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
  const finiteSplitSum = signedSplitAmounts.reduce((acc, v) => acc + (Number.isFinite(v) ? v : 0), 0);

  const switchKind = (next: TransactionKind) => {
    setKind(next);
    const cur = tree.categories.find((c) => c.id === categoryId);
    if (next === 'income') {
      if (!cur || cur.isIncome !== 1) setCategoryId(defaultIncome?.id ?? '');
    } else if (cur && cur.isIncome === 1) {
      setCategoryId('');
    }
  };
  const handleAccountChange = (nextId: string) => {
    setAccountId(nextId);
    const acct = accounts.find((a) => a.id === nextId);
    if (acct && !isCashAccountType(acct.type) && kind === 'income') switchKind('expense');
  };
  const updateSplitRow = (index: number, patch: Partial<SplitRowState>) => {
    setSplitRows((rows) => rows.map((r, i) => (i === index ? { ...r, ...patch } : r)));
  };
  const addSplitRow = () => {
    setSplitRows((rows) => [...rows, { categoryId: uncat?.id ?? '', amount: '', memo: '' }]);
  };
  const removeSplitRow = (index: number) => {
    setSplitRows((rows) => rows.filter((_, idx) => idx !== index));
  };
  const toggleSplit = () => setIsSplit((v) => !v);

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
    const fields: SaveFields = { date, totalMinor, payee, memo, cleared, categoryId };
    setBusy(true);
    try {
      if (existing) {
        await ipc.updateTransaction(
          existing.id,
          buildUpdatePayload(existing, isReconciled, isTransfer, isSplit, splitsPayload, fields),
        );
      } else {
        await ipc.createTransaction(buildCreatePayload(budgetId, accountId, isSplit, splitsPayload, fields));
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

  const handleSaveAsRule = async () => {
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
  };

  const handleRememberPayee = async () => {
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
  };

  return {
    tree, isTransfer, isReconciled, accountId, date, setDate, kind,
    amount, setAmount, payee, setPayee, memo, setMemo, categoryId, setCategoryId,
    cleared, setCleared, isSplit, splitRows, canHaveIncome, categoryOptions,
    splitCategoryOptions, totalMinor, finiteSplitSum, error, busy, automationNotice,
    switchKind, handleAccountChange, updateSplitRow, addSplitRow, removeSplitRow,
    toggleSplit, handleSubmit, handleDelete, handleUnreconcile, handleSaveAsRule,
    handleRememberPayee,
  };
}
