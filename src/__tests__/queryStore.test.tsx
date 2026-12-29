import { describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import { MockIpc } from '../lib/mockIpc';
import { QueryStore, queryStoreFor, useQuery } from '../lib/queryStore';
import { WorkspaceProvider, type Workspace } from '../lib/workspace';
import type { IpcBridge } from '../lib/ipc';

function workspace(ipc: IpcBridge): Workspace {
  return {
    ipc,
    budgetId: 'budget-1',
    currencyCode: 'USD',
    activeBudget: null,
    navigate: () => {},
  };
}

describe('QueryStore', () => {
  it('scopes stores and subscriptions per IpcBridge', () => {
    const a = new MockIpc();
    const b = new MockIpc();
    expect(queryStoreFor(a)).not.toBe(queryStoreFor(b));
    expect(queryStoreFor(a)).toBe(queryStoreFor(a));

    const storeA = queryStoreFor(a);
    const storeB = queryStoreFor(b);
    const listener = vi.fn();
    storeA.subscribeDomain('transactions', listener);

    storeB.invalidate('transactions', 'accounts');
    expect(storeA.getRevision('transactions')).toBe(0);
    expect(storeB.getRevision('transactions')).toBe(1);
    expect(listener).not.toHaveBeenCalled();

    storeA.invalidate('transactions');
    expect(storeA.getRevision('transactions')).toBe(1);
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it('returns stable snapshots until the cached value changes', () => {
    const store = new QueryStore(new MockIpc());
    const first = store.read<string>('key');
    expect(store.read<string>('key')).toBe(first);

    store.set('key', 'categories', ['Groceries']);
    const second = store.read<string[]>('key');
    expect(second).not.toBe(first);
    expect(second.data).toEqual(['Groceries']);
    expect(store.read<string[]>('key')).toBe(second);

    // Invalidating domains does not allocate a new snapshot for an untouched key.
    store.invalidate('transactions');
    expect(store.read<string[]>('key')).toBe(second);
  });

  it('deduplicates concurrent loads of the same key', async () => {
    const store = new QueryStore(new MockIpc());
    let resolveLoad: (value: string[]) => void = () => {};
    const fetcher = vi.fn(
      () =>
        new Promise<string[]>((resolve) => {
          resolveLoad = resolve;
        }),
    );

    const p1 = store.load('shared', 'categories', fetcher);
    const p2 = store.load('shared', 'categories', fetcher);
    expect(p2).toBe(p1);
    expect(fetcher).toHaveBeenCalledTimes(1);
    expect(store.read<string[]>('shared').loading).toBe(true);

    resolveLoad(['Groceries']);
    await p1;
    expect(store.read<string[]>('shared')).toMatchObject({
      data: ['Groceries'],
      error: null,
      loading: false,
    });
  });

  it('refetches mounted useQuery consumers after domain invalidation', async () => {
    const ipc = new MockIpc();
    let calls = 0;
    let resolveLoad: (value: string) => void = () => {};
    const loader = vi.fn(() => {
      calls += 1;
      return new Promise<string>((resolve) => {
        resolveLoad = resolve;
      });
    });

    function Probe({ testId }: { testId: string }) {
      const q = useQuery<string>('categories', 'shared-hook-key', () => loader());
      return <span data-testid={testId}>{q.data ?? 'loading'}</span>;
    }

    render(
      <WorkspaceProvider value={workspace(ipc)}>
        <Probe testId="probe-a" />
        <Probe testId="probe-b" />
      </WorkspaceProvider>,
    );

    await waitFor(() => expect(calls).toBe(1));
    resolveLoad('loaded');
    await waitFor(() => {
      expect(screen.getByTestId('probe-a')).toHaveTextContent('loaded');
      expect(screen.getByTestId('probe-b')).toHaveTextContent('loaded');
    });

    queryStoreFor(ipc).invalidate('categories');
    await waitFor(() => expect(calls).toBe(2));
    resolveLoad('reloaded');
    await waitFor(() => expect(screen.getByTestId('probe-a')).toHaveTextContent('reloaded'));
  });
});
