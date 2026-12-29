import { useEffect, useState } from 'react';
import type { Account, PrivacyScopeView } from '../../../types';
import type { IpcBridge } from '../../../lib/ipc';
import { formatIpcError } from '../../../lib/ipc';

export function PrivacyScopePanel({
  ipc,
  providerId,
  accounts,
}: {
  ipc: IpcBridge;
  providerId: string;
  accounts: Account[];
}) {
  const [scope, setScope] = useState<PrivacyScopeView | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    ipc
      .aiGetPrivacyScopes(providerId)
      .then((s) => {
        if (!cancelled) setScope(s);
      })
      .catch((err) => {
        if (!cancelled) setError(formatIpcError(err));
      });
    return () => {
      cancelled = true;
    };
  }, [ipc, providerId]);

  async function save(next: PrivacyScopeView) {
    setScope(next);
    try {
      const saved = await ipc.aiSetPrivacyScopes(next);
      setScope(saved);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  if (!scope) {
    return <p className="text-xs text-slate-500 dark:text-slate-400">Loading privacy scope…</p>;
  }

  return (
    <div className="space-y-3 rounded-lg border border-slate-200 p-4 dark:border-slate-800">
      {error && (
        <p role="alert" className="text-xs text-red-600 dark:text-red-400">
          {error}
        </p>
      )}
      <fieldset className="space-y-1.5">
        <legend className="text-xs font-semibold uppercase text-slate-500 dark:text-slate-400">
          Exclude accounts from AI context
        </legend>
        {accounts.length === 0 && (
          <p className="text-xs text-slate-400">No accounts in this budget yet.</p>
        )}
        {accounts.map((a) => (
          <label key={a.id} className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
            <input
              type="checkbox"
              checked={scope.excludedAccountIds.includes(a.id)}
              onChange={(e) => {
                const set = new Set(scope.excludedAccountIds);
                if (e.target.checked) set.add(a.id);
                else set.delete(a.id);
                void save({ ...scope, excludedAccountIds: Array.from(set) });
              }}
            />
            {a.name}
          </label>
        ))}
      </fieldset>
      <div className="flex flex-wrap gap-6">
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.includeRealMerchants}
            onChange={(e) => void save({ ...scope, includeRealMerchants: e.target.checked })}
          />
          Include real merchants
        </label>
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.includeMemosCategorize}
            onChange={(e) => void save({ ...scope, includeMemosCategorize: e.target.checked })}
          />
          Include memos in categorization
        </label>
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.includeMemosChat ?? false}
            onChange={(e) => void save({ ...scope, includeMemosChat: e.target.checked })}
          />
          Include memos in AI Chat
        </label>
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.roundAmounts}
            onChange={(e) => void save({ ...scope, roundAmounts: e.target.checked })}
          />
          Round amounts
        </label>
      </div>
    </div>
  );
}
