import type { ReactNode } from 'react';
import { clsx } from 'clsx';

type BadgeVariant = 'neutral' | 'success' | 'warning' | 'accent';

const styles: Record<BadgeVariant, string> = {
  neutral: 'bg-slate-100 text-slate-600 dark:bg-slate-800 dark:text-slate-300',
  success: 'bg-emerald-50 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
  warning: 'bg-amber-50 text-amber-800 dark:bg-amber-950 dark:text-amber-300',
  accent: 'bg-accent-50 text-accent-800 dark:bg-accent-950 dark:text-accent-300',
};

export function Badge({
  children,
  variant = 'neutral',
  className,
  title,
}: {
  children: ReactNode;
  variant?: BadgeVariant;
  className?: string;
  title?: string;
}) {
  return (
    <span
      title={title}
      className={clsx(
        'inline-flex items-center rounded px-1.5 py-0.5 text-[10px] font-semibold tracking-[0.08em] uppercase',
        styles[variant],
        className,
      )}
    >
      {children}
    </span>
  );
}
