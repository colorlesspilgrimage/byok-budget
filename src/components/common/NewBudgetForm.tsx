import { useState, type FormEvent } from 'react';
import { Plus } from 'lucide-react';
import { formatIpcError } from '../../lib/ipc';
import { BudgetFormFields } from './BudgetFormFields';
import { Button } from '../ui/button';

export function NewBudgetForm({
  onCreate,
  onCancel,
}: {
  onCreate: (name: string, currency: string) => Promise<void>;
  onCancel: () => void;
}) {
  const [name, setName] = useState('');
  const [currency, setCurrency] = useState('USD');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await onCreate(name, currency);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={(e) => void submit(e)} className="space-y-4">
      {error && (
        <p role="alert" className="text-sm text-red-600 dark:text-red-400">
          {error}
        </p>
      )}
      <BudgetFormFields
        name={name}
        currency={currency}
        onNameChange={setName}
        onCurrencyChange={setCurrency}
        autoFocusName
      />
      <div className="flex justify-end gap-2">
        <Button type="button" variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" disabled={busy || !name.trim()}>
          <Plus className="h-4 w-4" aria-hidden="true" /> Create budget
        </Button>
      </div>
    </form>
  );
}
