import { Plus, Search } from 'lucide-react';
import { Button } from '../ui/button';

export interface AppTopBarProps {
  title: string;
  subtitle?: string;
  updatePill: { version: string | null } | null;
  onUpdatePillClick: () => void;
  onDismissUpdate: () => void;
  onOpenPalette: () => void;
  onOpenNewTransaction: () => void;
}

export function AppTopBar({
  title,
  subtitle,
  updatePill,
  onUpdatePillClick,
  onDismissUpdate,
  onOpenPalette,
  onOpenNewTransaction,
}: AppTopBarProps) {
  return (
    <header className="flex h-14 shrink-0 items-center justify-between gap-3 border-b border-slate-200 bg-white/85 px-5 backdrop-blur-sm dark:border-slate-800 dark:bg-slate-900/85">
      <div className="min-w-0">
        <div className="text-[10px] font-medium tracking-[0.16em] text-slate-400 uppercase">
          {subtitle ?? 'Workspace'}
        </div>
        <h1 className="font-display truncate text-lg leading-tight font-medium text-slate-900 dark:text-slate-100">
          {title}
        </h1>
      </div>

      <div className="flex shrink-0 items-center gap-1.5">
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

        <button
          type="button"
          onClick={onOpenPalette}
          aria-label="Search / Cmd K"
          title="Search / Cmd K"
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs font-medium text-slate-600 transition-colors hover:border-slate-300 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-300 dark:hover:bg-slate-800"
        >
          <Search className="h-3.5 w-3.5" aria-hidden="true" />
          <span className="hidden sm:inline">Search</span>
          <kbd className="hidden rounded border border-slate-200 bg-slate-50 px-1 font-mono text-[10px] text-slate-500 sm:inline dark:border-slate-700 dark:bg-slate-900">
            ⌘K
          </kbd>
        </button>

        <Button size="sm" onClick={onOpenNewTransaction} data-testid="header-new-transaction">
          <Plus className="h-3.5 w-3.5" aria-hidden="true" /> Transaction
        </Button>
      </div>
    </header>
  );
}
