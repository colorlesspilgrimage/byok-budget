import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { History, Moon, Plus, Sun } from 'lucide-react';
import type { IpcBridge } from './lib/ipc';
import { formatIpcError, getDefaultIpc } from './lib/ipc';
import { isDemoBudget, type AppHealth, type Budget } from './types';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { Card, CardContent, CardHeader } from './components/ui/card';
import { Input, Select } from './components/ui/input';
import { Sidebar, type TabId } from './components/Sidebar';
import { SettingsPage } from './components/SettingsPage';
import { BanksPage } from './components/plaid/BanksPage';
import { GoalsBillsPage } from './components/goals/GoalsBillsPage';
import { BudgetGrid } from './components/budget/BudgetGrid';
import { AccountsView } from './components/ledger/AccountsView';
import { TransactionsView } from './components/ledger/TransactionsView';
import { UndoHistoryPanel } from './components/ledger/UndoHistoryPanel';
import { ReportsView } from './components/reports/ReportsView';
import { ImportWizard } from './components/import/ImportWizard';
import { RulesPage } from './components/rules/RulesPage';
import { AiReviewPage } from './components/AiReviewPage';
import { AiSettingsPage } from './components/ai/AiSettingsPage';
import { ChatPage } from './components/ai/ChatPage';

const TAB_TITLES: Record<TabId, string> = {
  budget: 'Budget',
  transactions: 'Transactions',
  accounts: 'Accounts',
  banks: 'Banks & Sync',
  'goals-bills': 'Goals & Bills',
  import: 'Import',
  rules: 'Rules',
  reports: 'Reports',
  'ai-review': 'AI Review',
  'ai-chat': 'AI Chat',
  'ai-settings': 'AI Settings',
  settings: 'Settings',
};

const CURRENCIES = ['USD', 'EUR', 'GBP', 'CAD', 'AUD', 'JPY'];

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
  const [newBudgetOpen, setNewBudgetOpen] = useState(false);
  const [uncatOnly, setUncatOnly] = useState(false);
  const [txnAccountFilter, setTxnAccountFilter] = useState<string | null>(null);
  const [budgetRefreshKey, setBudgetRefreshKey] = useState(0);
  const [ledgerRefreshKey, setLedgerRefreshKey] = useState(0);
  const [showBudgetHistory, setShowBudgetHistory] = useState(false);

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
  const currencyCode = activeBudget?.currencyCode ?? 'USD';

  const handleBudgetsChanged = useCallback(async (selectBudgetId?: string) => {
    try {
      const list = await ipc.listBudgets();
      setBudgets(list);
      setActiveBudgetId((cur) =>
        selectBudgetId && list.some((b) => b.id === selectBudgetId)
          ? selectBudgetId
          : list.some((b) => b.id === cur)
            ? cur
            : (list[0]?.id ?? ''),
      );
      setBudgetRefreshKey((k) => k + 1);
      setLedgerRefreshKey((k) => k + 1);
      setBudgetError(null);
    } catch (err) {
      setBudgetError(formatIpcError(err));
    }
  }, [ipc]);

  function selectTab(tab: TabId) {
    setActiveTab(tab);
    if (tab !== 'transactions') {
      setTxnAccountFilter(null);
    }
    if (tab === 'budget') {
      setBudgetRefreshKey((k) => k + 1);
    }
  }

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-white text-slate-900 dark:bg-slate-950 dark:text-slate-100">
      <Sidebar activeTab={activeTab} onSelect={selectTab} />

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-200 px-6 py-3 dark:border-slate-800">
          <div className="flex flex-wrap items-center gap-3">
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
              onChange={(e) => {
                setActiveBudgetId(e.target.value);
                setUncatOnly(false);
                setTxnAccountFilter(null);
                setBudgetRefreshKey((k) => k + 1);
                setLedgerRefreshKey((k) => k + 1);
              }}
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
            {isDemoBudget(activeBudget) && <Badge variant="warning">DEMO DATA</Badge>}
          </div>

          <div className="flex items-center gap-2">
            <Button size="sm" variant="secondary" onClick={() => setNewBudgetOpen(true)}>
              <Plus className="h-3.5 w-3.5" aria-hidden="true" /> New budget
            </Button>
            <button
              type="button"
              onClick={() => setDark((d) => !d)}
              aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-900"
            >
              {dark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
              {dark ? 'Light' : 'Dark'}
            </button>
          </div>
        </header>

        <main className="flex-1 overflow-y-auto bg-slate-50/70 p-6 dark:bg-slate-950">
          {budgetError && (
            <div
              role="alert"
              className="mx-auto mb-4 max-w-6xl rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
            >
              {budgetError}
            </div>
          )}

          {activeTab === 'budget' && (
            <div className="space-y-4">
              <BudgetGrid
                ipc={ipc}
                budgetId={activeBudgetId}
                currencyCode={currencyCode}
                refreshKey={budgetRefreshKey}
                onOpenUncategorized={() => {
                  setUncatOnly(true);
                  setTxnAccountFilter(null);
                  setActiveTab('transactions');
                }}
              />
              {activeBudgetId && (
                <div className="mx-auto max-w-6xl">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setShowBudgetHistory((s) => !s);
                      setLedgerRefreshKey((k) => k + 1);
                    }}
                    aria-expanded={showBudgetHistory}
                  >
                    <History className="h-3.5 w-3.5" aria-hidden="true" />
                    {showBudgetHistory ? 'Hide undo history' : 'Show undo history'}
                  </Button>
                  {showBudgetHistory && (
                    <UndoHistoryPanel
                      ipc={ipc}
                      budgetId={activeBudgetId}
                      refreshKey={ledgerRefreshKey}
                      onChanged={async () => {
                        setBudgetRefreshKey((k) => k + 1);
                        setLedgerRefreshKey((k) => k + 1);
                      }}
                    />
                  )}
                </div>
              )}
            </div>
          )}

          {activeTab === 'transactions' && activeBudgetId && (
            <TransactionsView
              ipc={ipc}
              budgetId={activeBudgetId}
              currencyCode={currencyCode}
              initialAccountId={txnAccountFilter}
              uncategorizedOnly={uncatOnly}
              onClearUncategorizedFilter={() => setUncatOnly(false)}
            />
          )}

          {activeTab === 'accounts' && activeBudgetId && (
            <AccountsView
              ipc={ipc}
              budgetId={activeBudgetId}
              currencyCode={currencyCode}
              onOpenAccountTransactions={(accountId) => {
                setTxnAccountFilter(accountId);
                setUncatOnly(false);
                setActiveTab('transactions');
              }}
              onNavigateToBudget={() => selectTab('budget')}
            />
          )}

          {activeTab === 'banks' && activeBudgetId && (
            <BanksPage
              ipc={ipc}
              budgetId={activeBudgetId}
              currencyCode={currencyCode}
              onDataChanged={() => {
                setBudgetRefreshKey((k) => k + 1);
                setLedgerRefreshKey((k) => k + 1);
              }}
            />
          )}

          {activeTab === 'goals-bills' && activeBudgetId && (
            <GoalsBillsPage
              ipc={ipc}
              budgetId={activeBudgetId}
              currencyCode={currencyCode}
            />
          )}

          {activeTab === 'reports' && activeBudgetId && (
            <ReportsView ipc={ipc} budgetId={activeBudgetId} currencyCode={currencyCode} />
          )}

          {activeTab === 'import' && activeBudgetId && (
            <ImportWizard
              ipc={ipc}
              budgetId={activeBudgetId}
              currencyCode={currencyCode}
              onDataChanged={() => {
                setBudgetRefreshKey((k) => k + 1);
                setLedgerRefreshKey((k) => k + 1);
              }}
            />
          )}

          {activeTab === 'rules' && activeBudgetId && (
            <RulesPage ipc={ipc} budgetId={activeBudgetId} currencyCode={currencyCode} />
          )}

          {activeTab === 'ai-review' && (
            <AiReviewPage
              ipc={ipc}
              budgetId={activeBudgetId || null}
              onDataChanged={() => {
                setBudgetRefreshKey((k) => k + 1);
                setLedgerRefreshKey((k) => k + 1);
              }}
            />
          )}

          {activeTab === 'ai-chat' && (
            <ChatPage
              ipc={ipc}
              budgetId={activeBudgetId || null}
              currencyCode={currencyCode}
              onOpenAiSettings={() => selectTab('ai-settings')}
              onOpenTransactions={() => {
                setUncatOnly(false);
                setTxnAccountFilter(null);
                selectTab('transactions');
              }}
              onDataChanged={() => {
                setBudgetRefreshKey((k) => k + 1);
                setLedgerRefreshKey((k) => k + 1);
              }}
            />
          )}

          {activeTab === 'ai-settings' && (
            <AiSettingsPage ipc={ipc} budgetId={activeBudgetId || null} />
          )}

          {activeTab === 'settings' && (
            <SettingsPage
              ipc={ipc}
              health={health}
              healthError={healthError}
              onRefreshHealth={refreshHealth}
              activeBudget={activeBudget}
              onBudgetsChanged={handleBudgetsChanged}
            />
          )}
        </main>
      </div>

      {newBudgetOpen && (
        <div
          role="dialog"
          aria-label="Create budget"
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
        >
          <Card className="w-full max-w-md">
            <CardHeader
              title="Create budget"
              description="Each budget has its own accounts, categories, and envelope history."
            />
            <CardContent>
              <NewBudgetForm
                onCancel={() => setNewBudgetOpen(false)}
                onCreate={async (name, currency) => {
                  const created = await ipc.createBudget(name, currency);
                  await refreshBudgets();
                  setActiveBudgetId(created.id);
                  setNewBudgetOpen(false);
                }}
              />
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );
}

function NewBudgetForm({
  onCreate,
  onCancel,
}: {
  onCreate: (name: string, currency: string) => Promise<void>;
  onCancel: () => void;
}) {
  const [name, setName] = useState('');
  const [currency, setCurrency] = useState('USD');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await onCreate(name, currency);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={(e) => void submit(e)} className="space-y-4">
      {error && (
        <p role="alert" className="text-sm text-red-600 dark:text-red-400">
          {error}
        </p>
      )}
      <div>
        <label
          htmlFor="new-budget-name"
          className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
        >
          Budget name
        </label>
        <Input
          id="new-budget-name"
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="e.g. Household"
          maxLength={100}
          autoFocus
        />
      </div>
      <div>
        <label
          htmlFor="new-budget-currency"
          className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
        >
          Currency
        </label>
        <Select
          id="new-budget-currency"
          value={currency}
          onChange={(e) => setCurrency(e.target.value)}
          className="w-full"
        >
          {CURRENCIES.map((c) => (
            <option key={c} value={c}>
              {c}
            </option>
          ))}
        </Select>
      </div>
      <div className="flex justify-end gap-2">
        <Button type="button" variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" disabled={busy || !name.trim()}>
          <Plus className="h-4 w-4" aria-hidden="true" /> Create budget
        </Button>
      </div>
    </form>
  );
}

export default App;
