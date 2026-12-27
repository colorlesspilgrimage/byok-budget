import { ExternalLink, X } from 'lucide-react';
import { Button } from '../ui/button';

const SHORTCUTS: Array<{ keys: string; action: string }> = [
  { keys: 'Ctrl/Cmd + K', action: 'Open Command Palette' },
  { keys: 'Ctrl/Cmd + N', action: 'New Transaction (from any page)' },
  { keys: 'Ctrl/Cmd + I', action: 'Import bank CSV wizard' },
  { keys: 'Ctrl/Cmd + E', action: 'Export Data (Settings export controls)' },
  { keys: 'Ctrl/Cmd + Shift + Z', action: 'Undo Last Budget Change (latest change batch)' },
  { keys: 'Ctrl/Cmd + Z', action: 'Undo Last Budget Change outside text fields; native text undo inside inputs, textareas, and contenteditable' },
  { keys: 'F1 or Ctrl/Cmd + /', action: 'Open Keyboard Shortcuts & Help' },
  { keys: 'Ctrl/Cmd + ,', action: 'Open Settings (macOS Cmd+,)' },
  { keys: 'ArrowUp / ArrowDown / Enter / Esc', action: 'Navigate and run commands in the Command Palette' },
];

export function HelpShortcutsModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  if (!open) return null;
  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Keyboard shortcuts and help"
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="animate-modal-in w-full max-w-2xl rounded-xl border border-slate-200 bg-white shadow-xl dark:border-slate-700 dark:bg-slate-900">
        <div className="flex items-center justify-between border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <div>
            <h2 className="text-base font-semibold text-slate-900 dark:text-slate-100">
              Keyboard shortcuts &amp; help
            </h2>
            <p className="text-xs text-slate-500 dark:text-slate-400">
              Native Edit → Undo always works normally inside text fields.
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close help"
            className="cursor-pointer rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
        <div className="max-h-[70vh] overflow-y-auto px-6 py-4">
          <table className="w-full text-left text-sm">
            <thead>
              <tr className="border-b border-slate-200 text-xs uppercase tracking-wide text-slate-500 dark:border-slate-700">
                <th className="py-2 pr-4 font-medium">Shortcut</th>
                <th className="py-2 font-medium">Action</th>
              </tr>
            </thead>
            <tbody>
              {SHORTCUTS.map((s) => (
                <tr key={s.keys} className="border-b border-slate-100 last:border-0 dark:border-slate-800">
                  <td className="py-2.5 pr-4 align-top font-mono text-xs text-accent-700 dark:text-accent-300">
                    {s.keys}
                  </td>
                  <td className="py-2.5 text-slate-700 dark:text-slate-200">{s.action}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-lg bg-slate-50 p-3 text-xs text-slate-600 dark:bg-slate-950 dark:text-slate-400">
            <span>
              Full guide: <code className="font-mono">docs/USER_GUIDE.md</code> in the repository (accounting,
              Plaid BYO, AI privacy, backups, and troubleshooting).
            </span>
            <a
              href="https://github.com/colorlesspilgrimage/byok-budget/blob/main/docs/USER_GUIDE.md"
              target="_blank"
              rel="noreferrer"
              className="inline-flex items-center gap-1 font-medium text-accent-700 hover:underline dark:text-accent-300"
            >
              Open online guide <ExternalLink className="h-3 w-3" aria-hidden="true" />
            </a>
          </div>
        </div>
        <div className="flex justify-end border-t border-slate-200 px-6 py-3 dark:border-slate-800">
          <Button size="sm" onClick={onClose}>
            Got it
          </Button>
        </div>
      </div>
    </div>
  );
}
