import { describe, expect, it, vi } from 'vitest';
import {
  MENU_DEDUPE_MS,
  createDedupedActionTrigger,
  dispatchAppAction,
  isEditableTarget,
  setupMenuListener,
} from '../lib/menuEvents';
import { shouldAutoCheckOnStartup } from '../App';
import type { AppFlags } from '../types';

function makeHandlers() {
  return {
    openNewTransaction: vi.fn(),
    openImport: vi.fn(),
    openExport: vi.fn(),
    openSettings: vi.fn(),
    openHelp: vi.fn(),
    checkUpdates: vi.fn(),
    toggleTheme: vi.fn(),
    syncPlaid: vi.fn(),
    undoBudget: vi.fn(),
    navigate: vi.fn(),
    openBudgetPlan: vi.fn(),
    runAiCategorize: vi.fn(),
    openPlaidConnect: vi.fn(),
  };
}

describe('M6 menuEvents pure helpers', () => {
  it('dispatchAppAction maps all custom and navigation action strings', () => {
    const h = makeHandlers();
    dispatchAppAction('new-transaction', h);
    expect(h.openNewTransaction).toHaveBeenCalledTimes(1);

    dispatchAppAction('import', h);
    expect(h.openImport).toHaveBeenCalledTimes(1);

    dispatchAppAction('export', h);
    expect(h.openExport).toHaveBeenCalledTimes(1);

    dispatchAppAction('budget-undo', h);
    expect(h.undoBudget).toHaveBeenCalledTimes(1);

    dispatchAppAction('toggle-theme', h);
    expect(h.toggleTheme).toHaveBeenCalledTimes(1);

    dispatchAppAction('sync-plaid', h);
    expect(h.syncPlaid).toHaveBeenCalledTimes(1);

    dispatchAppAction('open-settings', h);
    expect(h.openSettings).toHaveBeenCalledTimes(1);

    dispatchAppAction('settings', h);
    expect(h.openSettings).toHaveBeenCalledTimes(2);

    dispatchAppAction('open-help', h);
    expect(h.openHelp).toHaveBeenCalledTimes(1);

    dispatchAppAction('help-shortcuts', h);
    expect(h.openHelp).toHaveBeenCalledTimes(2);

    dispatchAppAction('check-updates', h);
    expect(h.checkUpdates).toHaveBeenCalledTimes(1);

    dispatchAppAction('open-budget-plan', h);
    expect(h.openBudgetPlan).toHaveBeenCalledTimes(1);

    dispatchAppAction('ai-categorize', h);
    expect(h.runAiCategorize).toHaveBeenCalledTimes(1);

    dispatchAppAction('plaid-connect', h);
    expect(h.openPlaidConnect).toHaveBeenCalledTimes(1);

    const navCases: Array<[string, string]> = [
      ['nav:budget', 'budget'],
      ['nav:transactions', 'transactions'],
      ['nav:accounts', 'accounts'],
      ['nav:banks', 'banks'],
      ['nav:goals-bills', 'goals-bills'],
      ['nav:goals', 'goals-bills'],
      ['nav:import', 'import'],
      ['nav:rules', 'rules'],
      ['nav:reports', 'reports'],
      ['nav:ai-review', 'ai-review'],
      ['nav:ai-chat', 'ai-chat'],
      ['nav:ai-settings', 'ai-settings'],
      ['nav:settings', 'settings'],
    ];
    for (const [action, tab] of navCases) {
      dispatchAppAction(action, h);
      expect(h.navigate).toHaveBeenLastCalledWith(tab);
    }
    expect(h.navigate).toHaveBeenCalledTimes(navCases.length);

    // Unknown strings are a safe no-op.
    const before = h.openSettings.mock.calls.length;
    dispatchAppAction('not-a-real-action', h);
    expect(h.openSettings).toHaveBeenCalledTimes(before);
  });

  it('isEditableTarget detects input, textarea, and contenteditable', () => {
    const input = document.createElement('input');
    const textarea = document.createElement('textarea');
    const div = document.createElement('div');
    expect(isEditableTarget(input)).toBe(true);
    expect(isEditableTarget(textarea)).toBe(true);
    expect(isEditableTarget(div)).toBe(false);
    div.setAttribute('contenteditable', 'true');
    expect(isEditableTarget(div)).toBe(true);
    expect(isEditableTarget(null)).toBe(false);
  });

  it('dedupes menu + keydown double triggers within 300ms', async () => {
    let now = 10_000;
    const clock = () => now;
    const h = makeHandlers();
    const shared = createDedupedActionTrigger(h, MENU_DEDUPE_MS, clock);

    let menuCallback: ((ev: { payload: string }) => void) | null = null;
    const cleanup = await setupMenuListener(h, {
      listenFn: async (event, cb) => {
        expect(event).toBe('menu-action');
        menuCallback = cb;
        return () => {
          menuCallback = null;
        };
      },
      clock,
      trigger: shared,
    });

    const emitMenu = (payload: string) => {
      (menuCallback as unknown as ((ev: { payload: string }) => void) | null)?.({ payload });
    };

    emitMenu('budget-undo');
    // Simulated same keystroke also producing a webview keydown 20ms later:
    now += 20;
    shared('budget-undo');
    expect(h.undoBudget).toHaveBeenCalledTimes(1);

    // After 300ms window, a new explicit action runs again.
    now += 301;
    emitMenu('budget-undo');
    expect(h.undoBudget).toHaveBeenCalledTimes(2);

    // Different actions are not deduped against each other.
    emitMenu('open-help');
    expect(h.openHelp).toHaveBeenCalledTimes(1);

    cleanup();
    expect(menuCallback).toBeNull();
  });

  it('setupMenuListener is a no-op outside Tauri when no listenFn is injected', async () => {
    const cleanup = await setupMenuListener(makeHandlers());
    expect(typeof cleanup).toBe('function');
    cleanup();
  });

  it('shouldAutoCheckOnStartup only runs for opt-in flag in production builds', () => {
    const flags: AppFlags = {
      onboarding_completed: 'true',
      minimize_to_tray_on_close: 'false',
      notifications_enabled: 'false',
      auto_check_updates: 'false',
    };
    expect(shouldAutoCheckOnStartup(null, true)).toBe(false);
    expect(shouldAutoCheckOnStartup(flags, true)).toBe(false);
    expect(shouldAutoCheckOnStartup({ ...flags, auto_check_updates: 'true' }, false)).toBe(false);
    expect(shouldAutoCheckOnStartup({ ...flags, auto_check_updates: 'true' }, true)).toBe(true);
  });
});
