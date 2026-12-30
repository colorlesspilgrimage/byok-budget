import type { ButtonHTMLAttributes } from 'react';
import { clsx } from 'clsx';

type Variant = 'primary' | 'secondary' | 'ghost' | 'destructive';
type Size = 'sm' | 'md';

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: Size;
}

const variantClasses: Record<Variant, string> = {
  primary:
    'bg-accent-700 text-[var(--rail-ink)] shadow-[0_1px_0_rgba(18,51,42,0.25)] hover:bg-accent-800 dark:bg-accent-600 dark:hover:bg-accent-500 border border-transparent',
  secondary:
    'bg-white text-slate-800 border border-slate-300 hover:border-slate-400 hover:bg-slate-50 dark:bg-slate-900 dark:text-slate-100 dark:border-slate-700 dark:hover:bg-slate-800',
  ghost:
    'bg-transparent text-slate-600 hover:bg-slate-100 border border-transparent dark:text-slate-300 dark:hover:bg-slate-800',
  destructive:
    'bg-red-700 text-[var(--rail-ink)] shadow-[0_1px_0_rgba(120,20,20,0.25)] hover:bg-red-800 border border-transparent dark:bg-red-700 dark:hover:bg-red-600',
};

const sizeClasses: Record<Size, string> = {
  sm: 'h-8 px-2.5 text-xs rounded-md',
  md: 'h-9 px-3.5 text-sm rounded-lg',
};

export function Button({
  variant = 'primary',
  size = 'md',
  className,
  type = 'button',
  ...props
}: ButtonProps) {
  return (
    <button
      type={type}
      className={clsx(
        'inline-flex cursor-pointer items-center justify-center gap-1.5 font-medium transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-600 disabled:cursor-not-allowed disabled:opacity-50',
        variantClasses[variant],
        sizeClasses[size],
        className,
      )}
      {...props}
    />
  );
}
