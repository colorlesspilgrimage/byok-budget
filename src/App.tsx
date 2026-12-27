import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { Database, Lock, Moon, Plus, ShieldCheck, Sun } from 'lucide-react';
import type { IpcBridge } from './lib/ipc';
import { formatIpcError, getDefaultIpc } from './lib/ipc';
import type { AppHealth, Budget } from './types';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { Card, CardContent, CardHeader } from './components/ui/card';
import { Input, Select } from './components/ui/input';
import { Sidebar, type TabId } from './components/Sidebar';
import { SettingsPage } from './components/SettingsPage';

const TAB_TITLES: Record<TabId, string> = {
  budget: 'Budget',
  transactions: 'Transactions',
  accounts: 'Accounts',
  reports: 'Reports',
  settings: 'Settings',
};

export function App({ ipc = getDefaultIpc() }: { ipc?: IpcBridge }) {
  const [activeTab, setActiveTab] = useState<TabId>('budget');
  const [dark, setDark] = useState<boolean>(() => {
    try {
      return localStorage.getItem('byok-theme') === 'dark';
    } catch {
      return false;
    }
  });
  const [budgets, setBudgets] = useState<Budget[]>([]);
  const [activeBudgetId, setActiveBudgetId] = useState<string>('');
  const [health, setHealth] = useState<AppHealth | null>(null);
  const [healthError, setHealthError] = useState<string | null>(null);
  const [budgetError, setBudgetError] = useState<string | null>(null);

  useEffect(() => {
    document.documentElement.classList.toggle('dark', dark);
    try {
      localStorage.setItem('byok-theme', dark ? 'dark' : 'light');
    } catch {
      // ignore storage errors in private contexts
    }
  }, [dark]);

  const refreshHealth = useCallback(async () => {
    try {
      const h = await ipc.getAppHealth();
      setHealth(h);
      setHealthError(null);
    } catch (err) {
      setHealthError(formatIpcError(err));
    }
  }, [ipc]);

  const refreshBudgets = useCallback(async () => {
    try {
      const list = await ipc.listBudgets();
      setBudgets(list);
      setActiveBudgetId((current) =>
        list.some((b) => b.id === current) ? current : (list[0]?.id ?? ''),
      );
      setBudgetError(null);
    } catch (err) {
      setBudgetError(formatIpcError(err));
    }
  }, [ipc]);

  useEffect(() => {
    void refreshHealth();
    void refreshBudgets();
  }, [refreshHealth, refreshBudgets]);

  const activeBudget = budgets.find((b) => b.id === activeBudgetId) ?? null;

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-white text-slate-900 dark:bg-slate-950 dark:text-slate-100">
      <Sidebar activeTab={activeTab} onSelect={setActiveTab} />

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-200 px-6 py-3 dark:border-slate-800">
          <div className="flex items-center gap-3">
            <span className="text-xs font-medium uppercase tracking-wide text-slate-400">
              {TAB_TITLES[activeTab]}
            </span>
            <label htmlFor="budget-selector" className="sr-only">
              Active budget
            </label>
            <select
              id="budget-selector"
              aria-label="Active budget"
              value={activeBudgetId}
              onChange={(e) => setActiveBudgetId(e.target.value)}
              className="rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-sm font-medium dark:border-slate-700 dark:bg-slate-900"
            >
              {budgets.length === 0 && <option value="">No budgets yet</option>}
              {budgets.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
            {activeBudget && <Badge variant="accent">{activeBudget.currencyCode}</Badge>}
          </div>

          <button
            type="button"
            onClick={() => setDark((d) => !d)}
            aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}
            className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-900 cursor-pointer"
          >
            {dark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
            {dark ? 'Light' : 'Dark'}
          </button>
        </header>

        <main className="flex-1 overflow-y-auto bg-slate-50/70 p-6 dark:bg-slate-950">
          {activeTab === 'budget' && (
            <BudgetOverview
              budget={activeBudget}
              budgetCount={budgets.length}
              error={budgetError}
              onCreateBudget={async (name, currency) => {
                const created = await ipc.createBudget(name, currency);
                await refreshBudgets();
                setActiveBudgetId(created.id);
              }}
            />
          )}

          {activeTab === 'transactions' && (
            <MilestonePlaceholder
              title="Transactions"
              milestone="Arrives in Milestone M1 & M2"
              description="Manual ledger entries, splits, linked transfers, and reconciliation land in M1. CSV import, dedupe, and rules land in M2."
            />
          )}
          {activeTab === 'accounts' && (
            <MilestonePlaceholder
              title="Accounts"
              milestone="Arrives in Milestone M1"
              description="On-budget and off-budget account balances, credit-card liability tracking, and Plaid account linking (M5) build on the ledger schema arriving in M1."
            />
          )}
          {activeTab === 'reports' && (
            <MilestonePlaceholder
              title="Reports"
              milestone="Arrives in Milestone M4"
              description="Budget-vs-actual and spending reports are computed deterministically by Rust from envelope data (M1) and visualized once the ledger is live."
            />
          )}

          {activeTab === 'settings' && (
            <SettingsPage
              ipc={ipc}
              health={health}
              healthError={healthError}
              onRefreshHealth={refreshHealth}
            />
          )}
        </main>
      </div>
    </div>
  );
}

function BudgetOverview({
  budget,
  budgetCount,
  error,
  onCreateBudget,
}: {
  budget: Budget | null;
  budgetCount: number;
  error: string | null;
  onCreateBudget: (name: string, currency: string) => Promise<void>;
}) {
  return (
    <div className="mx-auto max-w-3xl space-y-6">
      <div>
        <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">
          {budget ? budget.name : 'Budget'}
        </h1>
        <p className="text-sm text-slate-500 dark:text-slate-400">
          Milestone M0 foundation — local SQLite persistence, budgets table, and OS secret storage.
        </p>
      </div>

      {error && (
        <div role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
          {error}
        </div>
      )}

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <Card>
          <CardContent className="flex items-start gap-3">
            <Database className="mt-0.5 h-5 w-5 text-teal-600" aria-hidden="true" />
            <div>
              <div className="text-xs text-slate-500 dark:text-slate-400">Budgets in DB</div>
              <div className="text-lg font-semibold">{budgetCount}</div>
            </div>
          </CardContent>
        </Card>
        <Card>
          <CardContent className="flex items-start gap-3">
            <ShieldCheck className="mt-0.5 h-5 w-5 text-emerald-600" aria-hidden="true" />
            <div>
              <div className="text-xs text-slate-500 dark:text-slate-400">Storage safety</div>
              <div className="text-lg font-semibold">WAL · FK · 0600</div>
            </div>
          </CardContent>
        </Card>
        <Card>
          <CardContent className="flex items-start gap-3">
            <Lock className="mt-0.5 h-5 w-5 text-indigo-500" aria-hidden="true" />
            <div>
              <div className="text-xs text-slate-500 dark:text-slate-400">Secret boundary</div>
              <div className="text-lg font-semibold">Rust-only</div>
            </div>
          </CardContent>
        </Card>
      </div>

      <Card>
        <CardHeader
          title="Envelope budget grid"
          action={<Badge>Arrives in Milestone M1</Badge>}
          description="Deterministic envelope Available, Ready to Assign, credit-card envelopes, and month rollover are specified in docs/ACCOUNTING.md and implemented in M1."
        />
        <CardContent className="text-sm text-slate-600 dark:text-slate-300">
          {budget ? (
            <p>
              Active budget <strong>{budget.name}</strong> ({budget.currencyCode}) is persisted in
              SQLite. Use the selector above to switch between budgets, or create another below.
            </p>
          ) : (
            <p>Create your first budget below to get started.</p>
          )}
        </CardContent>
      </Card>

      <NewBudgetCard onCreate={onCreateBudget} />
    </div>
  );
}

const CURRENCIES = ['USD', 'EUR', 'GBP', 'CAD', 'AUD', 'JPY'];

function NewBudgetCard({
  onCreate,
}: {
  onCreate: (name: string, currency: string) => Promise<void>;
}) {
  const [name, setName] = useState('');
  const [currency, setCurrency] = useState('USD');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault()
    setError(null);
    setBusy(true);
    try {
      await onCreate(name, currency);
      setName('');
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <CardHeader title="Create budget" />
      <CardContent>
        <form onSubmit={(e) => void submit(e)} className="flex flex-wrap items-end gap-3">
          <div className="min-w-48 flex-1">
            <label htmlFor="new-budget-name" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
              Budget name
            </label>
            <Input
              id="new-budget-name"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="e.g. Household"
              maxLength={100}
            />
          </div>
          <div>
            <label htmlFor="new-budget-currency" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
              Currency
            </label>
            <Select
              id="new-budget-currency"
              value={currency}
              onChange={(e) => setCurrency(e.target.value)}
            >
              {CURRENCIES.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </Select>
          </div>
          <Button type="submit" disabled={busy || !name.trim()}>
            <Plus className="h-4 w-4" aria-hidden="true" /> Create
          </Button>
        </form>
        {error && (
          <p role="alert" className="mt-3 text-sm text-red-600 dark:text-red-400">
            {error}
          </p>
        )}
      </CardContent>
    </Card>
  );
}

function MilestonePlaceholder({
  title,
  milestone,
  description,
}: {
  title: string;
  milestone: string;
  description: string;
}) {
  return (
    <div className="mx-auto max-w-xl py-16 text-center">
      <Badge variant="accent" className="mb-4">
        {milestone}
      </Badge>
      <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">{title}</h1>
      <p className="mt-3 text-sm leading-relaxed text-slate-500 dark:text-slate-400">{description}</p>
    </div>
  );
}

export default App;
