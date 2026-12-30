import {
  Activity,
  BarChart3,
  Building2,
  FileSpreadsheet,
  HelpCircle,
  MoreHorizontal,
  Moon,
  Plus,
  Settings,
  Sun,
  Wallet,
} from 'lucide-react';
import type { Budget } from '../../types';
import type { TabId } from '../../lib/tabs';
import type { PageRoute } from '../../lib/pages';
import { TOOLS_MENU_ENTRIES } from '../../lib/pages';
import { isDemoBudget } from '../../types';
import { Badge } from '../ui/badge';

const NAV_ITEMS: Array<{ tab: TabId; label: string; icon: typeof Wallet }> = [
  { tab: 'transactions', label: 'Activity', icon: Activity },
  { tab: 'budget', label: 'Budget', icon: Wallet },
  { tab: 'banks', label: 'Banks', icon: Building2 },
  { tab: 'reports', label: 'Reports', icon: BarChart3 },
  { tab: 'import', label: 'Import', icon: FileSpreadsheet },
];

export interface AppHeaderProps {
  dark: boolean;
  onToggleDark: () => void;
  budgets: Budget[];
  activeBudget: Budget | null;
  activeBudgetId: string;
  onSelectBudget: (id: string) => void;
  navigate: (tab: TabId) => void;
  activeRoute: PageRoute | null;
  toolsMenuOpen: boolean;
  onToggleToolsMenu: () => void;
  onCloseToolsMenu: () => void;
  onOpenLedger: () => void;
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
  activeRoute,
  toolsMenuOpen,
  onToggleToolsMenu,
  onCloseToolsMenu,
  onOpenLedger,
  onOpenNewBudget,
  onOpenHelp,
}: AppHeaderProps) {
  const isActive = (tab: TabId) =>
    tab === 'transactions' ? activeRoute === null || activeRoute === 'transactions' : activeRoute === tab;

  return (
    <aside
      aria-label="Sidebar"
      className="flex h-full w-[72px] shrink-0 flex-col bg-[var(--rail)] text-[var(--rail-ink)] xl:w-[248px]"
    >
      {/* Brand + budget switcher */}
      <header className="shrink-0">
        <div className="flex items-center gap-2.5 px-3 py-4 xl:px-4">
          <span className="font-display flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[var(--rail-raised)] text-xl font-semibold text-[var(--rail-ink)] shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]">
            b
          </span>
          <div className="hidden min-w-0 leading-tight xl:block">
            <div className="truncate text-[13px] font-semibold tracking-tight">byok-budget</div>
            <div className="text-[10px] tracking-[0.14em] text-[var(--rail-muted)] uppercase">
              Local-first ledger
            </div>
          </div>
        </div>

        {/* Budget switcher */}
        <div className="hidden px-3 pb-3 xl:block">
        <label
          htmlFor="budget-selector"
          className="mb-1.5 block text-[10px] font-medium tracking-[0.12em] text-[var(--rail-muted)] uppercase"
        >
          Active budget
        </label>
        <select
          id="budget-selector"
          aria-label="Active budget"
          value={activeBudgetId}
          onChange={(e) => onSelectBudget(e.target.value)}
          className="w-full rounded-md border border-[var(--rail-ink)]/10 bg-[var(--rail-ink)]/[0.06] px-2.5 py-2 text-xs font-medium text-[var(--rail-ink)] outline-none transition-colors focus:border-accent-400 [&>option]:text-slate-900"
        >
          {budgets.length === 0 && <option value="">No budgets yet</option>}
          {budgets.map((b) => (
            <option key={b.id} value={b.id}>
              {b.name}
            </option>
          ))}
        </select>
        <div className="mt-2 flex flex-wrap gap-1">
          {activeBudget && <Badge variant="accent">{activeBudget.currencyCode}</Badge>}
          {isDemoBudget(activeBudget) && <Badge variant="warning">DEMO DATA</Badge>}
        </div>
        </div>
      </header>

      {/* Primary navigation */}
      <nav aria-label="Primary" className="flex flex-col gap-0.5 px-2">
        {NAV_ITEMS.map(({ tab, label, icon: Icon }) => {
          const active = isActive(tab);
          return (
            <button
              key={tab}
              type="button"
              onClick={() => navigate(tab)}
              title={label}
              aria-current={active ? 'page' : undefined}
              className={`flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] transition-colors ${
                active
                  ? 'bg-[var(--rail-raised)] font-semibold text-[var(--rail-ink)] ring-1 ring-[var(--rail-ink)]/10 ring-inset'
                  : 'font-medium text-[var(--rail-muted)] hover:bg-[var(--rail-ink)]/5 hover:text-[var(--rail-ink)]'
              }`}
            >
              <Icon className="h-4 w-4 shrink-0" aria-hidden="true" />
              <span className="hidden truncate xl:inline">{label}</span>
            </button>
          );
        })}
      </nav>

      {/* Tools registry */}
      <div className="relative mt-4 px-2">
        <div className="hidden px-2 pb-1.5 text-[10px] tracking-[0.14em] text-[var(--rail-muted)] uppercase xl:block">
          Tools
        </div>
        <button
          type="button"
          aria-label="More tools and pages"
          aria-expanded={toolsMenuOpen}
          title="More tools and pages"
          onClick={onToggleToolsMenu}
          className="flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] font-medium text-[var(--rail-muted)] transition-colors hover:bg-[var(--rail-ink)]/5 hover:text-[var(--rail-ink)]"
        >
          <MoreHorizontal className="h-4 w-4 shrink-0" aria-hidden="true" />
          <span className="hidden truncate xl:inline">More tools and pages</span>
        </button>
        {toolsMenuOpen && (
          <>
            <div className="fixed inset-0 z-30" onClick={onCloseToolsMenu} />
            <div
              role="menu"
              className="animate-palette-in absolute bottom-full left-2 z-40 mb-1 w-56 rounded-xl border border-slate-200 bg-white py-1 shadow-xl dark:border-slate-700 dark:bg-slate-900"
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

      {/* Footer utilities */}
      <div className="mt-auto flex flex-col gap-0.5 border-t border-[var(--rail-ink)]/10 px-2 py-3">
        <button
          type="button"
          onClick={() => navigate('settings')}
          aria-label="Settings"
          title="Settings"
          className="flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] font-medium text-[var(--rail-muted)] transition-colors hover:bg-[var(--rail-ink)]/5 hover:text-[var(--rail-ink)]"
        >
          <Settings className="h-4 w-4 shrink-0" aria-hidden="true" />
          <span className="hidden truncate xl:inline">Settings</span>
        </button>
        <button
          type="button"
          onClick={onOpenHelp}
          aria-label="Keyboard shortcuts and help"
          title="Keyboard shortcuts and help"
          className="flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] font-medium text-[var(--rail-muted)] transition-colors hover:bg-[var(--rail-ink)]/5 hover:text-[var(--rail-ink)]"
        >
          <HelpCircle className="h-4 w-4 shrink-0" aria-hidden="true" />
          <span className="hidden truncate xl:inline">Help &amp; shortcuts</span>
        </button>
        <button
          type="button"
          onClick={onToggleDark}
          aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}
          title={dark ? 'Switch to light theme' : 'Switch to dark theme'}
          className="flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] font-medium text-[var(--rail-muted)] transition-colors hover:bg-[var(--rail-ink)]/5 hover:text-[var(--rail-ink)]"
        >
          {dark ? (
            <Sun className="h-4 w-4 shrink-0" aria-hidden="true" />
          ) : (
            <Moon className="h-4 w-4 shrink-0" aria-hidden="true" />
          )}
          <span className="hidden truncate xl:inline">{dark ? 'Light theme' : 'Dark theme'}</span>
        </button>
      </div>
    </aside>
  );
}
