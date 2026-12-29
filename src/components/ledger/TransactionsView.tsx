import { useEffect, useState } from 'react';
import { History, Plus } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor, isValidYm } from '../../lib/money';
import type { AccountWithBalance, CategoryTree, TransactionView } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent } from '../ui/card';
import { Input, Select } from '../ui/input';
import { TransactionModal } from './TransactionModal';
import { TransferModal } from './TransferModal';
import { UndoHistoryPanel } from './UndoHistoryPanel';
import { invalidateDomains } from '../../lib/actions';
import { useDomainVersion } from '../../lib/queryStore';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

export interface TransactionsViewProps {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
  initialAccountId?: string | null;
  uncategorizedOnly?: boolean;
  onClearUncategorizedFilter?: () => void;
}

const PAGE_SIZE = 100;

export function TransactionsView({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
  initialAccountId,
  uncategorizedOnly = false,
  onClearUncategorizedFilter,
}: TransactionsViewProps) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const version = useDomainVersion(['transactions', 'accounts', 'categories'], ipc);
  const [accounts, setAccounts] = useState<AccountWithBalance[]>([]);
  const [categoryTree, setCategoryTree] = useState<CategoryTree | null>(null);
  const [transactions, setTransactions] = useState<TransactionView[]>([]);
  const [totalCount, setTotalCount] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [accountFilter, setAccountFilter] = useState(initialAccountId ?? '');
  const [monthFilter, setMonthFilter] = useState('');
  const [searchInput, setSearchInput] = useState('');
  const [debouncedSearch, setDebouncedSearch] = useState('');
  const [sourceFilter, setSourceFilter] = useState('');
  const [offset, setOffset] = useState(0);
  const [showUndo, setShowUndo] = useState(false);

  const [showNewModal, setShowNewModal] = useState(false);
  const [editingTxn, setEditingTxn] = useState<TransactionView | null>(null);
  const [showTransferModal, setShowTransferModal] = useState(false);

  useEffect(() => {
    setAccountFilter(initialAccountId ?? '');
    setOffset(0);
  }, [initialAccountId]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedSearch(searchInput);
    }, 300);
    return () => window.clearTimeout(timer);
  }, [searchInput]);

  useEffect(() => {
    setOffset(0);
  }, [accountFilter, monthFilter, debouncedSearch, sourceFilter, uncategorizedOnly]);

  useEffect(() => {
    if (totalCount > 0 && offset >= totalCount) {
      setOffset(Math.floor((totalCount - 1) / PAGE_SIZE) * PAGE_SIZE);
    }
  }, [totalCount, offset]);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const [accts, cats] = await Promise.all([
          ipc.listAccounts(budgetId),
          ipc.listCategoryTree(budgetId),
        ]);
        if (active) {
          setAccounts(accts);
          setCategoryTree(cats);
        }
      } catch (err) {
        if (active) setError(formatIpcError(err));
      }
    })();
    return () => {
      active = false;
    };
  }, [ipc, budgetId, version]);

  useEffect(() => {
    let active = true;
    setLoading(true);
    void (async () => {
      try {
        const page = await ipc.listTransactions(budgetId, {
          accountId: accountFilter || null,
          month: isValidYm(monthFilter) ? monthFilter : null,
          search: debouncedSearch.trim() ? debouncedSearch.trim() : null,
          uncategorizedOnly: uncategorizedOnly || null,
          source: sourceFilter || null,
          limit: PAGE_SIZE,
          offset,
        });
        if (active) {
          setTransactions(page.items);
          setTotalCount(page.totalCount);
          setError(null);
        }
      } catch (err) {
        if (active) setError(formatIpcError(err));
      } finally {
        if (active) setLoading(false);
      }
    })();
    return () => {
      active = false;
    };
  }, [
    ipc,
    budgetId,
    accountFilter,
    monthFilter,
    debouncedSearch,
    sourceFilter,
    uncategorizedOnly,
    offset,
    version,
  ]);

  const bumpRefresh = () => {
    invalidateDomains(ipc, 'transactions', 'budgetMonth', 'accounts', 'categories', 'goals');
  };

  const handleClearedToggle = async (t: TransactionView, checked: boolean) => {
    try {
      await ipc.setTransactionCleared(t.id, checked);
      setError(null);
      bumpRefresh();
    } catch (err) {
      setError(formatIpcError(err));
    }
  };

  const handleDelete = async (t: TransactionView) => {
    try {
      await ipc.deleteTransaction(t.id);
      setError(null);
      bumpRefresh();
    } catch (err) {
      setError(formatIpcError(err));
    }
  };

  const handleUndoChanged = async () => {
    bumpRefresh();
  };

  const categoryNameById = new Map(
    (categoryTree?.categories ?? []).map((c) => [c.id, c.name] as const),
  );

  return (
    <div className="space-y-4">
      <Card>
        <CardContent className="space-y-4">
          <div className="flex flex-wrap items-end justify-between gap-3">
            <div className="grid flex-1 grid-cols-1 gap-3 sm:grid-cols-3">
              <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
                Filter by account
                <Select
                  className="mt-1 w-full"
                  value={accountFilter}
                  onChange={(e) => setAccountFilter(e.target.value)}
                >
                  <option value="">All accounts</option>
                  {accounts.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </Select>
              </label>

              <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
                Filter by month
                <Input
                  className="mt-1"
                  type="text"
                  placeholder="YYYY-MM"
                  value={monthFilter}
                  onChange={(e) => setMonthFilter(e.target.value)}
                />
              </label>

              <div>
                <label
                  htmlFor="txn-search-input"
                  className="block text-xs font-medium text-slate-700 dark:text-slate-300"
                >
                  Search
                </label>
                <Input
                  id="txn-search-input"
                  className="mt-1"
                  aria-label="Search transactions"
                  placeholder="Search payee or memo"
                  value={searchInput}
                  onChange={(e) => setSearchInput(e.target.value)}
                />
              </div>
              <div>
                <label htmlFor="txn-source-filter" className="text-xs font-medium text-slate-600 dark:text-slate-300">
                  Source
                </label>
                <Select
                  id="txn-source-filter"
                  className="mt-1"
                  aria-label="Filter by transaction source"
                  value={sourceFilter}
                  onChange={(e) => setSourceFilter(e.target.value)}
                >
                  <option value="">All sources</option>
                  <option value="plaid">Bank sync (Plaid)</option>
                  <option value="simplefin">SimpleFIN</option>
                  <option value="manual">Manual</option>
                  <option value="csv">CSV import</option>
                </Select>
              </div>
            </div>

            <div className="flex flex-wrap gap-2">
              <Button size="sm" onClick={() => setShowNewModal(true)}>
                <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                + New transaction
              </Button>
              <Button size="sm" variant="secondary" onClick={() => setShowTransferModal(true)}>
                New transfer
              </Button>
              <Button
                size="sm"
                variant="ghost"
                aria-pressed={showUndo}
                onClick={() => setShowUndo((v) => !v)}
              >
                <History className="h-3.5 w-3.5" aria-hidden="true" />
                Undo history
              </Button>
            </div>
          </div>

          {uncategorizedOnly && (
            <div className="flex items-center justify-between rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
              <span>Showing uncategorized transactions only</span>
              <Button size="sm" variant="secondary" onClick={() => onClearUncategorizedFilter?.()}>
                Clear
              </Button>
            </div>
          )}

          {error && (
            <div
              role="alert"
              className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
            >
              {error}
            </div>
          )}

          {loading ? (
            <p className="text-sm text-slate-500 dark:text-slate-400">Loading transactions…</p>
          ) : transactions.length === 0 ? (
            <p className="py-8 text-center text-sm text-slate-500 dark:text-slate-400">
              No transactions match the current filters.
            </p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-sm">
                <thead>
                  <tr className="border-b border-slate-200 text-xs uppercase tracking-wide text-slate-500 dark:border-slate-800 dark:text-slate-400">
                    <th className="px-3 py-2">Date</th>
                    <th className="px-3 py-2">Account</th>
                    <th className="px-3 py-2">Payee</th>
                    <th className="px-3 py-2">Category</th>
                    <th className="px-3 py-2">Memo</th>
                    <th className="px-3 py-2 text-right">Amount</th>
                    <th className="px-3 py-2">Cleared</th>
                    <th className="px-3 py-2">Actions</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
                  {transactions.map((t) => (
                    <tr key={t.id} data-transaction-id={t.id}>
                      <td className="whitespace-nowrap px-3 py-2.5 text-slate-600 dark:text-slate-300">
                        {t.postedDate}
                      </td>
                      <td className="px-3 py-2.5 text-slate-700 dark:text-slate-300">
                        {t.accountName}
                      </td>
                      <td className="px-3 py-2.5 font-medium text-slate-900 dark:text-slate-100">
                        {t.payeeName ?? t.rawPayee}
                        {t.isOpeningBalance === 1 && (
                          <span className="ml-1.5 text-[10px] font-normal text-slate-400">(opening)</span>
                        )}
                        {t.source === 'plaid' && (
                          <Badge variant="accent" className="ml-1.5">
                            Bank
                          </Badge>
                        )}
                        {t.source === 'simplefin' && (
                          <Badge variant="accent" className="ml-1.5">
                            SimpleFIN
                          </Badge>
                        )}
                      </td>
                      <td className="px-3 py-2.5 text-slate-600 dark:text-slate-300">
                        {t.transferAccountName
                          ? `Transfer: ${t.transferAccountName}`
                          : t.splits.length > 0
                            ? `Split (${t.splits.length})`
                            : (t.categoryName ??
                              (t.categoryId ? categoryNameById.get(t.categoryId) : undefined) ??
                              '—')}
                      </td>
                      <td className="max-w-48 truncate px-3 py-2.5 text-slate-500 dark:text-slate-400">
                        {t.memo}
                      </td>
                      <td
                        className={`whitespace-nowrap px-3 py-2.5 text-right font-medium ${
                          t.amountMinor < 0
                            ? 'text-slate-900 dark:text-slate-100'
                            : 'text-emerald-700 dark:text-emerald-400'
                        }`}
                      >
                        {formatMoneyMinor(t.amountMinor, currencyCode, true)}
                      </td>
                      <td className="px-3 py-2.5">
                        <div className="flex items-center gap-1.5">
                          <input
                            type="checkbox"
                            aria-label={`Cleared ${t.id}`}
                            checked={t.isCleared === 1}
                            disabled={t.isReconciled === 1}
                            onChange={(e) => void handleClearedToggle(t, e.target.checked)}
                          />
                          {t.isReconciled === 1 && (
                            <span title="Reconciled">
                              <Badge variant="success">R</Badge>
                            </span>
                          )}
                        </div>
                      </td>
                      <td className="px-3 py-2.5">
                        <div className="flex items-center gap-1.5">
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => setEditingTxn(t)}
                          >
                            Edit
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            aria-label={`Delete transaction ${t.id}`}
                            onClick={() => void handleDelete(t)}
                          >
                            Delete
                          </Button>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-slate-500 dark:text-slate-400">
            <span>{`Showing ${totalCount === 0 ? 0 : offset + 1}–${Math.min(offset + transactions.length, totalCount)} of ${totalCount} transactions`}</span>
            <div className="flex items-center gap-2">
              <span>
                Page {Math.floor(offset / PAGE_SIZE) + 1} of {Math.max(1, Math.ceil(totalCount / PAGE_SIZE))}
              </span>
              <Button
                size="sm"
                variant="secondary"
                disabled={offset === 0 || loading}
                onClick={() => setOffset((o) => Math.max(0, o - PAGE_SIZE))}
              >
                Previous
              </Button>
              <Button
                size="sm"
                variant="secondary"
                disabled={offset + PAGE_SIZE >= totalCount || loading}
                onClick={() => setOffset((o) => o + PAGE_SIZE)}
              >
                Next
              </Button>
            </div>
          </div>
        </CardContent>
      </Card>

      {showUndo && (
        <UndoHistoryPanel
          ipc={ipc}
          budgetId={budgetId}
          onChanged={handleUndoChanged}
        />
      )}

      {showNewModal && (
        <TransactionModal
          ipc={ipc}
          budgetId={budgetId}
          accounts={accounts}
          currencyCode={currencyCode}
          defaultAccountId={accountFilter || null}
          onClose={() => setShowNewModal(false)}
          onSaved={bumpRefresh}
        />
      )}

      {editingTxn && (
        <TransactionModal
          ipc={ipc}
          budgetId={budgetId}
          accounts={accounts}
          currencyCode={currencyCode}
          existing={editingTxn}
          onClose={() => setEditingTxn(null)}
          onSaved={bumpRefresh}
        />
      )}

      {showTransferModal && (
        <TransferModal
          ipc={ipc}
          budgetId={budgetId}
          accounts={accounts}
          currencyCode={currencyCode}
          onClose={() => setShowTransferModal(false)}
          onSaved={bumpRefresh}
        />
      )}
    </div>
  );
}
