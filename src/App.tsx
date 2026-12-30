import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Plus, Sparkles, Wallet } from 'lucide-react';
import type { IpcBridge } from './lib/ipc';
import { formatIpcError } from './lib/ipc';
import {
  createDedupedActionTrigger,
  setupGlobalShortcutListener,
  setupMenuListener,
  type AppActionHandlers,
} from './lib/menuEvents';
import {
  type AccountWithBalance,
  type AiReadiness,
  type AppFlags,
  type AppHealth,
  type Budget,
  type TransactionView,
} from './types';
import { Button } from './components/ui/button';
import { Card, CardContent, CardHeader } from './components/ui/card';
import type { TabId } from './lib/tabs';
import { useAppearance } from './lib/appearance';
import { ModalShell } from './components/common/ModalShell';
import { AppHeader } from './components/shell/AppHeader';
import { AppTopBar } from './components/shell/AppTopBar';
import { NewBudgetForm } from './components/common/NewBudgetForm';
import { buildPageBodies } from './components/shell/pageBodies';
import type { OnboardingCompletion } from './components/onboarding/OnboardingWizard';
import { AiActivationGate } from './components/ai/AiActivationGate';
import { FeedView } from './components/feed/FeedView';
import { AgentPanel } from './components/feed/AgentPanel';
import {
  pageModalFor,
  pageRequiresBudget,
  type PageRoute,
} from './lib/pages';
import { formatBankSyncSummaries } from './lib/bankSummary';
import { queryStoreFor, useQuery } from './lib/queryStore';
import { invalidateDomains } from './lib/actions';
import { WorkspaceProvider, type Workspace } from './lib/workspace';

const TransactionModal = lazy(() =>
  import('./components/ledger/TransactionModal').then((m) => ({ default: m.TransactionModal })),
);
const BudgetPlanModal = lazy(() =>
  import('./components/ai/BudgetPlanModal').then((m) => ({ default: m.BudgetPlanModal })),
);
const CommandPalette = lazy(() =>
  import('./components/common/CommandPalette').then((m) => ({ default: m.CommandPalette })),
);
const HelpShortcutsModal = lazy(() =>
  import('./components/common/HelpShortcutsModal').then((m) => ({ default: m.HelpShortcutsModal })),
);
const OnboardingWizard = lazy(() =>
  import('./components/onboarding/OnboardingWizard').then((m) => ({ default: m.OnboardingWizard })),
);

export const STARTUP_UPDATE_CHECK_DELAY_MS = 5000;

export function shouldAutoCheckOnStartup(flags: AppFlags | null, isProduction: boolean): boolean {
  return Boolean(isProduction && flags && flags.auto_check_updates === 'true');
}

type Overlay =
  | { kind: 'palette' }
  | { kind: 'help' }
  | { kind: 'new-budget' }
  | { kind: 'plan' }
  | { kind: 'transaction'; txn: TransactionView | null }
  | { kind: 'mobile-agent' }
  | null;

function fallbackReadiness(reason: string): AiReadiness {
  return {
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
    reason,
  };
}

export function App({ ipc }: { ipc: IpcBridge }) {
  const { dark, toggleDark } = useAppearance();
  const [budgets, setBudgets] = useState<Budget[]>([]);
  const [activeBudgetId, setActiveBudgetId] = useState<string>('');
  const [health, setHealth] = useState<AppHealth | null>(null);
  const [healthError, setHealthError] = useState<string | null>(null);
  const [budgetError, setBudgetError] = useState<string | null>(null);
  const [route, setRoute] = useState<PageRoute | null>(null);
  const [toolsMenuOpen, setToolsMenuOpen] = useState(false);
  const [uncatOnly, setUncatOnly] = useState(false);
  const [txnAccountFilter, setTxnAccountFilter] = useState<string | null>(null);
  const [showBudgetHistory, setShowBudgetHistory] = useState(false);
  const [overlay, setOverlay] = useState<Overlay>(null);
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const [appFlags, setAppFlags] = useState<AppFlags | null>(null);
  const [updatesCheckTrigger, setUpdatesCheckTrigger] = useState(0);
  const [updatePill, setUpdatePill] = useState<{ version: string | null } | null>(null);
  const [actionNotice, setActionNotice] = useState<string | null>(null);
  const [agentPrompt, setAgentPrompt] = useState<{ text: string; nonce: number } | null>(null);

  const refreshHealth = useCallback(async () => {
    try {
      const h = await ipc.getAppHealth();
      setHealth(h);
      setHealthError(null);
    } catch (err) {
      setHealthError(formatIpcError(err));
    }
  }, [ipc]);

  const readinessQuery = useQuery<AiReadiness>('ai', 'readiness', (bridge) => bridge.aiGetReadiness(), {
    ipc,
  });
  const readiness: AiReadiness | null =
    readinessQuery.data ?? (readinessQuery.error ? fallbackReadiness(readinessQuery.error) : null);
  const readinessChecked = readinessQuery.data !== undefined || readinessQuery.error !== null;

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

  // One shared background revalidation timer for background Rust jobs (sync, AI).
  useEffect(() => queryStoreFor(ipc).startRevalidation(12000), [ipc]);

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

  const activeBudget = budgets.find((b) => b.id === activeBudgetId) ?? null;
  const currencyCode = activeBudget?.currencyCode ?? 'USD';

  const navigate = useCallback((tab: TabId) => {
    setToolsMenuOpen(false);
    setOverlay(null);
    switch (tab) {
      case 'transactions':
        setUncatOnly(false);
        setTxnAccountFilter(null);
        setRoute(null);
        break;
      case 'ai-chat':
        setRoute(null);
        setOverlay({ kind: 'mobile-agent' });
        break;
      default:
        setRoute(tab);
        break;
    }
  }, []);

  const closeRoute = useCallback(() => {
    if (route === 'banks') queryStoreFor(ipc).invalidate('banks', 'accounts');
    setRoute(null);
  }, [ipc, route]);

  const openLedger = useCallback(() => {
    setToolsMenuOpen(false);
    setOverlay(null);
    setRoute('ledger');
  }, []);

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
      invalidateDomains(
        ipc,
        'budgets',
        'accounts',
        'categories',
        'transactions',
        'budgetMonth',
        'goals',
        'banks',
        'ai',
      );
      setBudgetError(null);
    } catch (err) {
      setBudgetError(formatIpcError(err));
    }
  }, [ipc]);

  const sendPromptToAgent = useCallback((text: string) => {
    setAgentPrompt({ text, nonce: Date.now() });
  }, []);

  const actionHandlers = useMemo<AppActionHandlers>(
    () => ({
      openNewTransaction: () => setOverlay({ kind: 'transaction', txn: null }),
      openImport: () => navigate('import'),
      openExport: () => navigate('settings'),
      openSettings: () => navigate('settings'),
      openHelp: () => setOverlay({ kind: 'help' }),
      checkUpdates: () => {
        navigate('settings');
        setUpdatesCheckTrigger((n) => n + 1);
      },
      toggleTheme: () => toggleDark(),
      syncPlaid: async () => {
        try {
          const summaries = await ipc.plaidSyncNow(null);
          invalidateDomains(
            ipc,
            'banks',
            'accounts',
            'transactions',
            'budgetMonth',
            'categories',
            'goals',
            'ai',
          );
          const result = formatBankSyncSummaries(
            'plaid',
            summaries.map((s) => ({
              id: s.itemId,
              addedCount: s.addedCount,
              modifiedCount: s.modifiedCount,
              errorCode: s.errorCode,
              errorMessage: s.errorMessage,
            })),
          );
          setActionNotice(
            result.ok
              ? `Plaid sync finished for ${summaries.length} item(s); AI categorization is running automatically.`
              : `Plaid sync failed — ${result.text}`,
          );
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
          invalidateDomains(
            ipc,
            'budgets',
            'accounts',
            'categories',
            'transactions',
            'budgetMonth',
            'goals',
          );
          setActionNotice(`Undid change batch: ${res.description || res.undoneBatchId}`);
        } catch (err) {
          setActionNotice(formatIpcError(err));
        }
      },
      navigate: (tab) => navigate(tab),
      openBudgetPlan: () => {
        if (activeBudgetId) {
          setOverlay({ kind: 'plan' });
        } else {
          navigate('budget');
        }
      },
      runAiCategorize: async () => {
        if (!activeBudgetId) return;
        try {
          await ipc.aiEnqueueCategorizeJob(activeBudgetId);
          invalidateDomains(ipc, 'ai');
          setActionNotice('AI categorization job queued — suggestions appear inline in your feed.');
        } catch (err) {
          setActionNotice(formatIpcError(err));
        }
      },
      openPlaidConnect: () => navigate('banks'),
    }),
    [ipc, activeBudgetId, toggleDark, navigate],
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
      togglePalette: () =>
        setOverlay((cur) => (cur?.kind === 'palette' ? null : { kind: 'palette' })),
    };
    const trigger = createDedupedActionTrigger(proxy);
    const cleanupKeys = setupGlobalShortcutListener(proxy, { trigger });
    let cleanupMenu: (() => void) | undefined;
    let cancelled = false;
    void setupMenuListener(proxy, { trigger }).then((fn) => {
      if (cancelled) fn();
      else cleanupMenu = fn;
    });
    const onOpenPlan = () => setOverlay({ kind: 'plan' });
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
    invalidateDomains(ipc, 'ai', 'transactions', 'budgetMonth', 'accounts', 'categories', 'goals', 'banks');
    if (landingTab === 'import') setRoute('import');
    else if (landingTab === 'banks') setRoute('banks');
  }

  const aiGateNeeded = readinessChecked && readiness !== null && !readiness.ready && !onboardingOpen;
  const ws: Workspace = {
    ipc,
    budgetId: activeBudgetId || null,
    currencyCode,
    activeBudget,
    navigate,
  };

  const openTransactionOverlay = overlay?.kind === 'transaction' ? overlay : null;
  const txnAccountsQuery = useQuery<AccountWithBalance[]>(
    'accounts',
    `openAccounts:${activeBudgetId}`,
    (bridge) => bridge.listAccounts(activeBudgetId).then((list) => list.filter((a) => !a.isClosed)),
    { enabled: Boolean(openTransactionOverlay && activeBudgetId), ipc },
  );
  const txnModalAccounts = txnAccountsQuery.data;

  const pageBodies = buildPageBodies({
    activeBudgetId,
    activeBudget,
    health,
    healthError,
    updatesCheckTrigger,
    txnAccountFilter,
    uncatOnly,
    showBudgetHistory,
    onRefreshHealth: refreshHealth,
    onBudgetsChanged: handleBudgetsChanged,
    onReopenOnboarding: () => {
      setRoute(null);
      setOnboardingOpen(true);
    },
    onToggleBudgetHistory: () => {
      setShowBudgetHistory((s) => !s);
      if (!showBudgetHistory) queryStoreFor(ipc).invalidate('transactions');
    },
    navigate,
    setRoute,
    setUncatOnly,
    setTxnAccountFilter,
    sendPromptToAgent,
  });

  const activeModalDef = route ? pageModalFor(route) : undefined;
  const topBarTitle = route ? (pageModalFor(route)?.title ?? 'Activity') : 'Activity';

  return (
    <WorkspaceProvider value={ws}>
      <div className="flex h-screen w-screen overflow-hidden bg-slate-50 text-slate-900 dark:bg-slate-950 dark:text-slate-100">
        {/* Persistent sidebar navigation */}
        <AppHeader
          dark={dark}
          onToggleDark={toggleDark}
          budgets={budgets}
          activeBudget={activeBudget}
          activeBudgetId={activeBudgetId}
          onSelectBudget={(id) => {
            setActiveBudgetId(id);
            setUncatOnly(false);
            setTxnAccountFilter(null);
            invalidateDomains(
              ipc,
              'accounts',
              'categories',
              'transactions',
              'budgetMonth',
              'goals',
              'banks',
            );
          }}
          navigate={navigate}
          activeRoute={route}
          toolsMenuOpen={toolsMenuOpen}
          onToggleToolsMenu={() => setToolsMenuOpen((o) => !o)}
          onCloseToolsMenu={() => setToolsMenuOpen(false)}
          onOpenLedger={openLedger}
          onOpenNewBudget={() => {
            setToolsMenuOpen(false);
            setOverlay({ kind: 'new-budget' });
          }}
          onOpenHelp={() => setOverlay({ kind: 'help' })}
        />

        <div className="flex min-w-0 flex-1 flex-col">
          <AppTopBar
            title={topBarTitle}
            subtitle={route ? 'Workspace' : (activeBudget?.name ?? 'Workspace')}
            updatePill={updatePill}
            onUpdatePillClick={() => {
              navigate('settings');
              setUpdatesCheckTrigger((n) => n + 1);
            }}
            onDismissUpdate={() => setUpdatePill(null)}
            onOpenPalette={() => setOverlay({ kind: 'palette' })}
            onOpenNewTransaction={() => setOverlay({ kind: 'transaction', txn: null })}
          />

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
                    onOpenTransaction={(txn) => setOverlay({ kind: 'transaction', txn })}
                    onOpenBudgetGrid={() => navigate('budget')}
                    onOpenGoalsModal={() => navigate('goals-bills')}
                    onAskAgent={sendPromptToAgent}
                  />
                </div>
              </div>
              <div className="hidden min-h-0 lg:block">
                <AgentPanel
                  readiness={readiness}
                  externalPrompt={agentPrompt}
                  onOpenAiSettings={() => navigate('ai-settings')}
                />
              </div>
              {/* Mobile / narrow-screen agent dock button opens AI chat in a modal */}
              <div className="fixed right-4 bottom-4 z-20 lg:hidden">
                <Button size="sm" onClick={() => navigate('ai-chat')}>
                  <Sparkles className="h-3.5 w-3.5" aria-hidden="true" /> Agent
                </Button>
              </div>
            </div>
          ) : (
            <div className="flex h-full flex-col items-center justify-center p-8 text-center">
              <Wallet className="mb-3 h-8 w-8 text-slate-400" aria-hidden="true" />
              <p className="text-sm font-medium">Create a budget to get started</p>
              <Button className="mt-3" size="sm" onClick={() => setOverlay({ kind: 'new-budget' })}>
                <Plus className="h-4 w-4" /> New budget
              </Button>
            </div>
          )}
        </main>
        </div>

        {/* Contextual page modals rendered from the PAGES registry */}
        {route && activeModalDef && (!pageRequiresBudget(route) || activeBudgetId) && (
          <ModalShell
            title={activeModalDef.title}
            description={activeModalDef.description}
            size={activeModalDef.size}
            onClose={closeRoute}
          >
            {pageBodies[route]}
          </ModalShell>
        )}

        {/* Shared overlay slot: only one overlay can be open at a time */}
        {overlay?.kind === 'mobile-agent' && (
          <ModalShell
            title="Budget Agent"
            description="Ask questions, review proposals, and track goals."
            size="lg"
            onClose={() => setOverlay(null)}
          >
            <div className="h-[72vh]">
              <AgentPanel
                readiness={readiness}
                externalPrompt={agentPrompt}
                onOpenAiSettings={() => {
                  setOverlay(null);
                  navigate('ai-settings');
                }}
              />
            </div>
          </ModalShell>
        )}

        {overlay?.kind === 'palette' && (
          <Suspense fallback={null}>
            <CommandPalette
              open
              onClose={() => setOverlay((cur) => (cur?.kind === 'palette' ? null : cur))}
              handlers={actionHandlers}
            />
          </Suspense>
        )}
        {overlay?.kind === 'help' && (
          <Suspense fallback={null}>
            <HelpShortcutsModal
              open
              onClose={() => setOverlay((cur) => (cur?.kind === 'help' ? null : cur))}
            />
          </Suspense>
        )}

        {overlay?.kind === 'plan' && activeBudgetId && (
          <Suspense fallback={null}>
            <BudgetPlanModal
              ipc={ipc}
              budgetId={activeBudgetId}
              open
              onClose={() => setOverlay(null)}
              onApplied={() => {
                setOverlay(null);
                invalidateDomains(ipc, 'transactions', 'budgetMonth', 'accounts', 'goals');
              }}
            />
          </Suspense>
        )}

        {overlay?.kind === 'transaction' && (
          txnModalAccounts && txnModalAccounts.length > 0 && activeBudgetId ? (
            <Suspense fallback={null}>
              <TransactionModal
                ipc={ipc}
                budgetId={activeBudgetId}
                accounts={txnModalAccounts}
                currencyCode={currencyCode}
                existing={overlay.txn}
                onClose={() => setOverlay(null)}
                onSaved={async () => {
                  setOverlay(null);
                  invalidateDomains(ipc, 'transactions', 'budgetMonth', 'accounts', 'categories', 'goals');
                }}
              />
            </Suspense>
          ) : (
            <ModalShell
              title="New transaction"
              description="Create an account first before recording a transaction."
              onClose={() => setOverlay(null)}
            >
              <Card>
                <CardHeader title="No open accounts yet" />
                <CardContent className="space-y-4">
                  <p className="text-sm text-slate-600 dark:text-slate-300">
                    This budget has no open accounts yet. Add a checking, savings, cash, or credit card account (or
                    import a CSV / connect Plaid) first.
                  </p>
                  <div className="flex flex-wrap justify-end gap-2">
                    <Button type="button" variant="secondary" onClick={() => setOverlay(null)}>
                      Close
                    </Button>
                    <Button
                      type="button"
                      onClick={() => {
                        setOverlay(null);
                        navigate('accounts');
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

        {overlay?.kind === 'new-budget' && (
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
                  onCancel={() => setOverlay(null)}
                  onCreate={async (name, currency) => {
                    const created = await ipc.createBudget(name, currency);
                    await refreshBudgets();
                    setActiveBudgetId(created.id);
                    invalidateDomains(ipc, 'budgets', 'accounts', 'categories', 'transactions', 'budgetMonth', 'goals');
                    setOverlay(null);
                  }}
                />
              </CardContent>
            </Card>
          </div>
        )}

        {onboardingOpen && (
          <Suspense fallback={null}>
            <OnboardingWizard budgets={budgets} onCompleted={handleOnboardingCompleted} />
          </Suspense>
        )}

        {aiGateNeeded && readiness && (
          <AiActivationGate
            ipc={ipc}
            readiness={readiness}
            onActivated={(r) => {
              queryStoreFor(ipc).set('readiness', 'ai', r);
            }}
          />
        )}
      </div>
    </WorkspaceProvider>
  );
}

export default App;
