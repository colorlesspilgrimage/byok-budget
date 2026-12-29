import { useCallback, useEffect, useState } from 'react';
import { Undo2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type { ChangeBatch } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { invalidateDomains } from '../../lib/actions';
import { useDomainVersion } from '../../lib/queryStore';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

export interface UndoHistoryPanelProps {
  ipc?: IpcBridge;
  budgetId?: string;
  onChanged?: () => void | Promise<void>;
}

export function UndoHistoryPanel({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  onChanged,
}: UndoHistoryPanelProps) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const version = useDomainVersion(['transactions'], ipc);
  const [batches, setBatches] = useState<ChangeBatch[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const list = await ipc.listChangeBatches(budgetId, 50);
      setBatches(list);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setLoading(false);
    }
  }, [ipc, budgetId]);

  useEffect(() => {
    void load();
  }, [load, version]);

  const handleUndo = async (batchId: string | null, key: string) => {
    setBusyId(key);
    try {
      await ipc.undoChangeBatch(budgetId, batchId);
      setError(null);
      invalidateDomains(ipc, 'transactions', 'budgetMonth', 'accounts', 'categories', 'goals');
      await onChanged?.();
      await load();
    } catch (err) {
      const code =
        err && typeof err === 'object' && 'code' in err
          ? String((err as { code: unknown }).code)
          : null;
      setError(`${code === 'undo_conflict' ? 'Undo conflict: ' : ''}${formatIpcError(err)}`);
    } finally {
      setBusyId(null);
    }
  };

  const hasActive = batches.some((b) => b.undoneAt === null);

  return (
    <Card>
      <CardHeader
        title="Undo history"
        description="Recent changes for this budget. Undo restores affected rows when nothing later overlapped."
        action={
          <div className="flex gap-2">
            <Button size="sm" variant="secondary" onClick={() => void load()}>
              Refresh
            </Button>
            <Button
              size="sm"
              disabled={!hasActive || busyId !== null}
              onClick={() => void handleUndo(null, '__latest__')}
            >
              <Undo2 className="h-3.5 w-3.5" aria-hidden="true" />
              Undo last change
            </Button>
          </div>
        }
      />
      <CardContent>
        {error && (
          <div
            role="alert"
            className="mb-4 rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
          >
            {error}
          </div>
        )}
        {loading ? (
          <p className="text-sm text-slate-500 dark:text-slate-400">Loading change history…</p>
        ) : batches.length === 0 ? (
          <p className="text-sm text-slate-500 dark:text-slate-400">No changes recorded yet.</p>
        ) : (
          <ul className="divide-y divide-slate-100 dark:divide-slate-800">
            {batches.map((b) => {
              const undone = b.undoneAt !== null;
              return (
                <li
                  key={b.id}
                  data-batch-id={b.id}
                  className="flex flex-wrap items-center justify-between gap-3 py-2.5"
                >
                  <div className="min-w-0">
                    <p className="text-sm font-medium text-slate-800 dark:text-slate-100">
                      {b.description || 'Change'}
                    </p>
                    <p className="text-xs text-slate-500 dark:text-slate-400">
                      {new Date(b.appliedAt).toLocaleString()} · rev {b.appliedRevision}
                    </p>
                  </div>
                  <div className="flex items-center gap-2">
                    <Badge variant={undone ? 'neutral' : 'success'}>{undone ? 'Undone' : 'Active'}</Badge>
                    {!undone && (
                      <Button
                        size="sm"
                        variant="secondary"
                        title={`Undo ${b.description}`}
                        disabled={busyId !== null}
                        onClick={() => void handleUndo(b.id, b.id)}
                      >
                        Undo
                      </Button>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </CardContent>
    </Card>
  );
}
