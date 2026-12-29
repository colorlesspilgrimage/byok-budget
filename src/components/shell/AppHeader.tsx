import { Building2, FileSpreadsheet, HelpCircle, Plus, Search, Sun, Moon, MoreHorizontal, BarChart3, Wallet } from 'lucide-react';
import type { Budget } from '../../types';
import type { TabId } from '../../lib/tabs';
import { isDemoBudget } from '../../types';
import { TOOLS_MENU_ENTRIES } from '../../lib/pages';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';

export interface AppHeaderProps {
  dark: boolean;
  onToggleDark: () => void;
  budgets: Budget[];
  activeBudget: Budget | null;
  activeBudgetId: string;
  onSelectBudget: (id: string) => void;
  navigate: (tab: TabId) => void;
  toolsMenuOpen: boolean;
  onToggleToolsMenu: () => void;
  onCloseToolsMenu: () => void;
  onOpenLedger: () => void;
  updatePill: { version: string | null } | null;
  onUpdatePillClick: () => void;
  onDismissUpdate: () => void;
  onOpenPalette: () => void;
  onOpenNewTransaction: () => void;
  onOpenNewBudget: () => void;
  onOpenHelp: () => void;
}

export function AppHeader({
  dark,
  onToggleDark,
  budgets,
  activeBudget,
  activeBudgetId,
  onSelectBudget,
  navigate,
  toolsMenuOpen,
  onToggleToolsMenu,
  onCloseToolsMenu,
  onOpenLedger,
  updatePill,
  onUpdatePillClick,
  onDismissUpdate,
  onOpenPalette,
  onOpenNewTransaction,
  onOpenNewBudget,
  onOpenHelp,
}: AppHeaderProps) {
  return (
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
          onChange={(e) => onSelectBudget(e.target.value)}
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
            <button type="button" onClick={onUpdatePillClick} className="cursor-pointer hover:underline">
              Update available{updatePill.version ? `: v${updatePill.version}` : ''}
            </button>
            <button
              type="button"
              aria-label="Dismiss update available notification"
              onClick={onDismissUpdate}
              className="cursor-pointer px-1"
            >
              ×
            </button>
          </span>
        )}

        <Button size="sm" onClick={onOpenNewTransaction} data-testid="header-new-transaction">
          <Plus className="h-3.5 w-3.5" aria-hidden="true" /> Transaction
        </Button>
        <Button size="sm" variant="secondary" onClick={() => navigate('banks')}>
          <Building2 className="h-3.5 w-3.5" aria-hidden="true" />
          <span className="hidden sm:inline">Banks</span>
        </Button>
        <Button size="sm" variant="secondary" onClick={() => navigate('budget')}>
          <Wallet className="h-3.5 w-3.5" aria-hidden="true" />
          <span className="hidden sm:inline">Budget</span>
        </Button>
        <Button size="sm" variant="secondary" onClick={() => navigate('import')}>
          <FileSpreadsheet className="h-3.5 w-3.5" aria-hidden="true" />
          <span className="hidden md:inline">Import</span>
        </Button>
        <Button size="sm" variant="secondary" onClick={() => navigate('reports')}>
          <BarChart3 className="h-3.5 w-3.5" aria-hidden="true" />
          <span className="hidden md:inline">Reports</span>
        </Button>

        <button
          type="button"
          onClick={onOpenPalette}
          aria-label="Search / Cmd K"
          title="Search / Cmd K"
          className="inline-flex cursor-pointer items-center gap-1 rounded-lg border border-slate-200 bg-white px-2 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-300 dark:hover:bg-slate-800"
        >
          <Search className="h-3.5 w-3.5" aria-hidden="true" />
          <span className="hidden xl:inline">Cmd K</span>
        </button>

        {/* More tools dropdown derived from the page registry */}
        <div className="relative">
          <button
            type="button"
            aria-label="More tools and pages"
            aria-expanded={toolsMenuOpen}
            onClick={onToggleToolsMenu}
            className="inline-flex cursor-pointer items-center rounded-lg border border-slate-200 px-2 py-1.5 text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            <MoreHorizontal className="h-4 w-4" aria-hidden="true" />
          </button>
          {toolsMenuOpen && (
            <>
              <div className="fixed inset-0 z-30" onClick={onCloseToolsMenu} />
              <div
                role="menu"
                className="absolute right-0 z-40 mt-1 w-52 rounded-xl border border-slate-200 bg-white py-1 shadow-lg dark:border-slate-700 dark:bg-slate-900"
              >
                {TOOLS_MENU_ENTRIES.map((entry) => {
                  const Icon = entry.icon;
                  return (
                    <button
                      key={entry.key}
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        if (entry.tab === 'ledger') onOpenLedger();
                        else navigate(entry.tab as TabId);
                      }}
                      className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-xs font-medium text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800"
                    >
                      <Icon className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
                      {entry.label}
                    </button>
                  );
                })}
                <div className="my-1 border-t border-slate-100 dark:border-slate-800" />
                <button
                  type="button"
                  role="menuitem"
                  onClick={onOpenNewBudget}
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
          onClick={() => navigate('settings')}
          aria-label="Settings"
          title="Settings"
          className="inline-flex cursor-pointer items-center rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
        >
          <span className="text-sm leading-none">⚙</span>
        </button>
        <button
          type="button"
          onClick={onOpenHelp}
          aria-label="Keyboard shortcuts and help"
          className="inline-flex cursor-pointer items-center rounded-lg border border-slate-200 px-2 py-1.5 text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
        >
          <HelpCircle className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
        <button
          type="button"
          onClick={onToggleDark}
          aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}
          className="inline-flex cursor-pointer items-center gap-1 rounded-lg border border-slate-200 px-2 py-1.5 text-xs font-medium text-slate-600 transition-all duration-200 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
        >
          {dark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
        </button>
      </div>
    </header>
  );
}
