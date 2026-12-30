import { useEffect, type ReactNode } from 'react';
import { X } from 'lucide-react';
import { Button } from '../ui/button';

export function ModalShell({
  title,
  description,
  onClose,
  children,
  wide = false,
  size,
  testId,
}: {
  title: string;
  description?: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
  size?: 'md' | 'lg' | 'xl' | '2xl';
  testId?: string;
}) {
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onClose();
      }
    }
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const widthClass =
    size === 'md' || (!size && !wide)
      ? 'max-w-3xl'
      : size === '2xl'
        ? 'max-w-7xl'
        : size === 'xl' || wide
          ? 'max-w-6xl'
          : 'max-w-5xl';

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={title}
      data-testid={testId}
      className="animate-backdrop-in fixed inset-0 z-50 flex items-center justify-center bg-slate-950/45 p-4 backdrop-blur-[2px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className={`animate-modal-in flex max-h-[92vh] w-full ${widthClass} flex-col overflow-hidden rounded-2xl border border-slate-200 bg-slate-50 shadow-[0_24px_60px_-20px_rgba(18,51,42,0.45)] dark:border-slate-800 dark:bg-slate-950`}
      >
        <div className="flex items-start justify-between gap-4 border-b border-slate-200 bg-white px-6 py-4 dark:border-slate-800 dark:bg-slate-900">
          <div className="min-w-0">
            <div className="mb-1 text-[10px] font-medium tracking-[0.16em] text-slate-400 uppercase">
              byok-budget
            </div>
            <h2 className="font-display text-xl leading-tight font-medium text-slate-900 dark:text-slate-100">
              {title}
            </h2>
            {description && (
              <p className="mt-1 max-w-2xl text-xs text-slate-500 dark:text-slate-400">{description}</p>
            )}
          </div>
          <Button type="button" size="sm" variant="ghost" onClick={onClose} aria-label={`Close ${title}`}>
            <X className="h-4 w-4" aria-hidden="true" />
          </Button>
        </div>
        <div className="flex-1 overflow-y-auto p-6">{children}</div>
      </div>
    </div>
  );
}
