import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { Search } from 'lucide-react';
import type { AppActionHandlers } from '../../lib/menuEvents';
import { dispatchAppAction } from '../../lib/menuEvents';
import type { TabId } from '../../lib/tabs';

export interface CommandItem {
  id: string;
  label: string;
  keywords: string;
  run: () => void;
}

const PAGE_TARGETS: Array<[TabId, string]> = [
  ['budget', 'Budget'],
  ['transactions', 'Transactions'],
  ['accounts', 'Accounts'],
  ['banks', 'Banks & Sync'],
  ['goals-bills', 'Goals & Bills'],
  ['import', 'Import'],
  ['rules', 'Rules'],
  ['reports', 'Reports'],
  ['ai-review', 'AI Review'],
  ['ai-chat', 'AI Chat'],
  ['ai-settings', 'AI Settings'],
  ['settings', 'Settings'],
];

export function buildPaletteCommands(handlers: AppActionHandlers): CommandItem[] {
  const act = (action: string) => () => dispatchAppAction(action, handlers);
  const go = (tab: TabId) => () => handlers.navigate(tab);

  return [
    { id: 'new-transaction', label: 'New transaction', keywords: 'create add txn spending', run: act('new-transaction') },
    { id: 'undo-last', label: 'Undo last change', keywords: 'revert budget batch undo', run: act('budget-undo') },
    { id: 'sync-plaid', label: 'Sync Plaid banks now', keywords: 'bank refresh plaid sync', run: act('sync-plaid') },
    { id: 'ai-categorize', label: 'Run AI categorization', keywords: 'ai categorize transactions', run: act('ai-categorize') },
    { id: 'open-budget-plan', label: 'Open AI Budget Plan', keywords: 'ai plan budget proposal', run: act('open-budget-plan') },
    { id: 'export-csv', label: 'Export transactions CSV', keywords: 'export csv download settings', run: act('export') },
    { id: 'toggle-theme', label: 'Toggle theme', keywords: 'dark light mode appearance', run: act('toggle-theme') },
    { id: 'plaid-connect', label: 'Open Plaid connect', keywords: 'connect bank link plaid', run: act('plaid-connect') },
    { id: 'check-updates', label: 'Check for updates', keywords: 'update version release', run: act('check-updates') },
    { id: 'keyboard-help', label: 'Keyboard shortcuts help', keywords: 'help shortcuts hotkeys f1', run: act('open-help') },
    ...PAGE_TARGETS.map(([tab, label]) => ({
      id: `go-${tab}`,
      label: `Go to ${label}`,
      keywords: `navigate page open ${label.toLowerCase()}`,
      run: go(tab),
    })),
  ];
}

export function filterCommands(commands: CommandItem[], query: string): CommandItem[] {
  const q = query.trim().toLowerCase();
  if (!q) return commands;
  const terms = q.split(/\s+/).filter(Boolean);
  return commands.filter((cmd) => {
    const hay = `${cmd.label} ${cmd.keywords}`.toLowerCase();
    return terms.every((term) => hay.includes(term));
  });
}

export function CommandPalette({
  open,
  onClose,
  handlers,
}: {
  open: boolean;
  onClose: () => void;
  handlers: AppActionHandlers;
}) {
  const [query, setQuery] = useState('');
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const commands = useMemo(() => buildPaletteCommands(handlers), [handlers]);
  const filtered = useMemo(() => filterCommands(commands, query), [commands, query]);

  useEffect(() => {
    if (open) {
      setQuery('');
      setSelectedIndex(0);
      const t = setTimeout(() => inputRef.current?.focus(), 0);
      return () => clearTimeout(t);
    }
  }, [open]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [query]);

  if (!open) return null;

  function runItem(item: CommandItem | undefined) {
    if (!item) return;
    onClose();
    item.run();
  }

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setSelectedIndex((i) => (filtered.length ? (i + 1) % filtered.length : 0));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setSelectedIndex((i) => (filtered.length ? (i - 1 + filtered.length) % filtered.length : 0));
    } else if (e.key === 'Enter') {
      e.preventDefault();
      runItem(filtered[selectedIndex] ?? filtered[0]);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Command palette"
      className="fixed inset-0 animate-backdrop-in z-50 flex items-start justify-center bg-black/40 px-4 pt-24"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
      onKeyDown={onKeyDown}
    >
      <div className="animate-palette-in w-full max-w-xl overflow-hidden rounded-xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900">
        <div className="flex items-center gap-2 border-b border-slate-200 px-4 py-3 dark:border-slate-800">
          <Search className="h-4 w-4 text-slate-400" aria-hidden="true" />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="command-palette-list"
            aria-label="Command search"
            placeholder="Type a command or page..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            className="w-full bg-transparent text-sm text-slate-900 outline-none placeholder:text-slate-400 dark:text-slate-100"
          />
          <kbd className="rounded border border-slate-200 px-1.5 py-0.5 text-[10px] text-slate-500 dark:border-slate-700 dark:text-slate-400">
            Esc
          </kbd>
        </div>
        <ul id="command-palette-list" role="listbox" aria-label="Commands" className="max-h-80 overflow-y-auto p-2">
          {filtered.length === 0 && (
            <li className="px-3 py-4 text-center text-sm text-slate-500 dark:text-slate-400">
              No matching commands
            </li>
          )}
          {filtered.map((item, idx) => {
            const active = idx === selectedIndex;
            return (
              <li key={item.id} role="option" aria-selected={active}>
                <button
                  type="button"
                  onMouseEnter={() => setSelectedIndex(idx)}
                  onClick={() => runItem(item)}
                  className={`flex w-full cursor-pointer items-center justify-between rounded-lg px-3 py-2 text-left text-sm ${
                    active
                      ? 'bg-accent-100 text-accent-900 dark:bg-accent-950 dark:text-accent-100'
                      : 'text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800'
                  }`}
                >
                  <span>{item.label}</span>
                  {active && <span className="text-[11px] text-accent-700 dark:text-accent-300">Enter</span>}
                </button>
              </li>
            );
          })}
        </ul>
        <div className="border-t border-slate-200 px-4 py-2 text-[11px] text-slate-400 dark:border-slate-800 dark:text-slate-500">
          Use ↑ ↓ to navigate, Enter to run, Esc to close · {filtered.length} command{filtered.length === 1 ? '' : 's'}
        </div>
      </div>
    </div>
  );
}
