import {
  Landmark,
  ListChecks,
  Search,
  Sparkles,
  Target,
} from 'lucide-react';
import type { LucideIcon } from 'lucide-react';
import type { TabId } from './tabs';

export type PageModalSize = 'md' | 'lg' | 'xl' | '2xl';

export interface PageModalDef {
  title: string;
  description?: string;
  size: PageModalSize;
}

export interface PageToolsMenuDef {
  label: string;
  icon: LucideIcon;
  order: number;
}

export interface PageDef {
  tab: TabId;
  modal?: PageModalDef;
  toolsMenu?: PageToolsMenuDef;
  requiresBudget?: boolean;
}

/**
 * Single source of truth for every tab page: modal chrome and tools-menu entries.
 * `transactions` renders the base feed (no modal); `ai-chat` opens the mobile agent panel.
 */
export const PAGES: Record<TabId, PageDef> = {
  budget: {
    tab: 'budget',
    modal: {
      title: 'Envelope budget',
      description: 'Assign Ready to Assign cash, move money between envelopes, and generate AI budget plans.',
      size: '2xl',
    },
  },
  transactions: {
    tab: 'transactions',
  },
  accounts: {
    tab: 'accounts',
    modal: { title: 'Accounts', size: 'xl' },
    toolsMenu: { label: 'Accounts', icon: Landmark, order: 1 },
    requiresBudget: true,
  },
  banks: {
    tab: 'banks',
    modal: {
      title: 'Bank connections',
      description:
        'Connect banks with Plaid or SimpleFIN, map accounts, and sync. AI categorization runs automatically after sync.',
      size: 'xl',
    },
    requiresBudget: true,
  },
  'goals-bills': {
    tab: 'goals-bills',
    modal: {
      title: 'Goals & recurring bills',
      description: 'Your AI agent also tracks goal progress and proactively flags upcoming bills.',
      size: 'xl',
    },
    toolsMenu: { label: 'Goals & Bills', icon: Target, order: 2 },
    requiresBudget: true,
  },
  import: {
    tab: 'import',
    modal: {
      title: 'Import bank CSV',
      description: 'Imported transactions are automatically queued for AI categorization.',
      size: 'xl',
    },
    requiresBudget: true,
  },
  rules: {
    tab: 'rules',
    modal: { title: 'Categorization rules & merchant memory', size: 'xl' },
    toolsMenu: { label: 'Rules & merchant memory', icon: ListChecks, order: 4 },
    requiresBudget: true,
  },
  reports: {
    tab: 'reports',
    modal: { title: 'Reports', size: '2xl' },
    requiresBudget: true,
  },
  'ai-review': {
    tab: 'ai-review',
    modal: {
      title: 'AI Review queue',
      description: 'Review, batch-accept, or auto-apply high-confidence AI suggestions.',
      size: '2xl',
    },
    toolsMenu: { label: 'AI Review', icon: Sparkles, order: 5 },
  },
  'ai-chat': {
    tab: 'ai-chat',
  },
  'ai-settings': {
    tab: 'ai-settings',
    modal: {
      title: 'AI Providers, Keys & Privacy',
      description: 'Manage API keys, subscription OAuth tokens, models, cost caps, and privacy scopes.',
      size: 'xl',
    },
    toolsMenu: { label: 'AI Settings', icon: Sparkles, order: 6 },
  },
  settings: {
    tab: 'settings',
    modal: { title: 'Settings', size: 'xl' },
  },
};

/**
 * The full ledger is a modal reachable from the tools menu but has no navigation tab of
 * its own (the `transactions` tab closes pages back to the base feed), so it lives beside
 * the tab registry instead of inside `PAGES`.
 */
export const LEDGER_PAGE = {
  route: 'ledger',
  modal: {
    title: 'Transaction ledger',
    description: 'Full ledger with account, date, clearing, and review filters.',
    size: '2xl',
  } as PageModalDef,
  toolsMenu: {
    label: 'Full transaction ledger',
    icon: Search,
    order: 3,
  } as PageToolsMenuDef,
} as const;

export type PageRoute = TabId | 'ledger';
export type PageModalRoute = TabId | 'ledger';

export interface ToolsMenuEntry {
  key: string;
  label: string;
  icon: LucideIcon;
  tab: PageRoute;
}

/** Tools-menu entries derived from the page registry, in stable display order. */
export const TOOLS_MENU_ENTRIES: ToolsMenuEntry[] = [
  ...Object.values(PAGES)
    .filter((p) => p.toolsMenu)
    .map((p) => ({ key: p.tab, label: p.toolsMenu!.label, icon: p.toolsMenu!.icon, tab: p.tab as PageRoute, order: p.toolsMenu!.order })),
  { key: LEDGER_PAGE.route, ...LEDGER_PAGE.toolsMenu, tab: 'ledger' as PageRoute },
]
  .sort((a, b) => a.order - b.order)
  .map(({ key, label, icon, tab }) => ({ key, label, icon, tab }));

export function pageModalFor(route: PageModalRoute): PageModalDef | undefined {
  if (route === 'ledger') return LEDGER_PAGE.modal;
  return PAGES[route].modal;
}

export function pageRequiresBudget(route: PageModalRoute): boolean {
  if (route === 'ledger') return false;
  return PAGES[route].requiresBudget === true;
}
