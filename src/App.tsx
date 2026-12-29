import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import {
  BarChart3,
  Building2,
  FileSpreadsheet,
  HelpCircle,
  History,
  Landmark,
  ListChecks,
  Moon,
  MoreHorizontal,
  Plus,
  Search,
  Sparkles,
  Sun,
  Target,
  Wallet,
} from 'lucide-react';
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
  type AiReadiness,
  type AppFlags,
  type AppHealth,
  type Budget,
  type TransactionView,
} from './types';
import { Badge } from './components/ui/badge';
import { Button } from './components/ui/button';
import { Card, CardContent, CardHeader } from './components/ui/card';
import { Input, Select } from './components/ui/input';
import type { TabId } from './lib/tabs';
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
import { BudgetPlanModal } from './components/ai/BudgetPlanModal';
import { CommandPalette } from './components/common/CommandPalette';
import { HelpShortcutsModal } from './components/common/HelpShortcutsModal';
import { ModalShell } from './components/common/ModalShell';
import { OnboardingWizard, type OnboardingCompletion } from './components/onboarding/OnboardingWizard';
import { AiActivationGate } from './components/ai/AiActivationGate';
import { FeedView } from './components/feed/FeedView';
import { AgentPanel } from './components/feed/AgentPanel';

export const STARTUP_UPDATE_CHECK_DELAY_MS = 5000;

export function shouldAutoCheckOnStartup(flags: AppFlags | null, isProduction: boolean): boolean {
  return Boolean(isProduction && flags && flags.auto_check_updates === 'true');
}

type ModalKind =
  | 'budget'
  | 'ledger'
  | 'accounts'
  | 'banks'
  | 'goals'
  | 'import'
  | 'rules'
  | 'reports'
  | 'ai-review'
  | 'ai-settings'
  | 'settings'
  | null;

const CURRENCIES = ['USD', 'EUR', 'GBP', 'CAD', 'AUD', 'JPY'];

export function App({ ipc = getDefaultIpc() }: { ipc?: IpcBridge }) {
  const { dark, toggleDark } = useAppearance();
  const [budgets, setBudgets] = useState<Budget[]>([]);
  const [activeBudgetId, setActiveBudgetId] = useState<string>('');
  const [health, setHealth] = useState<AppHealth | null>(null);
  const [healthError, setHealthError] = useState<string | null>(null);
  const [budgetError, setBudgetError] = useState<string | null>(null);
  const [activeModal, setActiveModal] = useState<ModalKind>(null);
  const [toolsMenuOpen, setToolsMenuOpen] = useState(false);
  const [uncatOnly, setUncatOnly] = useState(false);
  const [txnAccountFilter, setTxnAccountFilter] = useState<string | null>(null);
  const [budgetRefreshKey, setBudgetRefreshKey] = useState(0);
  const [ledgerRefreshKey, setLedgerRefreshKey] = useState(0);
  const [showBudgetHistory, setShowBudgetHistory] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [txnModal, setTxnModal] = useState<{ mode: 'new' } | { mode: 'edit'; txn: TransactionView } | null>(null);
  const [txnModalAccounts, setTxnModalAccounts] = useState<AccountWithBalance[] | null>(null);
  const [planOpen, setPlanOpen] = useState(false);
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const [appFlags, setAppFlags] = useState<AppFlags | null>(null);
  const [updatesCheckTrigger, setUpdatesCheckTrigger] = useState(0);
  const [updatePill, setUpdatePill] = useState<{ version: string | null } | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);
  const [readiness, setReadiness] = useState<AiReadiness | null>(null);
  const [readinessChecked, setReadinessChecked] = useState(false);
  const [agentPrompt, setAgentPrompt] = useState<{ text: string; nonce: number } | null>(null);
  const [newBudgetOpen, setNewBudgetOpen] = useState(false);
  const [mobileAgentOpen, setMobileAgentOpen] = useState(false);

  const refreshHealth = useCallback(async () => {
    try {
      const h = await ipc.getAppHealth();
      setHealth(h);
      setHealthError(null);
    } catch (err) {
      setHealthError(formatIpcError(err));
    }
  }, [ipc]);

  const refreshReadiness = useCallback(async () => {
    try {
      const r = await ipc.aiGetReadiness();
      setReadiness(r);
    } catch (err) {
      setReadiness((prev) => prev ?? ({
        ready: false,
        hasCredential: false,
        activated: false,
        vaultLocked: false,
        providerId: null,
        providerName: null,
        providerKind: null,
        authMode: 'api_key',
        model: null,
        keyLast4: null,
        lastVerifiedAt: null,
        reason: formatIpcError(err),
      }));
    } finally {
      setReadinessChecked(true);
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
    void refreshReadiness();
  }, [refreshHealth, refreshBudgets, refreshReadiness]);

  useEffect(() => {
    const onChanged = () => void refreshReadiness();
    window.addEventListener('byok:ai-readiness-changed', onChanged);
    return () => window.removeEventListener('byok:ai-readiness-changed', onChanged);
  }, [refreshReadiness]);

  // Onboarding auto-open on fresh DB; workspace itself is gated by AI activation readiness.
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

  // Load accounts for transaction modals (new or edit) when opened.
  useEffect(() => {
    if (!txnModal) return;
    let active = true;
    setTxnModalAccounts(null);
    if (!activeBudgetId) {
      setTxnModalAccounts([]);
      return;
    }
    void ipc
      .listAccounts(activeBudgetId)
      .then((list) => {
        if (active) setTxnModalAccounts(list.filter((a) => !a.isClosed));
      })
      .catch(() => {
        if (active) setTxnModalAccounts([]);
      });
    return () => {
      active = false;
    };
  }, [txnModal, activeBudgetId, ipc]);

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

  const bumpData = useCallback(() => {
    setBudgetRefreshKey((k) => k + 1);
    setLedgerRefreshKey((k) => k + 1);
  }, []);

  function sendPromptToAgent(text: string) {
    setAgentPrompt({ text, nonce: Date.now() });
  }

  // Navigation intents map to the single-page feed or contextual modals.
  function selectTab(tab: TabId) {
    setToolsMenuOpen(false);
    switch (tab) {
      case 'transactions':
        setUncatOnly(false);
        setTxnAccountFilter(null);
        setActiveModal(null);
        break;
      case 'budget':
        setActiveModal('budget');
        break;
      case 'accounts':
        setActiveModal('accounts');
        break;
      case 'banks':
        setActiveModal('banks');
        break;
      case 'goals-bills':
        setActiveModal('goals');
        break;
      case 'import':
        setActiveModal('import');
        break;
      case 'rules':
        setActiveModal('rules');
        break;
      case 'reports':
        setActiveModal('reports');
        break;
      case 'ai-review':
        setActiveModal('ai-review');
        break;
      case 'ai-chat':
        setActiveModal(null);
        setMobileAgentOpen(true);
        break;
      case 'ai-settings':
        setActiveModal('ai-settings');
        break;
      case 'settings':
        setActiveModal('settings');
        break;
    }
  }

  const actionHandlers = useMemo<AppActionHandlers>(
    () => ({
      openNewTransaction: () => setTxnModal({ mode: 'new' }),
      openImport: () => setActiveModal('import'),
      openExport: () => setActiveModal('settings'),
      openSettings: () => setActiveModal('settings'),
      openHelp: () => setHelpOpen(true),
      checkUpdates: () => {
        setActiveModal('settings');
        setUpdatesCheckTrigger((n) => n + 1);
      },
      toggleTheme: () => toggleDark(),
      syncPlaid: async () => {
        try {
          const summaries = await ipc.plaidSyncNow(null);
          bumpData();
          const failed = summaries.filter((s) => Boolean(s.errorMessage || s.errorCode));
          if (failed.length > 0) {
            const added = summaries.reduce((s, x) => s + x.addedCount, 0);
            const updated = summaries.reduce((s, x) => s + x.modifiedCount, 0);
            const details = failed
              .map((s) => `${s.itemId}: ${s.errorMessage ?? 'Unknown sync error'}${s.errorCode ? ` (${s.errorCode})` : ''}`)
              .join('; ');
            const succeededCount = summaries.length - failed.length;
            const partial =
              succeededCount > 0
                ? ` ${succeededCount} other item(s) synced successfully (${added} added, ${updated} modified).`
                : '';
            setActionNotice(`Plaid sync failed for ${failed.length} item(s): ${details}.${partial}`);
          } else {
            setActionNotice(`Plaid sync finished for ${summaries.length} item(s); AI categorization is running automatically.`);
          }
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
          bumpData();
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
          setActiveModal('budget');
        }
      },
      runAiCategorize: async () => {
        if (!activeBudgetId) return;
        try {
          await ipc.aiEnqueueCategorizeJob(activeBudgetId);
          setActionNotice('AI categorization job queued — suggestions appear inline in your feed.');
        } catch (err) {
          setActionNotice(formatIpcError(err));
        }
      },
      openPlaidConnect: () => setActiveModal('banks'),
    }),
    [ipc, activeBudgetId, toggleDark, bumpData],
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
    bumpData();
    await refreshReadiness();
    if (landingTab === 'import') setActiveModal('import');
    else if (landingTab === 'banks') setActiveModal('banks');
  }

  const aiGateNeeded = readinessChecked && readiness !== null && !readiness.ready && !onboardingOpen;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-slate-50 text-slate-900 dark:bg-slate-950 dark:text-slate-100">
      {/* Compact single-page header */}
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-200 bg-white px-4 py-2.5 dark:border-slate-800 dark:bg-slate-900">
        <div className="flex flex-wrap items-center gap-3">
          <div className="flex items-center gap-2">
            <span className="flex h-8 w-8 items-center justify-center rounded-xl bg-gradient-to-br from-accent-500 to-accent-700 text-sm font-black text-white shadow-xs">
              b
            </span>
            <div className="leading-tight">
              <div className="text-sm font-bold tracking-tight">byok-budget</div>
              <div className="text-[10px] font-medium text-slate-500 dark:text-slate-400">AI-managed budget</div>
            </div>
          </div>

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
              bumpData();
            }}
            className="rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-sm font-medium dark:border-slate-700 dark:bg-slate-950"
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

        <div className="flex flex-wrap items-center gap-1.5">
          {updatePill && (
            <span className="inline-flex items-center gap-1 rounded-full bg-accent-100 px-2.5 py-0.5 text-xs font-medium text-accent-800 dark:bg-accent-950 dark:text-accent-200">
              <button
                type="button"
                onClick={() => {
                  setActiveModal('settings');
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
                className="cursor-pointer px-1"
              >
                ×
              </button>
            </span>
          )}

          <Button size="sm" onClick={() => setTxnModal({ mode: 'new' })} data-testid="header-new-transaction">
            <Plus className="h-3.5 w-3.5" aria-hidden="true" /> Transaction
          </Button>
          <Button size="sm" variant="secondary" onClick={() => setActiveModal('banks')}>
            <Building2 className="h-3.5 w-3.5" aria-hidden="true" />
            <span className="hidden sm:inline">Banks</span>
          </Button>
          <Button size="sm" variant="secondary" onClick={() => setActiveModal('budget')}>
            <Wallet className="h-3.5 w-3.5" aria-hidden="true" />
            <span className="hidden sm:inline">Budget</span>
          </Button>
          <Button size="sm" variant="secondary" onClick={() => setActiveModal('import')}>
            <FileSpreadsheet className="h-3.5 w-3.5" aria-hidden="true" />
            <span className="hidden md:inline">Import</span>
          </Button>
          <Button size="sm" variant="secondary" onClick={() => setActiveModal('reports')}>
            <BarChart3 className="h-3.5 w-3.5" aria-hidden="true" />
            <span className="hidden md:inline">Reports</span>
          </Button>

          <button
            type="button"
            onClick={() => setPaletteOpen(true)}
            aria-label="Search / Cmd K"
            title="Search / Cmd K"
            className="inline-flex cursor-pointer items-center gap-1 rounded-lg border border-slate-200 bg-white px-2 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            <Search className="h-3.5 w-3.5" aria-hidden="true" />
            <span className="hidden xl:inline">Cmd K</span>
          </button>

          {/* More tools dropdown */}
          <div className="relative">
            <button
              type="button"
              aria-label="More tools and pages"
              aria-expanded={toolsMenuOpen}
              onClick={() => setToolsMenuOpen((o) => !o)}
              className="inline-flex cursor-pointer items-center rounded-lg border border-slate-200 px-2 py-1.5 text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
            >
              <MoreHorizontal className="h-4 w-4" aria-hidden="true" />
            </button>
            {toolsMenuOpen && (
              <>
                <div className="fixed inset-0 z-30" onClick={() => setToolsMenuOpen(false)} />
                <div
                  role="menu"
                  className="absolute right-0 z-40 mt-1 w-52 rounded-xl border border-slate-200 bg-white py-1 shadow-lg dark:border-slate-700 dark:bg-slate-900"
                >
                  {(
                    [
                      ['accounts', 'Accounts', Landmark],
                      ['goals', 'Goals & Bills', Target],
                      ['ledger', 'Full transaction ledger', Search],
                      ['rules', 'Rules & merchant memory', ListChecks],
                      ['ai-review', 'AI Review', Sparkles],
                      ['ai-settings', 'AI Settings', Sparkles],
                    ] as const
                  ).map(([kind, label, Icon]) => (
                    <button
                      key={kind}
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        setToolsMenuOpen(false);
                        setActiveModal(kind as ModalKind);
                      }}
                      className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-xs font-medium text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800"
                    >
                      <Icon className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
                      {label}
                    </button>
                  ))}
                  <div className="my-1 border-t border-slate-100 dark:border-slate-800" />
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setToolsMenuOpen(false);
                      setNewBudgetOpen(true);
                    }}
                    className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-xs font-medium text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800"
                  >
                    <Plus className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" /> New budget
                  </button>
                </div>
              </>
            )}
          </div>

          <button
            type="button"
            onClick={() => setActiveModal('settings')}
            aria-label="Settings"
            title="Settings"
            className="inline-flex cursor-pointer items-center rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            <span className="text-sm leading-none">⚙</span>
          </button>
          <button
            type="button"
            onClick={() => setHelpOpen(true)}
            aria-label="Keyboard shortcuts and help"
            className="inline-flex cursor-pointer items-center rounded-lg border border-slate-200 px-2 py-1.5 text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            <HelpCircle className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={() => toggleDark()}
            aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}
            className="inline-flex cursor-pointer items-center gap-1 rounded-lg border border-slate-200 px-2 py-1.5 text-xs font-medium text-slate-600 transition-all duration-200 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {dark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
          </button>
        </div>
      </header>

      {/* Single-page body: transaction feed + persistent agent panel */}
      <main className="min-h-0 flex-1 overflow-hidden">
        {budgetError && (
          <div role="alert" className="m-3 rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
            {budgetError}
          </div>
        )}
        {actionNotice && (
          <div
            role="status"
            className="animate-toast-in fixed bottom-4 left-1/2 z-40 flex -translate-x-1/2 items-center gap-3 rounded-xl border border-accent-200 bg-white px-4 py-2.5 text-xs font-medium text-slate-800 shadow-lg dark:border-accent-900 dark:bg-slate-900 dark:text-slate-100"
          >
            <span>{actionNotice}</span>
            <button
              type="button"
              aria-label="Dismiss notification"
              onClick={() => setActionNotice(null)}
              className="cursor-pointer text-accent-600"
            >
              ×
            </button>
          </div>
        )}

        {aiGateNeeded ? (
          <div className="flex h-full flex-col items-center justify-center p-8 text-center text-slate-500 dark:text-slate-400">
            <Sparkles className="mb-3 h-10 w-10 text-accent-500" aria-hidden="true" />
            <p className="text-base font-semibold text-slate-700 dark:text-slate-200">AI connection required</p>
            <p className="mt-1 max-w-md text-sm">
              Your workspace unlocks as soon as an API key or subscription token is verified in the activation dialog.
            </p>
          </div>
        ) : activeBudgetId ? (
          <div className="grid h-full grid-cols-1 lg:grid-cols-[minmax(0,1fr)_380px] xl:grid-cols-[minmax(0,1fr)_420px] 2xl:grid-cols-[minmax(0,1fr)_460px]">
            <div className="min-h-0 overflow-y-auto p-4 lg:p-5">
              <div className="animate-page-in">
              <FeedView
                ipc={ipc}
                budgetId={activeBudgetId}
                currencyCode={currencyCode}
                refreshKey={ledgerRefreshKey}
                onDataChanged={bumpData}
                onOpenTransaction={(txn) => setTxnModal({ mode: 'edit', txn })}
                onOpenBudgetGrid={() => setActiveModal('budget')}
                onOpenGoalsModal={() => setActiveModal('goals')}
                onAskAgent={sendPromptToAgent}
              />
              </div>
            </div>
            <div className="hidden min-h-0 lg:block">
              <AgentPanel
                ipc={ipc}
                budgetId={activeBudgetId}
                currencyCode={currencyCode}
                refreshKey={budgetRefreshKey}
                readiness={readiness}
                externalPrompt={agentPrompt}
                onOpenAiSettings={() => setActiveModal('ai-settings')}
                onDataChanged={bumpData}
              />
            </div>
            {/* Mobile / narrow-screen agent dock button opens AI chat in a modal */}
            <div className="fixed right-4 bottom-4 z-20 lg:hidden">
              <Button size="sm" onClick={() => selectTab('ai-chat')}>
                <Sparkles className="h-3.5 w-3.5" aria-hidden="true" /> Agent
              </Button>
            </div>
          </div>
        ) : (
          <div className="flex h-full flex-col items-center justify-center p-8 text-center">
            <Wallet className="mb-3 h-8 w-8 text-slate-400" aria-hidden="true" />
            <p className="text-sm font-medium">Create a budget to get started</p>
            <Button className="mt-3" size="sm" onClick={() => setNewBudgetOpen(true)}>
              <Plus className="h-4 w-4" /> New budget
            </Button>
          </div>
        )}
      </main>

      {/* Narrow-screen agent modal */}
      {mobileAgentOpen && (
        <ModalShell title="Budget Agent" description="Ask questions, review proposals, and track goals." size="lg" onClose={() => setMobileAgentOpen(false)}>
          <div className="h-[72vh]">
            <AgentPanel
              ipc={ipc}
              budgetId={activeBudgetId || null}
              currencyCode={currencyCode}
              refreshKey={budgetRefreshKey}
              readiness={readiness}
              externalPrompt={agentPrompt}
              onOpenAiSettings={() => {
                setMobileAgentOpen(false);
                setActiveModal('ai-settings');
              }}
              onDataChanged={bumpData}
            />
          </div>
        </ModalShell>
      )}

      <CommandPalette open={paletteOpen} onClose={() => setPaletteOpen(false)} handlers={actionHandlers} />
      <HelpShortcutsModal open={helpOpen} onClose={() => setHelpOpen(false)} />

      {/* Contextual modals replacing sidebar pages */}
      {activeModal === 'budget' && (
        <ModalShell
          title="Envelope budget"
          description="Assign Ready to Assign cash, move money between envelopes, and generate AI budget plans."
          size="2xl"
          onClose={() => setActiveModal(null)}
        >
          <div className="space-y-4">
            <BudgetGrid
              ipc={ipc}
              budgetId={activeBudgetId}
              currencyCode={currencyCode}
              refreshKey={budgetRefreshKey}
              onOpenUncategorized={() => {
                setActiveModal(null);
                sendPromptToAgent('Help me review and categorize my uncategorized transactions.');
              }}
            />
            <div className="mx-auto max-w-6xl">
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setShowBudgetHistory((s) => !s);
                  bumpData();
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
                    bumpData();
                  }}
                />
              )}
            </div>
          </div>
        </ModalShell>
      )}

      {activeModal === 'ledger' && (
        <ModalShell
          title="Transaction ledger"
          description="Full ledger with account, date, clearing, and review filters."
          size="2xl"
          onClose={() => setActiveModal(null)}
        >
          {activeBudgetId && (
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
        </ModalShell>
      )}

      {activeModal === 'accounts' && activeBudgetId && (
        <ModalShell title="Accounts" size="xl" onClose={() => setActiveModal(null)}>
          <AccountsView
            ipc={ipc}
            budgetId={activeBudgetId}
            currencyCode={currencyCode}
            onOpenAccountTransactions={(accountId) => {
              setTxnAccountFilter(accountId);
              setUncatOnly(false);
              setActiveModal('ledger');
            }}
            onNavigateToBudget={() => setActiveModal('budget')}
          />
        </ModalShell>
      )}

      {activeModal === 'banks' && activeBudgetId && (
        <ModalShell
          title="Banks & Plaid sync"
          description="Connect banks, map Plaid accounts, and sync. AI categorization runs automatically after sync."
          size="xl"
          onClose={() => {
            setActiveModal(null);
            bumpData();
          }}
        >
          <BanksPage
            ipc={ipc}
            budgetId={activeBudgetId}
            currencyCode={currencyCode}
            onDataChanged={bumpData}
          />
        </ModalShell>
      )}

      {activeModal === 'goals' && activeBudgetId && (
        <ModalShell
          title="Goals & recurring bills"
          description="Your AI agent also tracks goal progress and proactively flags upcoming bills."
          size="xl"
          onClose={() => {
            setActiveModal(null);
            bumpData();
          }}
        >
          <GoalsBillsPage ipc={ipc} budgetId={activeBudgetId} currencyCode={currencyCode} />
        </ModalShell>
      )}

      {activeModal === 'import' && activeBudgetId && (
        <ModalShell
          title="Import bank CSV"
          description="Imported transactions are automatically queued for AI categorization."
          size="xl"
          onClose={() => {
            setActiveModal(null);
            bumpData();
          }}
        >
          <ImportWizard
            ipc={ipc}
            budgetId={activeBudgetId}
            currencyCode={currencyCode}
            onDataChanged={bumpData}
          />
        </ModalShell>
      )}

      {activeModal === 'rules' && activeBudgetId && (
        <ModalShell title="Categorization rules & merchant memory" size="xl" onClose={() => setActiveModal(null)}>
          <RulesPage ipc={ipc} budgetId={activeBudgetId} currencyCode={currencyCode} />
        </ModalShell>
      )}

      {activeModal === 'reports' && activeBudgetId && (
        <ModalShell title="Reports" size="2xl" onClose={() => setActiveModal(null)}>
          <ReportsView ipc={ipc} budgetId={activeBudgetId} currencyCode={currencyCode} />
        </ModalShell>
      )}

      {activeModal === 'ai-review' && (
        <ModalShell
          title="AI Review queue"
          description="Review, batch-accept, or auto-apply high-confidence AI suggestions."
          size="2xl"
          onClose={() => {
            setActiveModal(null);
            bumpData();
          }}
        >
          <AiReviewPage ipc={ipc} budgetId={activeBudgetId || null} onDataChanged={bumpData} />
        </ModalShell>
      )}

      {activeModal === 'ai-settings' && (
        <ModalShell
          title="AI Providers, Keys & Privacy"
          description="Manage API keys, subscription OAuth tokens, models, cost caps, and privacy scopes."
          size="xl"
          onClose={() => {
            setActiveModal(null);
            void refreshReadiness();
          }}
        >
          <AiSettingsPage ipc={ipc} budgetId={activeBudgetId || null} />
        </ModalShell>
      )}

      {activeModal === 'settings' && (
        <ModalShell title="Settings" size="xl" onClose={() => setActiveModal(null)}>
          <SettingsPage
            ipc={ipc}
            health={health}
            healthError={healthError}
            onRefreshHealth={refreshHealth}
            activeBudget={activeBudget}
            onBudgetsChanged={handleBudgetsChanged}
            onReopenOnboarding={() => {
              setActiveModal(null);
              setOnboardingOpen(true);
            }}
            updatesCheckTrigger={updatesCheckTrigger}
          />
        </ModalShell>
      )}

      {planOpen && activeBudgetId && (
        <BudgetPlanModal
          ipc={ipc}
          budgetId={activeBudgetId}
          open={planOpen}
          onClose={() => setPlanOpen(false)}
          onApplied={() => {
            setPlanOpen(false);
            bumpData();
          }}
        />
      )}

      {txnModal && (
        txnModalAccounts && txnModalAccounts.length > 0 && activeBudgetId ? (
          <TransactionModal
            ipc={ipc}
            budgetId={activeBudgetId}
            accounts={txnModalAccounts}
            currencyCode={currencyCode}
            existing={txnModal.mode === 'edit' ? txnModal.txn : null}
            onClose={() => setTxnModal(null)}
            onSaved={async () => {
              setTxnModal(null);
              bumpData();
            }}
          />
        ) : (
          <ModalShell title="New transaction" description="Create an account first before recording a transaction." onClose={() => setTxnModal(null)}>
            <Card>
              <CardHeader title="No open accounts yet" />
              <CardContent className="space-y-4">
                <p className="text-sm text-slate-600 dark:text-slate-300">
                  This budget has no open accounts yet. Add a checking, savings, cash, or credit card account (or
                  import a CSV / connect Plaid) first.
                </p>
                <div className="flex flex-wrap justify-end gap-2">
                  <Button type="button" variant="secondary" onClick={() => setTxnModal(null)}>
                    Close
                  </Button>
                  <Button
                    type="button"
                    onClick={() => {
                      setTxnModal(null);
                      setActiveModal('accounts');
                    }}
                  >
                    Go to Accounts
                  </Button>
                </div>
              </CardContent>
            </Card>
          </ModalShell>
        )
      )}

      {onboardingOpen && (
        <OnboardingWizard
          ipc={ipc}
          budgets={budgets}
          onCompleted={handleOnboardingCompleted}
        />
      )}

      {aiGateNeeded && readiness && (
        <AiActivationGate
          ipc={ipc}
          readiness={readiness}
          onActivated={(r) => {
            setReadiness(r);
            bumpData();
          }}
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
