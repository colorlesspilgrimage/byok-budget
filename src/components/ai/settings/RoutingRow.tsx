import { useEffect, useState } from 'react';
import type { AiProviderView } from '../../../types';
import { Badge } from '../../ui/badge';
import { Button } from '../../ui/button';
import { Input, Select } from '../../ui/input';
import { ROUTING_TASK_LABELS } from '../aiFormat';

export function RoutingRow({
  task,
  providers,
  entry,
  defaultModel,
  onSave,
}: {
  task: string;
  providers: AiProviderView[];
  entry?: { providerId: string | null; model: string | null; source: string };
  defaultModel: string;
  onSave: (providerId: string | null, model: string | null) => Promise<void>;
}) {
  const isOverride = entry?.source === 'override';
  const [providerId, setProviderId] = useState(isOverride ? (entry?.providerId ?? '') : '');
  const [model, setModel] = useState(isOverride ? (entry?.model ?? '') : '');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setProviderId(entry?.source === 'override' ? (entry?.providerId ?? '') : '');
    setModel(entry?.source === 'override' ? (entry?.model ?? '') : '');
  }, [entry?.providerId, entry?.model, entry?.source]);

  return (
    <tr className="border-t border-slate-100 dark:border-slate-800">
      <td className="py-2 pr-3 font-medium">{ROUTING_TASK_LABELS[task] ?? task}</td>
      <td className="py-2 pr-3">
        <Badge
          variant={
            entry?.source === 'override'
              ? 'accent'
              : entry?.source === 'default'
                ? 'success'
                : 'warning'
          }
        >
          {entry?.source ?? 'unrouted'}
        </Badge>
      </td>
      <td className="py-2 pr-3">
        <Select
          aria-label={`Route provider for ${task}`}
          value={providerId}
          onChange={(e) => {
            const pid = e.target.value;
            setProviderId(pid);
            if (pid && !model.trim()) {
              setModel(defaultModel.trim() || '');
            }
          }}
        >
          <option value="">Use default</option>
          {providers.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </Select>
      </td>
      <td className="py-2 pr-3">
        <Input
          aria-label={`Route model for ${task}`}
          value={model}
          onChange={(e) => setModel(e.target.value)}
          placeholder={defaultModel || 'Model'}
          className="w-44"
        />
      </td>
      <td className="py-2">
        <Button
          size="sm"
          variant="secondary"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              await onSave(providerId || null, model.trim() || null);
            } finally {
              setBusy(false);
            }
          }}
        >
          Save route
        </Button>
      </td>
    </tr>
  );
}
