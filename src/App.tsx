import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { History, Moon, Plus, Search, Sun } from 'lucide-react';
import type { IpcBridge } from './lib/ipc';
import { formatIpcError, getDefaultIpc } from './lib/ipc';
import {
  createDedupedActionTrigger,
  setupGlobalShortcutListener,
  setupMenuListener,
  type AppActionHandlers,
} from './lib/menuEvents';
import {
  isDemoBudget,
  type AccountWithBalance,
  type AppFlags,
  type AppHealth,
  type Budget,
} from './types';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { Card, CardContent, CardHeader } from './components/ui/card';
import { Input, Select } from './components/ui/input';
import { Sidebar, type TabId } from './components/Sidebar';
import { useAppearance } from './lib/appearance';
import { SettingsPage } from './components/SettingsPage';
import { BanksPage } from './components/plaid/BanksPage';
import { GoalsBillsPage } from './components/goals/GoalsBillsPage';
import { BudgetGrid } from './components/budget/BudgetGrid';
import { AccountsView } from './components/ledger/AccountsView';
import { TransactionsView } from './components/ledger/TransactionsView';
import { TransactionModal } from './components/ledger/TransactionModal';
import { UndoHistoryPanel } from './components/ledger/UndoHistoryPanel';
import { ReportsView } from './components/reports/ReportsView';
import { ImportWizard } from './components/import/ImportWizard';
import { RulesPage } from './components/rules/RulesPage';
import { AiReviewPage } from './components/AiReviewPage';
import { AiSettingsPage } from './components/ai/AiSettingsPage';
import { ChatPage } from './components/ai/ChatPage';
import { BudgetPlanModal } from './components/ai/BudgetPlanModal';
import { CommandPalette } from './components/common/CommandPalette';
import { HelpShortcutsModal } from './components/common/HelpShortcutsModal';
import { OnboardingWizard, type OnboardingCompletion } from './components/onboarding/OnboardingWizard';

export const STARTUP_UPDATE_CHECK_DELAY_MS = 5000;

export function shouldAutoCheckOnStartup(flags: AppFlags | null, isProduction: boolean): boolean {
  return Boolean(isProduction && flags && flags.auto_check_updates === 'true');
}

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
  const { dark, toggleDark } = useAppearance();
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
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [newTxnOpen, setNewTxnOpen] = useState(false);
  const [newTxnAccounts, setNewTxnAccounts] = useState<AccountWithBalance[] | null>(null);
  const [planOpen, setPlanOpen] = useState(false);
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const [appFlags, setAppFlags] = useState<AppFlags | null>(null);
  const [updatesCheckTrigger, setUpdatesCheckTrigger] = useState(0);
  const [updatePill, setUpdatePill] = useState<{ version: string | null } | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);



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

  // M6: onboarding auto-open when flag is not yet completed (Mock defaults completed).
  useEffect(() => {
    let active = true;
    void ipc
      .getAppFlags()
      .then((flags) => {
        if (!active) return;
        setAppFlags(flags);
        if (flags.onboarding_completed !== 'true') {
          setOnboardingOpen(true);
        }
      })
      .catch(() => {
        // Older mocks without flag support should not block normal app usage.
      });
    return () => {
      active = false;
    };
  }, [ipc]);

  // Opt-in silent startup update check: release builds only, never auto-downloads.
  useEffect(() => {
    if (!shouldAutoCheckOnStartup(appFlags, import.meta.env.PROD)) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      if (cancelled) return;
      void ipc
        .updaterCheck()
        .then((res) => {
          if (!cancelled && res.available) setUpdatePill({ version: res.version });
        })
        .catch(() => {
          // Silent background check: failures never interrupt startup.
        });
    }, STARTUP_UPDATE_CHECK_DELAY_MS);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [appFlags, ipc]);

  // Load accounts for the global New Transaction modal when opened.
  useEffect(() => {
    if (!newTxnOpen) return;
    let active = true;
    setNewTxnAccounts(null);
    if (!activeBudgetId) {
      setNewTxnAccounts([]);
      return;
    }
    void ipc
      .listAccounts(activeBudgetId)
      .then((list) => {
        if (active) setNewTxnAccounts(list.filter((a) => !a.isClosed));
      })
      .catch(() => {
        if (active) setNewTxnAccounts([]);
      });
    return () => {
      active = false;
    };
  }, [newTxnOpen, activeBudgetId, ipc]);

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

  const actionHandlers = useMemo<AppActionHandlers>(
    () => ({
      openNewTransaction: () => setNewTxnOpen(true),
      openImport: () => selectTab('import'),
      openExport: () => selectTab('settings'),
      openSettings: () => selectTab('settings'),
      openHelp: () => setHelpOpen(true),
      checkUpdates: () => {
        selectTab('settings');
        setUpdatesCheckTrigger((n) => n + 1);
      },
      toggleTheme: () => toggleDark(),
      syncPlaid: async () => {
        try {
          const summaries = await ipc.plaidSyncNow(null);
          setBudgetRefreshKey((k) => k + 1);
          setLedgerRefreshKey((k) => k + 1);
          setActionNotice(`Plaid sync finished for ${summaries.length} item(s).`);
        } catch (err) {
          setActionNotice(`Plaid sync could not run: ${formatIpcError(err)}`);
        }
      },
      undoBudget: async () => {
        if (!activeBudgetId) {
          setActionNotice('Select a budget before running undo.');
          return;
        }
        try {
          const res = await ipc.undoChangeBatch(activeBudgetId, null);
          setBudgetRefreshKey((k) => k + 1);
          setLedgerRefreshKey((k) => k + 1);
          setActionNotice(`Undid change batch: ${res.description || res.undoneBatchId}`);
        } catch (err) {
          setActionNotice(formatIpcError(err));
        }
      },
      navigate: (tab) => selectTab(tab),
      openBudgetPlan: () => {
        if (activeBudgetId) {
          setPlanOpen(true);
        } else {
          selectTab('budget');
        }
      },
      runAiCategorize: async () => {
        if (!activeBudgetId) return;
        try {
          await ipc.aiEnqueueCategorizeJob(activeBudgetId);
          setActionNotice('AI categorization job queued.');
        } catch (err) {
          setActionNotice(formatIpcError(err));
        }
      },
      openPlaidConnect: () => selectTab('banks'),
    }),
    [ipc, activeBudgetId, toggleDark],
  );

  const handlersRef = useRef(actionHandlers);
  handlersRef.current = actionHandlers;

  // Subscribe native menu events and global shortcuts once with a shared 300ms dedupe map.
  useEffect(() => {
    const proxy: AppActionHandlers & { togglePalette: () => void } = {
      openNewTransaction: () => handlersRef.current.openNewTransaction(),
      openImport: () => handlersRef.current.openImport(),
      openExport: () => handlersRef.current.openExport(),
      openSettings: () => handlersRef.current.openSettings(),
      openHelp: () => handlersRef.current.openHelp(),
      checkUpdates: () => handlersRef.current.checkUpdates(),
      toggleTheme: () => handlersRef.current.toggleTheme(),
      syncPlaid: () => handlersRef.current.syncPlaid(),
      undoBudget: () => handlersRef.current.undoBudget(),
      navigate: (tab) => handlersRef.current.navigate(tab),
      openBudgetPlan: () => handlersRef.current.openBudgetPlan?.(),
      runAiCategorize: () => handlersRef.current.runAiCategorize?.(),
      openPlaidConnect: () => handlersRef.current.openPlaidConnect?.(),
      togglePalette: () => setPaletteOpen((o) => !o),
    };
    const trigger = createDedupedActionTrigger(proxy);
    const cleanupKeys = setupGlobalShortcutListener(proxy, { trigger });
    let cleanupMenu: (() => void) | undefined;
    let cancelled = false;
    void setupMenuListener(proxy, { trigger }).then((fn) => {
      if (cancelled) fn();
      else cleanupMenu = fn;
    });
    const onOpenPlan = () => setPlanOpen(true);
    window.addEventListener('byok:open-budget-plan', onOpenPlan);
    return () => {
      cancelled = true;
      cleanupKeys();
      cleanupMenu?.();
      window.removeEventListener('byok:open-budget-plan', onOpenPlan);
    };
  }, []);

  async function handleOnboardingCompleted({ landingTab, budgetId }: OnboardingCompletion) {
    setOnboardingOpen(false);
    await handleBudgetsChanged(budgetId);
    if (budgetId) setActiveBudgetId(budgetId);
    setBudgetRefreshKey((k) => k + 1);
    setLedgerRefreshKey((k) => k + 1);
    selectTab(landingTab);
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

          <div className="flex flex-wrap items-center gap-2">
            {updatePill && (
              <span className="inline-flex items-center gap-1 rounded-full bg-accent-100 px-2.5 py-0.5 text-xs font-medium text-accent-800 dark:bg-accent-950 dark:text-accent-200">
                <button
                  type="button"
                  onClick={() => {
                    selectTab('settings');
                    setUpdatesCheckTrigger((n) => n + 1);
                  }}
                  className="cursor-pointer hover:underline"
                >
                  Update available{updatePill.version ? `: v${updatePill.version}` : ''}
                </button>
                <button
                  type="button"
                  aria-label="Dismiss update available notification"
                  onClick={() => setUpdatePill(null)}
                  className="cursor-pointer px-1 text-accent-700 hover:text-accent-900 dark:text-accent-300"
                >
                  ×
                </button>
              </span>
            )}
            <button
              type="button"
              onClick={() => setPaletteOpen(true)}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-300 dark:hover:bg-slate-800"
            >
              <Search className="h-3.5 w-3.5" aria-hidden="true" />
              Search / Cmd K
            </button>
            <Button size="sm" variant="secondary" onClick={() => setNewBudgetOpen(true)}>
              <Plus className="h-3.5 w-3.5" aria-hidden="true" /> New budget
            </Button>
            <button
              type="button"
              onClick={() => toggleDark()}
              aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 transition-all duration-200 hover:-translate-y-px hover:bg-slate-50 active:scale-[0.98] dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-900"
            >
              {dark ? <Sun className="h-3.5 w-3.5 transition-transform duration-300" /> : <Moon className="h-3.5 w-3.5 transition-transform duration-300" />}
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

          {actionNotice && (
            <div
              role="status"
              className="animate-toast-in mx-auto mb-4 flex max-w-6xl items-center justify-between rounded-lg border border-accent-200 bg-accent-50 px-4 py-2 text-sm text-accent-900 shadow-xs dark:border-accent-900 dark:bg-accent-950 dark:text-accent-100"
            >
              <span>{actionNotice}</span>
              <button
                type="button"
                aria-label="Dismiss notification"
                onClick={() => setActionNotice(null)}
                className="cursor-pointer text-xs font-semibold"
              >
                Dismiss
              </button>
            </div>
          )}

          <div key={`${activeBudgetId}:${activeTab}`} className="animate-page-in">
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
              refreshKey={ledgerRefreshKey}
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
              onReopenOnboarding={() => setOnboardingOpen(true)}
              updatesCheckTrigger={updatesCheckTrigger}
            />
          )}
          </div>
        </main>
      </div>

      <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} handlers={actionHandlers} />
      <HelpShortcutsModal open={helpOpen} onClose={() => setHelpOpen(false)} />

      {planOpen && activeBudgetId && (
        <BudgetPlanModal
          ipc={ipc}
          budgetId={activeBudgetId}
          open={planOpen}
          onClose={() => setPlanOpen(false)}
          onApplied={() => {
            setPlanOpen(false);
            setBudgetRefreshKey((k) => k + 1);
            setLedgerRefreshKey((k) => k + 1);
          }}
        />
      )}

      {newTxnOpen && (
        newTxnAccounts && newTxnAccounts.length > 0 && activeBudgetId ? (
          <TransactionModal
            ipc={ipc}
            budgetId={activeBudgetId}
            accounts={newTxnAccounts}
            currencyCode={currencyCode}
            onClose={() => setNewTxnOpen(false)}
            onSaved={async () => {
              setNewTxnOpen(false);
              setBudgetRefreshKey((k) => k + 1);
              setLedgerRefreshKey((k) => k + 1);
            }}
          />
        ) : (
          <div
            role="dialog"
            aria-modal="true"
            aria-label="New transaction"
            className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
          >
            <Card className="animate-modal-in w-full max-w-md">
              <CardHeader
                title="New transaction"
                description="Create an account first before recording a transaction."
              />
              <CardContent className="space-y-4">
                <p className="text-sm text-slate-600 dark:text-slate-300">
                  This budget has no open accounts yet. Add a checking, savings, cash, or credit card account (or
                  import a CSV / connect Plaid) first.
                </p>
                <div className="flex flex-wrap justify-end gap-2">
                  <Button type="button" variant="secondary" onClick={() => setNewTxnOpen(false)}>
                    Close
                  </Button>
                  <Button
                    type="button"
                    onClick={() => {
                      setNewTxnOpen(false);
                      selectTab('accounts');
                    }}
                  >
                    Go to Accounts
                  </Button>
                </div>
              </CardContent>
            </Card>
          </div>
        )
      )}

      {onboardingOpen && (
        <OnboardingWizard
          ipc={ipc}
          budgets={budgets}
          onCompleted={handleOnboardingCompleted}
        />
      )}

      {newBudgetOpen && (
        <div
          role="dialog"
          aria-label="Create budget"
          className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
        >
          <Card className="animate-modal-in w-full max-w-md">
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
