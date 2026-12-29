import { CURRENCIES } from '../../lib/money';
import { Input, Select } from '../ui/input';

export interface BudgetFormFieldsProps {
  nameId?: string;
  currencyId?: string;
  nameLabel?: string;
  currencyLabel?: string;
  name: string;
  currency: string;
  onNameChange: (value: string) => void;
  onCurrencyChange: (value: string) => void;
  namePlaceholder?: string;
  autoFocusName?: boolean;
}

/** Shared budget name + currency inputs used by onboarding and the new-budget dialog. */
export function BudgetFormFields({
  nameId = 'new-budget-name',
  currencyId = 'new-budget-currency',
  nameLabel = 'Budget name',
  currencyLabel = 'Currency',
  name,
  currency,
  onNameChange,
  onCurrencyChange,
  namePlaceholder = 'e.g. Household',
  autoFocusName = false,
}: BudgetFormFieldsProps) {
  return (
    <>
      <div>
        <label
          htmlFor={nameId}
          className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
        >
          {nameLabel}
        </label>
        <Input
          id={nameId}
          value={name}
          onChange={(e) => onNameChange(e.target.value)}
          placeholder={namePlaceholder}
          maxLength={100}
          autoFocus={autoFocusName}
        />
      </div>
      <div>
        <label
          htmlFor={currencyId}
          className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
        >
          {currencyLabel}
        </label>
        <Select
          id={currencyId}
          value={currency}
          onChange={(e) => onCurrencyChange(e.target.value)}
          className="w-full"
        >
          {CURRENCIES.map((c) => (
            <option key={c} value={c}>
              {c}
            </option>
          ))}
        </Select>
      </div>
    </>
  );
}
