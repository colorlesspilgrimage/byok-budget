import type { Category, CategoryTree } from '../../types';
import { minorToDecimalString } from '../../lib/money';
import { Button } from '../ui/button';
import { Input, Select } from '../ui/input';
import type { SplitRowState } from './useTransactionForm';

export function GroupedCategoryOptions({ tree, categories, includeBlank }: { tree: CategoryTree; categories: Category[]; includeBlank: boolean }) {
  return (
    <>
      {includeBlank && <option value="">Uncategorized (default)</option>}
      {tree.groups.map((g) => {
        const inGroup = categories.filter((c) => c.groupId === g.id);
        if (inGroup.length === 0) return null;
        return (
          <optgroup key={g.id} label={g.name}>
            {inGroup.map((c) => (
              <option key={c.id} value={c.id}>{c.name}</option>
            ))}
          </optgroup>
        );
      })}
      {categories
        .filter((c) => !tree.groups.some((g) => g.id === c.groupId))
        .map((c) => (
          <option key={c.id} value={c.id}>{c.name}</option>
        ))}
    </>
  );
}

interface SplitRowsEditorProps {
  tree: CategoryTree;
  rows: SplitRowState[];
  options: Category[];
  disabled: boolean;
  totalMinor: number;
  finiteSplitSum: number;
  onUpdate: (index: number, patch: Partial<SplitRowState>) => void;
  onAdd: () => void;
  onRemove: (index: number) => void;
}

export function SplitRowsEditor({ tree, rows, options, disabled, totalMinor, finiteSplitSum, onUpdate, onAdd, onRemove }: SplitRowsEditorProps) {
  return (
    <div className="space-y-3 rounded-xl border border-slate-200 p-4 dark:border-slate-800">
      <div className="flex items-center justify-between text-xs text-slate-600 dark:text-slate-300">
        <span className="font-semibold">Splits</span>
        <span data-testid="split-remaining">
          Remaining: {minorToDecimalString(totalMinor - finiteSplitSum)} (total{' '}
          {minorToDecimalString(totalMinor)}, split sum {minorToDecimalString(finiteSplitSum)})
        </span>
      </div>

      {rows.map((row, i) => (
        <div key={i} className="grid grid-cols-1 gap-2 sm:grid-cols-12 sm:items-center">
          <div className="sm:col-span-5">
            <Select aria-label={`Split category ${i + 1}`} className="w-full" value={row.categoryId} disabled={disabled} onChange={(e) => onUpdate(i, { categoryId: e.target.value })}>
              <GroupedCategoryOptions tree={tree} categories={options} includeBlank={false} />
            </Select>
          </div>
          <div className="sm:col-span-3">
            <Input aria-label={`Split amount ${i + 1}`} inputMode="decimal" placeholder="0.00" value={row.amount} disabled={disabled} onChange={(e) => onUpdate(i, { amount: e.target.value })} />
          </div>
          <div className="sm:col-span-3">
            <Input aria-label={`Split memo ${i + 1}`} placeholder="Memo" value={row.memo} disabled={disabled} onChange={(e) => onUpdate(i, { memo: e.target.value })} />
          </div>
          <div className="sm:col-span-1">
            <Button type="button" size="sm" variant="ghost" aria-label={`Remove split ${i + 1}`} disabled={disabled || rows.length <= 2} onClick={() => onRemove(i)}>
              ✕
            </Button>
          </div>
        </div>
      ))}

      <Button type="button" size="sm" variant="secondary" disabled={disabled} onClick={onAdd}>
        Add split line
      </Button>
    </div>
  );
}
