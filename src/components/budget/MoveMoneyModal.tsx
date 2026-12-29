import { useState } from 'react';
import type { CategoryMonthSummary } from '../../types';
import { formatIpcError } from '../../lib/ipc';
import { formatMoneyMinor, parsePositiveMoneyToMinor } from '../../lib/money';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';

interface MoveMoneyModalProps {
  categories: CategoryMonthSummary[];
  initialFrom: string;
  initialTo: string;
  currencyCode: string;
  busy: boolean;
  onCancel: () => void;
  onSubmit: (fromCat: string | null, toCat: string | null, amountMinor: number) => Promise<void>;
}

export function MoveMoneyModal(props: MoveMoneyModalProps) {
  const { onCancel } = props;
  return (
    <div
      role="dialog"
      aria-label="Move money"
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
    >
      <Card className="animate-modal-in w-full max-w-md">
        <CardHeader
          title="Move money"
          description="Move budgeted funds between envelopes or Ready to Assign."
        />
        <CardContent>
          <MoveMoneyForm {...props} onCancel={onCancel} />
        </CardContent>
      </Card>
    </div>
  );
}

function MoveMoneyForm({
  categories,
  initialFrom,
  initialTo,
  currencyCode,
  busy,
  onCancel,
  onSubmit,
}: MoveMoneyModalProps) {
  const [from, setFrom] = useState(initialFrom);
  const [to, setTo] = useState(initialTo);
  const [amount, setAmount] = useState('');
  const [err, setErr] = useState<string | null>(null);

  return (
    <form
      className="space-y-4"
      onSubmit={(e) => {
        e.preventDefault();
        setErr(null);
        const minor = parsePositiveMoneyToMinor(amount);
        if (minor === null) {
          setErr('Enter a positive amount greater than zero');
          return;
        }
        if (from !== 'RTA' && from === to) {
          setErr('Choose a different source and destination');
          return;
        }
        const fromCat = from === 'RTA' ? null : from;
        const toCat = to === 'RTA' ? null : to;
        if (!fromCat && !toCat) {
          setErr('Either source or destination must be an envelope');
          return;
        }
        void onSubmit(fromCat, toCat, minor).catch((err: unknown) => setErr(formatIpcError(err)));
      }}
    >
      {err && (
        <p role="alert" className="text-xs text-red-600 dark:text-red-400">
          {err}
        </p>
      )}
      <div>
        <label htmlFor="move-from" className="mb-1 block text-xs font-medium">
          Move from
        </label>
        <Select id="move-from" value={from} onChange={(e) => setFrom(e.target.value)} className="w-full">
          <option value="RTA">Ready to Assign</option>
          {categories.map((c) => (
            <option key={c.categoryId} value={c.categoryId}>
              {c.name} (avail {formatMoneyMinor(c.availableMinor, currencyCode)})
            </option>
          ))}
        </Select>
      </div>
      <div>
        <label htmlFor="move-to" className="mb-1 block text-xs font-medium">
          Move to
        </label>
        <Select id="move-to" value={to} onChange={(e) => setTo(e.target.value)} className="w-full">
          <option value="RTA">Ready to Assign</option>
          {categories.map((c) => (
            <option key={c.categoryId} value={c.categoryId}>
              {c.name}
            </option>
          ))}
        </Select>
      </div>
      <div>
        <label htmlFor="move-amount" className="mb-1 block text-xs font-medium">
          Move amount
        </label>
        <Input
          id="move-amount"
          value={amount}
          onChange={(e) => setAmount(e.target.value)}
          placeholder="25.00"
          inputMode="decimal"
        />
      </div>
      <div className="flex justify-end gap-2">
        <Button type="button" variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" disabled={busy}>
          Move funds
        </Button>
      </div>
    </form>
  );
}
