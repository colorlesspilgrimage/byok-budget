import type { ReactNode } from 'react';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';

export type DisconnectMode = 'keep_history' | 'delete_imported_history';

export interface DisconnectDialogProps {
  ariaLabel: string;
  title: string;
  description: string;
  radioName: string;
  keepLabel: ReactNode;
  deleteLabel: ReactNode;
  mode: DisconnectMode;
  onModeChange: (mode: DisconnectMode) => void;
  busy: boolean;
  onCancel: () => void;
  onConfirm: () => void | Promise<void>;
}

/** Shared two-option disconnect confirmation used by both Plaid and SimpleFIN connections. */
export function DisconnectDialog({
  ariaLabel,
  title,
  description,
  radioName,
  keepLabel,
  deleteLabel,
  mode,
  onModeChange,
  busy,
  onCancel,
  onConfirm,
}: DisconnectDialogProps) {
  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={ariaLabel}
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/40 p-4"
    >
      <Card className="animate-modal-in w-full max-w-lg">
        <CardHeader title={title} description={description} />
        <CardContent className="space-y-4">
          <label className="flex items-start gap-2 text-sm">
            <input
              type="radio"
              name={radioName}
              checked={mode === 'keep_history'}
              onChange={() => onModeChange('keep_history')}
            />
            <span>{keepLabel}</span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input
              type="radio"
              name={radioName}
              checked={mode === 'delete_imported_history'}
              onChange={() => onModeChange('delete_imported_history')}
            />
            <span>{deleteLabel}</span>
          </label>
          <div className="flex justify-end gap-2">
            <Button variant="secondary" onClick={onCancel}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={busy} onClick={() => void onConfirm()}>
              Disconnect
            </Button>
          </div>
        </CardContent>
      </Card>
    </div>
  );
}
