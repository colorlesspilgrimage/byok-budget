import type { FormEvent } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import type { GroupMonthSummary } from '../../types';
import { formatMinorPlain } from '../../lib/money';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Input } from '../ui/input';
import type { BudgetEditingState } from './useBudgetEditing';

function moneyColorClass(minor: number): string {
  if (minor > 0) return 'bg-emerald-50 text-emerald-800 dark:bg-emerald-950/70 dark:text-emerald-300';
  if (minor < 0) return 'bg-red-50 text-red-700 dark:bg-red-950/70 dark:text-red-300';
  return 'bg-slate-100 text-slate-600 dark:bg-slate-800 dark:text-slate-300';
}

interface BudgetGroupSectionProps {
  group: GroupMonthSummary;
  showArchived: boolean;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  addingCategory: boolean;
  newCategoryName: string;
  onNewCategoryNameChange: (value: string) => void;
  onToggleAddCategory: () => void;
  onSubmitNewCategory: (name: string) => void;
  editing: BudgetEditingState;
  onMoveFromCategory: (categoryId: string) => void;
}

export function BudgetGroupSection({
  group,
  showArchived,
  collapsed,
  onToggleCollapsed,
  addingCategory,
  newCategoryName,
  onNewCategoryNameChange,
  onToggleAddCategory,
  onSubmitNewCategory,
  editing,
  onMoveFromCategory,
}: BudgetGroupSectionProps) {
  const {
    editingCatId,
    draftBudgeted,
    setDraftBudgeted,
    inputRefs,
    startEdit,
    commitBudgeted,
    onCellKeyDown,
  } = editing;
  const cats = group.categories.filter((c) => showArchived || !c.isArchived);
  return (
    <>
      <tr className="bg-slate-50/80 font-semibold dark:bg-slate-800/50">
        <td className="px-4 py-2">
          <button
            type="button"
            aria-expanded={!collapsed}
            aria-label={`Toggle group ${group.name}`}
            onClick={onToggleCollapsed}
            className="inline-flex items-center gap-1.5 text-slate-800 hover:text-accent-700 dark:text-slate-100 cursor-pointer"
          >
            {collapsed ? (
              <ChevronRight className="h-4 w-4" aria-hidden="true" />
            ) : (
              <ChevronDown className="h-4 w-4" aria-hidden="true" />
            )}
            {group.name}
          </button>
        </td>
        <td className="px-4 py-2 text-right tabular-nums">{formatMinorPlain(group.budgetedMinor)}</td>
        <td className="px-4 py-2 text-right tabular-nums">{formatMinorPlain(group.activityMinor)}</td>
        <td className="px-4 py-2 text-right tabular-nums">{formatMinorPlain(group.availableMinor)}</td>
        <td className="px-3 py-2 text-right">
          <button
            type="button"
            className="text-xs font-normal text-accent-700 hover:underline dark:text-accent-400 cursor-pointer"
            onClick={onToggleAddCategory}
          >
            + Category
          </button>
        </td>
      </tr>
      {addingCategory && (
        <tr className="bg-accent-50/40 dark:bg-accent-950/20">
          <td colSpan={5} className="px-4 py-2">
            <form
              className="flex items-center gap-2"
              onSubmit={(e: FormEvent) => {
                e.preventDefault();
                const name = newCategoryName.trim();
                if (!name) return;
                onSubmitNewCategory(name);
              }}
            >
              <Input
                aria-label={`New category name in ${group.name}`}
                placeholder="Category name"
                value={newCategoryName}
                onChange={(e) => onNewCategoryNameChange(e.target.value)}
                className="max-w-xs py-1 text-xs"
              />
              <Button type="submit" size="sm" disabled={!newCategoryName.trim()}>
                Add
              </Button>
            </form>
          </td>
        </tr>
      )}
      {!collapsed &&
        cats.map((cat) => (
          <tr key={cat.categoryId} className="hover:bg-slate-50/60 dark:hover:bg-slate-900/50">
            <td className="px-4 py-2 pl-8">
              <span className="text-slate-800 dark:text-slate-200">{cat.name}</span>
              {cat.isCreditCardPayment && (
                <Badge variant="accent" className="ml-2">Credit card</Badge>
              )}
              {cat.isArchived && (
                <Badge variant="neutral" className="ml-2">Archived</Badge>
              )}
            </td>
            <td className="px-4 py-1.5 text-right tabular-nums">
              {editingCatId === cat.categoryId ? (
                <Input
                  ref={(el) => {
                    if (el) inputRefs.current.set(cat.categoryId, el);
                    else inputRefs.current.delete(cat.categoryId);
                  }}
                  aria-label={`Budgeted for ${cat.name}`}
                  value={draftBudgeted}
                  onChange={(e) => setDraftBudgeted(e.target.value)}
                  onBlur={() => void commitBudgeted(cat)}
                  onKeyDown={(e) => onCellKeyDown(e, cat)}
                  autoFocus
                  className="w-28 px-2 py-1 text-right text-sm tabular-nums"
                />
              ) : (
                <button
                  type="button"
                  aria-label={`Edit budgeted for ${cat.name}`}
                  onClick={() => startEdit(cat)}
                  className="w-28 rounded px-2 py-1 text-right tabular-nums hover:bg-accent-50 hover:text-accent-800 dark:hover:bg-slate-800 cursor-text"
                >
                  {formatMinorPlain(cat.budgetedMinor)}
                </button>
              )}
            </td>
            <td className="px-4 py-2 text-right tabular-nums text-slate-600 dark:text-slate-400">
              {formatMinorPlain(cat.activityMinor)}
            </td>
            <td className="px-4 py-2 text-right">
              <span
                className={`inline-block min-w-20 rounded-md px-2 py-0.5 text-right text-xs font-semibold tabular-nums ${moneyColorClass(cat.availableMinor)}`}
              >
                {formatMinorPlain(cat.availableMinor)}
              </span>
            </td>
            <td className="px-3 py-2 text-right">
              <button
                type="button"
                aria-label={`Move money from ${cat.name}`}
                onClick={() => onMoveFromCategory(cat.categoryId)}
                className="text-xs text-slate-500 hover:text-accent-700 dark:text-slate-400 dark:hover:text-accent-300 cursor-pointer"
              >
                Move
              </button>
            </td>
          </tr>
        ))}
    </>
  );
}
