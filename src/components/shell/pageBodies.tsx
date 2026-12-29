import { lazy, Suspense, type ReactNode } from 'react';
import type { PageRoute } from '../../lib/pages';
import type { TabId } from '../../lib/tabs';
import type { AppHealth, Budget } from '../../types';
import { UndoHistoryPanel } from '../ledger/UndoHistoryPanel';
import { Button } from '../ui/button';
import { History } from 'lucide-react';

const BudgetGrid = lazy(() => import('../budget/BudgetGrid').then((m) => ({ default: m.BudgetGrid })));
const TransactionsView = lazy(() =>
  import('../ledger/TransactionsView').then((m) => ({ default: m.TransactionsView })),
);
const AccountsView = lazy(() => import('../ledger/AccountsView').then((m) => ({ default: m.AccountsView })));
const BanksPage = lazy(() => import('../plaid/BanksPage').then((m) => ({ default: m.BanksPage })));
const GoalsBillsPage = lazy(() => import('../goals/GoalsBillsPage').then((m) => ({ default: m.GoalsBillsPage })));
const ImportWizard = lazy(() => import('../import/ImportWizard').then((m) => ({ default: m.ImportWizard })));
const RulesPage = lazy(() => import('../rules/RulesPage').then((m) => ({ default: m.RulesPage })));
const ReportsView = lazy(() => import('../reports/ReportsView').then((m) => ({ default: m.ReportsView })));
const AiReviewPage = lazy(() => import('../AiReviewPage').then((m) => ({ default: m.AiReviewPage })));
const AiSettingsPage = lazy(() => import('../ai/AiSettingsPage').then((m) => ({ default: m.AiSettingsPage })));
const SettingsPage = lazy(() => import('../SettingsPage').then((m) => ({ default: m.SettingsPage })));

function PageLoading() {
  return (
    <div role="status" className="p-4 text-sm text-slate-500 dark:text-slate-400">
      Loading…
    </div>
  );
}

export interface PageBodyArgs {
  activeBudgetId: string;
  activeBudget: Budget | null;
  health: AppHealth | null;
  healthError: string | null;
  updatesCheckTrigger: number;
  txnAccountFilter: string | null;
  uncatOnly: boolean;
  showBudgetHistory: boolean;
  onRefreshHealth: () => Promise<void>;
  onBudgetsChanged: (selectBudgetId?: string) => Promise<void> | void;
  onReopenOnboarding: () => void;
  onToggleBudgetHistory: () => void;
  navigate: (tab: TabId) => void;
  setRoute: (route: PageRoute | null) => void;
  setUncatOnly: (value: boolean) => void;
  setTxnAccountFilter: (accountId: string | null) => void;
  sendPromptToAgent: (text: string) => void;
}

/** Builds the body element for each route; modal chrome itself comes from the PAGES registry. */
export function buildPageBodies(args: PageBodyArgs): Partial<Record<PageRoute, ReactNode>> {
  const {
    activeBudgetId,
    activeBudget,
    health,
    healthError,
    updatesCheckTrigger,
    txnAccountFilter,
    uncatOnly,
    showBudgetHistory,
    onRefreshHealth,
    onBudgetsChanged,
    onReopenOnboarding,
    onToggleBudgetHistory,
    navigate,
    setRoute,
    setUncatOnly,
    setTxnAccountFilter,
    sendPromptToAgent,
  } = args;

  return {
    budget: (
      <Suspense fallback={<PageLoading />}>
        <div className="space-y-4">
          <BudgetGrid
            onOpenUncategorized={() => {
              setRoute(null);
              sendPromptToAgent('Help me review and categorize my uncategorized transactions.');
            }}
          />
          <div className="mx-auto max-w-6xl">
            <Button
              size="sm"
              variant="ghost"
              onClick={onToggleBudgetHistory}
              aria-expanded={showBudgetHistory}
            >
              <History className="h-3.5 w-3.5" aria-hidden="true" />
              {showBudgetHistory ? 'Hide undo history' : 'Show undo history'}
            </Button>
            {showBudgetHistory && <UndoHistoryPanel />}
          </div>
        </div>
      </Suspense>
    ),
    ledger: activeBudgetId ? (
      <Suspense fallback={<PageLoading />}>
        <TransactionsView
          initialAccountId={txnAccountFilter}
          uncategorizedOnly={uncatOnly}
          onClearUncategorizedFilter={() => setUncatOnly(false)}
        />
      </Suspense>
    ) : null,
    accounts: (
      <Suspense fallback={<PageLoading />}>
        <AccountsView
          onOpenAccountTransactions={(accountId) => {
            setTxnAccountFilter(accountId);
            setUncatOnly(false);
            setRoute('ledger');
          }}
          onNavigateToBudget={() => navigate('budget')}
        />
      </Suspense>
    ),
    banks: (
      <Suspense fallback={<PageLoading />}>
        <BanksPage />
      </Suspense>
    ),
    'goals-bills': (
      <Suspense fallback={<PageLoading />}>
        <GoalsBillsPage />
      </Suspense>
    ),
    import: (
      <Suspense fallback={<PageLoading />}>
        <ImportWizard />
      </Suspense>
    ),
    rules: (
      <Suspense fallback={<PageLoading />}>
        <RulesPage />
      </Suspense>
    ),
    reports: (
      <Suspense fallback={<PageLoading />}>
        <ReportsView />
      </Suspense>
    ),
    'ai-review': (
      <Suspense fallback={<PageLoading />}>
        <AiReviewPage />
      </Suspense>
    ),
    'ai-settings': (
      <Suspense fallback={<PageLoading />}>
        <AiSettingsPage />
      </Suspense>
    ),
    settings: (
      <Suspense fallback={<PageLoading />}>
        <SettingsPage
          health={health}
          healthError={healthError}
          onRefreshHealth={onRefreshHealth}
          activeBudget={activeBudget}
          onBudgetsChanged={onBudgetsChanged}
          onReopenOnboarding={onReopenOnboarding}
          updatesCheckTrigger={updatesCheckTrigger}
        />
      </Suspense>
    ),
  };
}
