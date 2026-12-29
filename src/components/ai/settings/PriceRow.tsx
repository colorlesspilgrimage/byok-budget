import { useState } from 'react';
import type { ModelPrice } from '../../../types';
import { formatIpcError } from '../../../lib/ipc';
import { Button } from '../../ui/button';
import { Input } from '../../ui/input';
import { microsToUsd, usdToMicros } from '../aiFormat';

export function PriceRow({
  price,
  onSave,
}: {
  price: ModelPrice;
  onSave: (inputMicros: number, outputMicros: number) => Promise<void>;
}) {
  const [input, setInput] = useState(String(microsToUsd(price.inputPerMillionMicros)));
  const [output, setOutput] = useState(String(microsToUsd(price.outputPerMillionMicros)));
  const [rowError, setRowError] = useState<string | null>(null);

  async function save() {
    const i = Number(input);
    const o = Number(output);
    if (!Number.isFinite(i) || !Number.isFinite(o) || i < 0 || o < 0) {
      setRowError('Prices must be non-negative numbers');
      return;
    }
    try {
      await onSave(usdToMicros(i), usdToMicros(o));
      setRowError(null);
    } catch (err) {
      setRowError(formatIpcError(err));
    }
  }

  return (
    <tr className="border-t border-slate-100 dark:border-slate-800">
      <td className="py-2 pr-3">{price.providerId}</td>
      <td className="py-2 pr-3 font-medium">
        {price.model}
        {rowError && <span className="ml-2 text-xs text-red-600">{rowError}</span>}
      </td>
      <td className="py-2 pr-3">
        <Input
          aria-label={`Input price per 1M for ${price.model}`}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          className="w-28"
        />
      </td>
      <td className="py-2 pr-3">
        <Input
          aria-label={`Output price per 1M for ${price.model}`}
          value={output}
          onChange={(e) => setOutput(e.target.value)}
          className="w-28"
        />
      </td>
      <td className="py-2">
        <Button size="sm" variant="secondary" onClick={() => void save()}>
          Save price
        </Button>
      </td>
    </tr>
  );
}
