import { useCallback, useEffect, useRef, useState } from 'react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor, minorToDecimalString, parseMoneyToMinor, todayIsoDate } from '../../lib/money';
import type { AccountWithBalance, ReconcileOutcome, ReconcilePreview } from '../../types';
import { Button } from '../ui/button';
import { Input } from '../ui/input';

export interface ReconcileModalProps {
  ipc: IpcBridge;
  account: AccountWithBalance;
  currencyCode: string;
  onClose: () => void;
  onCompleted: () => void | Promise<void>;
}

export function ReconcileModal({
  ipc,
  account,
  currencyCode,
  onClose,
  onCompleted,
}: ReconcileModalProps) {
  const [statementDate, setStatementDate] = useState(todayIsoDate());
  const [statementBalance, setStatementBalance] = useState(
    minorToDecimalString(account.balanceMinor),
  );
  const [preview, setPreview] = useState<ReconcilePreview | null>(null);
  const [outcome, setOutcome] = useState<ReconcileOutcome | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const reqRef = useRef(0);

  const loadPreview = useCallback(
    async (date: string, balanceStr: string) => {
      const minor = parseMoneyToMinor(balanceStr);
      if (minor === null) {
        setError('Enter a valid statement balance (e.g. 1234.56 or -450.00 for a card owed balance)');
        return;
      }
      if (!date) {
        setError('Statement date is required');
        return;
      }
      const req = ++reqRef.current;
      try {
        const p = await ipc.getReconcilePreview(account.id, date, minor);
        if (req === reqRef.current) {
          setPreview(p);
          setError(null);
        }
      } catch (err) {
        if (req === reqRef.current) setError(formatIpcError(err));
      }
    },
    [ipc, account.id],
  );

  const initialRef = useRef({ date: statementDate, balance: statementBalance });
  useEffect(() => {
    void loadPreview(initialRef.current.date, initialRef.current.balance);
  }, [loadPreview]);

  const handleFinish = async (createAdjustment: boolean) => {
    const minor = parseMoneyToMinor(statementBalance);
    if (minor === null || !statementDate) {
      setError('Enter a valid statement date and balance');
      return;
    }
    setBusy(true);
    try {
      const res = await ipc.reconcileAccount(account.id, statementDate, minor, createAdjustment);
      setOutcome(res);
      if (res.completed) {
        setMessage(
          `Reconciled ${res.reconciledCount} transaction${res.reconciledCount === 1 ? '' : 's'} as of ${res.statementDate}.`,
        );
        await onCompleted();
      } else {
        setMessage(
          'Balance difference changed before finishing. Review the updated preview and confirm an adjustment.',
        );
      }
      await loadPreview(statementDate, statementBalance);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUnreconcileAll = async () => {
    setBusy(true);
    try {
      const count = await ipc.unreconcileAccount(account.id);
      setOutcome(null);
      setMessage(`Unreconciled ${count} transaction${count === 1 ? '' : 's'} on this account.`);
      await onCompleted();
      await loadPreview(statementDate, statementBalance);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  };

  const diff = preview?.differenceMinor ?? 0;

  return (
    <div className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/50 p-4">
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Reconcile account"
        className="animate-modal-in max-h-[90vh] w-full max-w-xl overflow-y-auto rounded-2xl border border-slate-200 bg-white p-6 shadow-xl dark:border-slate-800 dark:bg-slate-900"
      >
        <div className="flex items-start justify-between gap-4">
          <div>
            <h2 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
              Reconcile account
            </h2>
            <p className="text-sm text-slate-500 dark:text-slate-400">
              {account.name} · current working balance{' '}
              {formatMoneyMinor(account.balanceMinor, currencyCode)}
            </p>
          </div>
          <Button size="sm" variant="ghost" onClick={onClose} aria-label="Close reconciliation">
            ✕
          </Button>
        </div>

        <div className="mt-5 space-y-4">
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
              Statement date
              <Input
                type="date"
                className="mt-1"
                value={statementDate}
                onChange={(e) => setStatementDate(e.target.value)}
              />
            </label>
            <label className="block text-xs font-medium text-slate-700 dark:text-slate-300">
              Statement balance
              <Input
                className="mt-1"
                value={statementBalance}
                onChange={(e) => setStatementBalance(e.target.value)}
                placeholder="0.00"
              />
            </label>
          </div>
          {account.type === 'credit_card' && (
            <p className="text-xs text-slate-500 dark:text-slate-400">
              For credit cards, enter the balance owed as a negative number (e.g. -450.00 for $450.00
              due).
            </p>
          )}

          <div>
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              onClick={() => void loadPreview(statementDate, statementBalance)}
            >
              Preview reconciliation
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

          {preview && (
            <div className="space-y-4 rounded-xl border border-slate-200 p-4 dark:border-slate-800">
              <dl className="grid grid-cols-2 gap-x-6 gap-y-3 text-sm">
                <dt className="text-slate-500 dark:text-slate-400">Cleared balance</dt>
                <dd className="text-right font-medium text-slate-900 dark:text-slate-100">
                  {formatMoneyMinor(preview.clearedBalanceMinor, currencyCode)}
                </dd>
                <dt className="text-slate-500 dark:text-slate-400">Working balance</dt>
                <dd className="text-right font-medium text-slate-900 dark:text-slate-100">
                  {formatMoneyMinor(preview.workingBalanceMinor, currencyCode)}
                </dd>
                <dt className="text-slate-500 dark:text-slate-400">Statement target</dt>
                <dd className="text-right font-medium text-slate-900 dark:text-slate-100">
                  {formatMoneyMinor(preview.statementBalanceMinor, currencyCode)}
                </dd>
                <dt className="font-semibold text-slate-700 dark:text-slate-200">Difference</dt>
                <dd
                  data-testid="reconcile-difference"
                  className={`text-right text-base font-semibold ${
                    preview.differenceMinor === 0
                      ? 'text-emerald-600 dark:text-emerald-400'
                      : 'text-amber-600 dark:text-amber-400'
                  }`}
                >
                  {formatMoneyMinor(preview.differenceMinor, currencyCode, true)}
                </dd>
              </dl>

              {diff !== 0 ? (
                <div className="rounded-lg bg-amber-50 p-3 text-xs text-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
                  <p className="font-semibold">Statement balance differs from cleared balance.</p>
                  <p className="mt-1">
                    {account.type === 'credit_card'
                      ? 'For a credit card, any non-zero reconciliation difference is categorized to Uncategorized.'
                      : diff > 0
                        ? 'On a cash account, a positive difference is categorized as income (Ready to Assign).'
                        : 'On a cash account, a negative difference is categorized to Uncategorized.'}
                  </p>
                </div>
              ) : (
                <p className="rounded-lg bg-emerald-50 p-3 text-xs text-emerald-800 dark:bg-emerald-950/40 dark:text-emerald-200">
                  Balances match. Finishing will lock all cleared transactions up to the statement
                  date as reconciled.
                </p>
              )}

              <div>
                <h3 className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                  Uncleared transactions up to statement date ({preview.unclearedTransactions.length})
                </h3>
                {preview.unclearedTransactions.length === 0 ? (
                  <p className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                    No uncleared transactions in this range.
                  </p>
                ) : (
                  <ul className="mt-2 divide-y divide-slate-100 text-xs dark:divide-slate-800">
                    {preview.unclearedTransactions.map((t) => (
                      <li key={t.id} className="flex items-center justify-between py-1.5">
                        <span className="text-slate-700 dark:text-slate-300">
                          {t.postedDate} · {t.rawPayee || t.memo || 'Transaction'}
                        </span>
                        <span className="font-medium text-slate-900 dark:text-slate-100">
                          {formatMoneyMinor(t.amountMinor, currencyCode, true)}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
          )}

          {message && (
            <div
              role="status"
              className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950/50 dark:text-emerald-200"
            >
              {message}
              {outcome?.completed && outcome.adjustmentTransactionId && (
                <span className="block text-xs">A reconciliation adjustment transaction was created.</span>
              )}
            </div>
          )}
        </div>

        <div className="mt-6 flex flex-wrap items-center justify-between gap-2 border-t border-slate-100 pt-4 dark:border-slate-800">
          <div className="flex flex-wrap gap-2">
            {diff !== 0 ? (
              <Button disabled={busy} onClick={() => void handleFinish(true)}>
                Create adjustment &amp; finish reconciliation
              </Button>
            ) : (
              <Button disabled={busy || !preview} onClick={() => void handleFinish(false)}>
                Finish reconciliation
              </Button>
            )}
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              onClick={() => void handleUnreconcileAll()}
            >
              Unreconcile all
            </Button>
          </div>
          <Button size="sm" variant="ghost" onClick={onClose}>
            Close
          </Button>
        </div>
      </div>
    </div>
  );
}
