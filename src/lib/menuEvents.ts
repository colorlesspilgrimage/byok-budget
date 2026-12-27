import { isTauriRuntime } from './ipc';
import type { TabId } from '../components/Sidebar';

export const MENU_DEDUPE_MS = 300;

export interface AppActionHandlers {
  openNewTransaction: () => void;
  openImport: () => void;
  openExport: () => void;
  openSettings: () => void;
  openHelp: () => void;
  checkUpdates: () => void;
  toggleTheme: () => void;
  syncPlaid: () => void | Promise<void>;
  undoBudget: () => void | Promise<void>;
  navigate: (tab: TabId) => void;
  openBudgetPlan?: () => void;
  runAiCategorize?: () => void | Promise<void>;
  openPlaidConnect?: () => void;
}

const NAV_ACTION_MAP: Record<string, TabId> = {
  'nav:budget': 'budget',
  'nav:transactions': 'transactions',
  'nav:accounts': 'accounts',
  'nav:banks': 'banks',
  'nav:goals-bills': 'goals-bills',
  'nav:goals': 'goals-bills',
  'nav:import': 'import',
  'nav:rules': 'rules',
  'nav:reports': 'reports',
  'nav:ai-review': 'ai-review',
  'nav:ai-chat': 'ai-chat',
  'nav:ai-settings': 'ai-settings',
  'nav:settings': 'settings',
};

/** Pure mapping from menu-action / palette command IDs to application handlers. */
export function dispatchAppAction(action: string, handlers: AppActionHandlers): void {
  if (action in NAV_ACTION_MAP) {
    handlers.navigate(NAV_ACTION_MAP[action]);
    return;
  }
  switch (action) {
    case 'new-transaction':
      handlers.openNewTransaction();
      break;
    case 'import':
      handlers.openImport();
      break;
    case 'export':
      handlers.openExport();
      break;
    case 'budget-undo':
      void handlers.undoBudget();
      break;
    case 'toggle-theme':
      handlers.toggleTheme();
      break;
    case 'sync-plaid':
      void handlers.syncPlaid();
      break;
    case 'open-settings':
    case 'settings':
      handlers.openSettings();
      break;
    case 'open-help':
    case 'help-shortcuts':
      handlers.openHelp();
      break;
    case 'check-updates':
      handlers.checkUpdates();
      break;
    case 'open-budget-plan':
      if (handlers.openBudgetPlan) {
        handlers.openBudgetPlan();
      } else {
        handlers.navigate('budget');
        window.dispatchEvent(new CustomEvent('byok:open-budget-plan'));
      }
      break;
    case 'ai-categorize':
      void handlers.runAiCategorize?.();
      break;
    case 'plaid-connect':
      if (handlers.openPlaidConnect) {
        handlers.openPlaidConnect();
      } else {
        handlers.navigate('banks');
      }
      break;
    default:
      break;
  }
}

/** True when keyboard focus is inside a native text-editing surface. */
export function isEditableTarget(target: EventTarget | null): boolean {
  if (!target || typeof target !== 'object') return false;
  const el = target as { tagName?: string; isContentEditable?: boolean; getAttribute?: (n: string) => string | null };
  const tag = (el.tagName ?? '').toUpperCase();
  if (tag === 'INPUT' || tag === 'TEXTAREA') return true;
  if (el.isContentEditable) return true;
  if (typeof el.getAttribute === 'function' && el.getAttribute('contenteditable') === 'true') {
    return true;
  }
  return false;
}

export type ActionTrigger = (action: string) => void;

/**
 * Builds a dispatcher that ignores duplicate triggers of the same action within
 * `dedupeMs` (e.g. native menu accelerator + webview keydown both firing).
 */
export function createDedupedActionTrigger(
  handlers: AppActionHandlers,
  dedupeMs = MENU_DEDUPE_MS,
  clock: () => number = () => Date.now(),
): ActionTrigger {
  const lastRun = new Map<string, number>();
  return (action: string) => {
    const now = clock();
    const prev = lastRun.get(action);
    if (prev !== undefined && now - prev < dedupeMs) {
      return;
    }
    lastRun.set(action, now);
    dispatchAppAction(action, handlers);
  };
}

export type ListenFn = (
  event: string,
  callback: (event: { payload: string }) => void,
) => Promise<() => void>;

/**
 * Subscribes to native `"menu-action"` events. `listenFn` is injectable for tests;
 * outside the Tauri webview (and without an injected listenFn) it is a safe no-op.
 * Returns a cleanup function.
 */
export async function setupMenuListener(
  handlers: AppActionHandlers,
  options?: { listenFn?: ListenFn; dedupeMs?: number; clock?: () => number; trigger?: ActionTrigger },
): Promise<() => void> {
  const listenFn: ListenFn | undefined =
    options?.listenFn ??
    (isTauriRuntime()
      ? async (event, callback) => {
          const { listen } = await import('@tauri-apps/api/event');
          return listen<string>(event, callback);
        }
      : undefined);

  if (!listenFn) {
    return () => {};
  }

  const trigger =
    options?.trigger ??
    createDedupedActionTrigger(handlers, options?.dedupeMs ?? MENU_DEDUPE_MS, options?.clock);
  const unlisten = await listenFn('menu-action', (event) => {
    if (typeof event.payload === 'string') {
      trigger(event.payload);
    }
  });
  return unlisten;
}

/**
 * Global keyboard shortcuts registered at window level. Budget undo never
 * intercepts Cmd/Ctrl+Z inside text inputs, textareas, or contenteditable.
 * Returns cleanup function.
 */
export function setupGlobalShortcutListener(
  handlers: AppActionHandlers & { togglePalette?: () => void },
  options?: { target?: Window; dedupeMs?: number; clock?: () => number; trigger?: ActionTrigger },
): () => void {
  const win = options?.target ?? window;
  const trigger =
    options?.trigger ??
    createDedupedActionTrigger(handlers, options?.dedupeMs ?? MENU_DEDUPE_MS, options?.clock);

  const onKeyDown = (e: KeyboardEvent) => {
    const mod = e.metaKey || e.ctrlKey;
    const key = e.key.toLowerCase();
    const editable = isEditableTarget(e.target);

    if (mod && !e.shiftKey && key === 'k') {
      e.preventDefault();
      handlers.togglePalette?.();
      return;
    }
    if (mod && !e.shiftKey && key === 'n') {
      e.preventDefault();
      trigger('new-transaction');
      return;
    }
    if (mod && e.shiftKey && key === 'z') {
      e.preventDefault();
      trigger('budget-undo');
      return;
    }
    if (mod && !e.shiftKey && key === 'z') {
      if (editable) return; // Native text undo preserved.
      e.preventDefault();
      trigger('budget-undo');
      return;
    }
    if (e.key === 'F1' || (mod && key === '/')) {
      e.preventDefault();
      trigger('open-help');
      return;
    }
    if (mod && !e.shiftKey && key === ',') {
      e.preventDefault();
      trigger('open-settings');
      return;
    }
    if (mod && !e.shiftKey && !editable && key === 'i') {
      e.preventDefault();
      trigger('import');
      return;
    }
    if (mod && !e.shiftKey && !editable && key === 'e') {
      e.preventDefault();
      trigger('export');
      return;
    }
  };

  win.addEventListener('keydown', onKeyDown);
  return () => win.removeEventListener('keydown', onKeyDown);
}
