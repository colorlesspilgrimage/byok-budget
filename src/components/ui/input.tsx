import { forwardRef, type InputHTMLAttributes, type SelectHTMLAttributes } from 'react';
import { clsx } from 'clsx';

export const Input = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement>>(
  function Input({ className, ...props }, ref) {
    return (
      <input
        ref={ref}
        className={clsx(
          'w-full rounded-md border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 placeholder:text-slate-400 transition-colors duration-150 focus:border-accent-600 focus:outline-2 focus:outline-accent-600/25 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100 dark:focus:border-accent-400',
          className,
        )}
        {...props}
      />
    );
  },
);

export function Select({ className, ...props }: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <select
      className={clsx(
        'rounded-md border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 transition-colors duration-150 focus:border-accent-600 focus:outline-2 focus:outline-accent-600/25 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100 dark:focus:border-accent-400',
        className,
      )}
      {...props}
    />
  );
}
