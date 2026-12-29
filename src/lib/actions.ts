import type { IpcBridge } from './ipc';
import { queryStoreFor, type Domain } from './queryStore';

/** Invalidate cache domains after a mutation. */
export function invalidateDomains(ipc: IpcBridge, ...domains: Domain[]): void {
  queryStoreFor(ipc).invalidate(...domains);
}

/**
 * Mutation side-effect helper: invalidates affected domains on the shared store and
 * still calls a legacy `onDataChanged` callback (keeps existing spies/legacy callers working
 * even though App no longer threads refresh counters or callbacks).
 */
export async function notifyChanged(
  ipc: IpcBridge,
  domains: Domain[],
  onDataChanged?: () => void | Promise<void>,
): Promise<void> {
  queryStoreFor(ipc).invalidate(...domains);
  await onDataChanged?.();
}

/** Invalidate every data domain (after budget-wide changes such as undo or budget switch). */
export function refreshAllData(ipc: IpcBridge): void {
  queryStoreFor(ipc).invalidate(
    'budgets',
    'accounts',
    'categories',
    'transactions',
    'budgetMonth',
    'goals',
    'banks',
    'ai',
    'settings',
  );
}
