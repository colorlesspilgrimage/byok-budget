import {
  ArrowLeftRight,
  BarChart3,
  BrainCircuit,
  FileSpreadsheet,
  Landmark,
  Building2,
  Target,
  MessageSquare,
  ListChecks,
  Settings,
  Sparkles,
  Wallet,
  type LucideIcon,
} from 'lucide-react';
import { clsx } from 'clsx';

export type TabId =
  | 'budget'
  | 'transactions'
  | 'accounts'
  | 'banks'
  | 'goals-bills'
  | 'import'
  | 'rules'
  | 'reports'
  | 'ai-review'
  | 'ai-chat'
  | 'ai-settings'
  | 'settings';

interface NavItem {
  id: TabId;
  label: string;
  icon: LucideIcon;
}

export const NAV_ITEMS: NavItem[] = [
  { id: 'budget', label: 'Budget', icon: Wallet },
  { id: 'transactions', label: 'Transactions', icon: ArrowLeftRight },
  { id: 'accounts', label: 'Accounts', icon: Landmark },
  { id: 'banks', label: 'Banks & Sync', icon: Building2 },
  { id: 'goals-bills', label: 'Goals & Bills', icon: Target },
  { id: 'import', label: 'Import', icon: FileSpreadsheet },
  { id: 'rules', label: 'Rules', icon: ListChecks },
  { id: 'reports', label: 'Reports', icon: BarChart3 },
  { id: 'ai-review', label: 'AI Review', icon: Sparkles },
  { id: 'ai-chat', label: 'AI Chat', icon: MessageSquare },
  { id: 'ai-settings', label: 'AI Settings', icon: BrainCircuit },
  { id: 'settings', label: 'Settings', icon: Settings },
];

export function Sidebar({
  activeTab,
  onSelect,
}: {
  activeTab: TabId;
  onSelect: (tab: TabId) => void;
}) {
  return (
    <aside className="flex w-56 shrink-0 flex-col border-r border-slate-200 bg-slate-50 transition-colors duration-200 dark:border-slate-800 dark:bg-slate-950/60">
      <div className="flex items-center gap-2.5 px-5 py-5">
        <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-gradient-to-br from-accent-500 to-accent-700 text-sm font-bold text-white shadow-sm shadow-accent-600/25 transition-transform duration-200 hover:scale-105 dark:from-accent-500 dark:to-accent-700">
          B
        </div>
        <div>
          <div className="text-sm font-semibold text-slate-900 dark:text-slate-100">
            byok-budget
          </div>
          <div className="text-[11px] text-slate-500 dark:text-slate-400">Local-first · MIT</div>
        </div>
      </div>
      <nav aria-label="Primary" className="flex flex-col gap-1 px-3">
        {NAV_ITEMS.map((item) => {
          const Icon = item.icon;
          const active = item.id === activeTab;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelect(item.id)}
              aria-current={active ? 'page' : undefined}
              className={clsx(
                'group relative flex items-center gap-3 overflow-hidden rounded-lg px-3 py-2 text-left text-sm font-medium transition-all duration-200 ease-out cursor-pointer focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent-600',
                active
                  ? 'bg-accent-100 text-accent-900 shadow-xs dark:bg-accent-950/80 dark:text-accent-200'
                  : 'text-slate-600 hover:translate-x-0.5 hover:bg-slate-200/70 dark:text-slate-300 dark:hover:bg-slate-800',
              )}
            >
              {active && (
                <span
                  aria-hidden="true"
                  className="animate-nav-pill absolute inset-y-1.5 left-0 w-1 rounded-full bg-accent-600 dark:bg-accent-400"
                />
              )}
              <Icon
                className={clsx(
                  'h-4 w-4 shrink-0 transition-all duration-200',
                  active
                    ? 'text-accent-700 dark:text-accent-300'
                    : 'group-hover:scale-110 group-hover:text-accent-600 dark:group-hover:text-accent-400',
                )}
                aria-hidden="true"
              />
              {item.label}
            </button>
          );
        })}
      </nav>
      <div className="mt-auto px-4 py-4 text-[11px] leading-relaxed text-slate-400 dark:text-slate-500">
        Secrets never leave the Rust core. Envelope budget engine · Milestone M5 (v1.0.0).
      </div>
    </aside>
  );
}
