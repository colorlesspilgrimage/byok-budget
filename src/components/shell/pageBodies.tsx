import type { ReactNode } from 'react';
import type { PageRoute } from '../../lib/pages';
import type { TabId } from '../../lib/tabs';
import type { AppHealth, Budget } from '../../types';
import { SettingsPage } from '../SettingsPage';
import { BanksPage } from '../plaid/BanksPage';
import { GoalsBillsPage } from '../goals/GoalsBillsPage';
import { BudgetGrid } from '../budget/BudgetGrid';
import { AccountsView } from '../ledger/AccountsView';
import { TransactionsView } from '../ledger/TransactionsView';
import { UndoHistoryPanel } from '../ledger/UndoHistoryPanel';
import { ReportsView } from '../reports/ReportsView';
import { ImportWizard } from '../import/ImportWizard';
import { RulesPage } from '../rules/RulesPage';
import { AiReviewPage } from '../AiReviewPage';
import { AiSettingsPage } from '../ai/AiSettingsPage';
import { Button } from '../ui/button';
import { History } from 'lucide-react';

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
    ),
    ledger: activeBudgetId ? (
      <TransactionsView
        initialAccountId={txnAccountFilter}
        uncategorizedOnly={uncatOnly}
        onClearUncategorizedFilter={() => setUncatOnly(false)}
      />
    ) : null,
    accounts: (
      <AccountsView
        onOpenAccountTransactions={(accountId) => {
          setTxnAccountFilter(accountId);
          setUncatOnly(false);
          setRoute('ledger');
        }}
        onNavigateToBudget={() => navigate('budget')}
      />
    ),
    banks: <BanksPage />,
    'goals-bills': <GoalsBillsPage />,
    import: <ImportWizard />,
    rules: <RulesPage />,
    reports: <ReportsView />,
    'ai-review': <AiReviewPage />,
    'ai-settings': <AiSettingsPage />,
    settings: (
      <SettingsPage
        health={health}
        healthError={healthError}
        onRefreshHealth={onRefreshHealth}
        activeBudget={activeBudget}
        onBudgetsChanged={onBudgetsChanged}
        onReopenOnboarding={onReopenOnboarding}
        updatesCheckTrigger={updatesCheckTrigger}
      />
    ),
  };
}
