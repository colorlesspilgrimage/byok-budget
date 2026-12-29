import { useCallback, useEffect, useMemo, useRef, useSyncExternalStore } from 'react';
import type { IpcBridge } from './ipc';
import { formatIpcError } from './ipc';
import { useOptionalWorkspace } from './workspace';

export type Domain =
  | 'budgets'
  | 'accounts'
  | 'categories'
  | 'transactions'
  | 'budgetMonth'
  | 'goals'
  | 'banks'
  | 'ai'
  | 'settings';

const REVALIDATE_DOMAINS: Domain[] = [
  'transactions',
  'categories',
  'goals',
  'budgetMonth',
  'accounts',
  'banks',
  'ai',
];

export interface QuerySnapshot<T> {
  data: T | undefined;
  error: string | null;
  loading: boolean;
  updatedAt: number;
}

interface Entry {
  data: unknown;
  error: string | null;
  loading: boolean;
  updatedAt: number;
  snapshot: QuerySnapshot<unknown>;
  loadedRevision: number;
  listeners: Set<() => void>;
}

const EMPTY_SNAPSHOT: QuerySnapshot<never> = { data: undefined, error: null, loading: false, updatedAt: 0 };
const NOOP = () => {};

/**
 * Tiny dependency-free query/invalidation cache scoped to one IpcBridge.
 * Snapshots are cached objects replaced only when their fields actually change,
 * which is required for useSyncExternalStore stability.
 */
export class QueryStore {
  private readonly revisions = new Map<Domain, number>();
  private readonly domainListeners = new Map<Domain, Set<() => void>>();
  private readonly entries = new Map<string, Entry>();
  private readonly inflight = new Map<string, Promise<void>>();
  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private pollUsers = 0;
  private pollIntervalMs = 12000;

  constructor(private readonly ipc: IpcBridge) {
    void this.ipc;
  }

  getRevision(domain: Domain): number {
    return this.revisions.get(domain) ?? 0;
  }

  subscribeDomain(domain: Domain, listener: () => void): () => void {
    let set = this.domainListeners.get(domain);
    if (!set) {
      set = new Set();
      this.domainListeners.set(domain, set);
    }
    set.add(listener);
    return () => {
      set?.delete(listener);
    };
  }

  subscribeKey(key: string, listener: () => void): () => void {
    const entry = this.ensureEntry(key);
    entry.listeners.add(listener);
    return () => {
      entry.listeners.delete(listener);
    };
  }

  read<T>(key: string): QuerySnapshot<T> {
    return this.ensureEntry(key).snapshot as QuerySnapshot<T>;
  }

  /** Loads a key unless it was already loaded at the supplied domain revision. Deduplicates in-flight loads. */
  loadIfStale<T>(
    key: string,
    domain: Domain,
    revision: number,
    fetcher: () => Promise<T>,
  ): Promise<void> {
    const entry = this.ensureEntry(key);
    if (entry.loadedRevision === revision && entry.updatedAt > 0) return Promise.resolve();
    return this.runLoad(key, domain, fetcher);
  }

  /** Forces a load for the key (used by refetch()/manual actions). */
  load<T>(key: string, domain: Domain, fetcher: () => Promise<T>): Promise<void> {
    return this.runLoad(key, domain, fetcher);
  }

  private runLoad<T>(key: string, domain: Domain, fetcher: () => Promise<T>): Promise<void> {
    const existing = this.inflight.get(key);
    if (existing) return existing;
    const entry = this.ensureEntry(key);
    const revisionAtStart = this.getRevision(domain);
    this.updateEntry(key, entry, { ...this.fields(entry), loading: true });
    const promise = (async () => {
      try {
        const data = await fetcher();
        const fresh = this.ensureEntry(key);
        fresh.loadedRevision = revisionAtStart;
        this.updateEntry(key, fresh, {
          data,
          error: null,
          loading: false,
          updatedAt: Date.now(),
        });
      } catch (err) {
        const fresh = this.ensureEntry(key);
        fresh.loadedRevision = revisionAtStart;
        this.updateEntry(key, fresh, {
          ...this.fields(fresh),
          error: formatIpcError(err),
          loading: false,
          updatedAt: Date.now(),
        });
      } finally {
        this.inflight.delete(key);
      }
    })();
    this.inflight.set(key, promise);
    return promise;
  }

  /** Write-through cache update (e.g. a mutation response already contains fresh data). */
  set<T>(key: string, domain: Domain, data: T): void {
    const entry = this.ensureEntry(key);
    entry.loadedRevision = this.getRevision(domain);
    this.updateEntry(key, entry, { data, error: null, loading: false, updatedAt: Date.now() });
  }

  /** Bumps domain revisions and notifies mounted consumers so their queries reload. */
  invalidate(...domains: Domain[]): void {
    const touched = new Set<Domain>();
    for (const domain of domains) {
      this.revisions.set(domain, this.getRevision(domain) + 1);
      touched.add(domain);
    }
    for (const domain of touched) {
      const listeners = this.domainListeners.get(domain);
      if (!listeners) continue;
      for (const listener of Array.from(listeners)) listener();
    }
  }

  /** Marks matching cached keys stale and notifies their subscribers. */
  invalidateWhere(predicate: (key: string) => boolean): void {
    for (const [key, entry] of this.entries) {
      if (!predicate(key)) continue;
      entry.loadedRevision = -1;
      this.notifyEntry(entry);
    }
  }

  /** Revalidates data that background Rust jobs can change without a UI event. */
  revalidate(): void {
    this.invalidate(...REVALIDATE_DOMAINS);
  }

  /** One shared revalidation timer per store instead of per-screen polling. */
  startRevalidation(intervalMs = 12000): () => void {
    this.pollUsers += 1;
    this.pollIntervalMs = intervalMs;
    if (!this.pollTimer) {
      this.pollTimer = setInterval(() => this.revalidate(), this.pollIntervalMs);
    }
    let stopped = false;
    return () => {
      if (stopped) return;
      stopped = true;
      this.pollUsers = Math.max(0, this.pollUsers - 1);
      if (this.pollUsers === 0 && this.pollTimer) {
        clearInterval(this.pollTimer);
        this.pollTimer = null;
      }
    };
  }

  private ensureEntry(key: string): Entry {
    const found = this.entries.get(key);
    if (found) return found;
    const snapshot: QuerySnapshot<unknown> = {
      data: undefined,
      error: null,
      loading: false,
      updatedAt: 0,
    };
    const entry: Entry = {
      data: undefined,
      error: null,
      loading: false,
      updatedAt: 0,
      snapshot,
      loadedRevision: -1,
      listeners: new Set(),
    };
    this.entries.set(key, entry);
    return entry;
  }

  private fields(entry: Entry) {
    return { data: entry.data, error: entry.error, loading: entry.loading, updatedAt: entry.updatedAt };
  }

  private updateEntry(key: string, entry: Entry, next: QuerySnapshot<unknown>): void {
    entry.data = next.data;
    entry.error = next.error;
    entry.loading = next.loading;
    entry.updatedAt = next.updatedAt;
    entry.snapshot = {
      data: next.data,
      error: next.error,
      loading: next.loading,
      updatedAt: next.updatedAt,
    };
    this.notifyEntry(entry);
    void key;
  }

  private notifyEntry(entry: Entry): void {
    for (const listener of Array.from(entry.listeners)) listener();
  }
}

const stores = new WeakMap<IpcBridge, QueryStore>();

export function queryStoreFor(ipc: IpcBridge): QueryStore {
  let store = stores.get(ipc);
  if (!store) {
    store = new QueryStore(ipc);
    stores.set(ipc, store);
  }
  return store;
}

/** Subscribes to a set of domain revisions; bumps whenever any listed domain is invalidated. */
export function useDomainVersion(domains: Domain[], ipcOverride?: IpcBridge): number {
  const ws = useOptionalWorkspace();
  const ipc = ipcOverride ?? ws?.ipc;
  const store = useMemo(() => (ipc ? queryStoreFor(ipc) : null), [ipc]);
  const key = domains.join('|');
  const stableDomains = useMemo(() => key.split('|').filter(Boolean) as Domain[], [key]);
  const subscribe = useCallback(
    (cb: () => void) => {
      if (!store) return NOOP;
      const unsubs = stableDomains.map((domain) => store.subscribeDomain(domain, cb));
      return () => {
        for (const unsub of unsubs) unsub();
      };
    },
    [store, stableDomains],
  );
  const getSnapshot = useCallback(() => {
    if (!store) return 0;
    let total = 0;
    for (const domain of stableDomains) total += store.getRevision(domain);
    return total;
  }, [store, stableDomains]);
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

export interface UseQueryOptions {
  enabled?: boolean;
  ipc?: IpcBridge;
}

export interface UseQueryResult<T> extends QuerySnapshot<T> {
  refetch: () => void;
}

/**
 * Deduplicated shared read keyed by `key`. Re-runs automatically when its domain is invalidated.
 */
export function useQuery<T>(
  domain: Domain,
  key: string,
  load: (ipc: IpcBridge) => Promise<T>,
  options: UseQueryOptions = {},
): UseQueryResult<T> {
  const ws = useOptionalWorkspace();
  const ipc = options.ipc ?? ws?.ipc;
  const enabled = options.enabled ?? true;
  const store = useMemo(() => (ipc ? queryStoreFor(ipc) : null), [ipc]);
  const version = useDomainVersion([domain], ipc);
  const subscribe = useCallback(
    (cb: () => void) => (store ? store.subscribeKey(key, cb) : NOOP),
    [store, key],
  );
  const getSnapshot = useCallback(
    () => (store ? store.read<T>(key) : (EMPTY_SNAPSHOT as QuerySnapshot<T>)),
    [store, key],
  );
  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  const loadRef = useRef(load);
  loadRef.current = load;

  useEffect(() => {
    if (!store || !ipc || !enabled) return;
    void store.loadIfStale(key, domain, version, () => loadRef.current(ipc));
  }, [store, ipc, enabled, key, domain, version]);

  const refetch = useCallback(() => {
    if (!store || !ipc || !enabled) return;
    void store.load(key, domain, () => loadRef.current(ipc));
  }, [store, ipc, enabled, key, domain]);

  return { ...snap, refetch };
}
