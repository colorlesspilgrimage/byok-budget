import { useState } from 'react';
import { Check, Copy, X } from 'lucide-react';
import type { EgressPreviewResult } from '../../types';
import { formatUsdMicros } from './aiFormat';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';

export function EgressPreviewModal({
  preview,
  onClose,
}: {
  preview: EgressPreviewResult;
  onClose: () => void;
}) {
  const [copied, setCopied] = useState(false);

  async function copyBody() {
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(preview.bodyJson);
        setCopied(true);
        return;
      }
    } catch {
      // Fall back to textarea copy below.
    }
    try {
      const ta = document.createElement('textarea');
      ta.value = preview.bodyJson;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      document.body.removeChild(ta);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  }

  return (
    <div
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/50 p-4"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Data Egress Preview"
        className="animate-modal-in w-full max-w-3xl"
      >
        <Card>
          <CardHeader
            title="Data Egress Preview"
            description="Exact request payload that would be sent. API keys are never included."
            action={
              <Button size="sm" variant="ghost" onClick={onClose} aria-label="Close egress preview">
                <X className="h-4 w-4" aria-hidden="true" />
              </Button>
            }
          />
          <CardContent className="space-y-4">
            <div className="flex flex-wrap items-center gap-2 text-sm">
              <Badge variant="accent">{preview.method}</Badge>
              <code className="break-all rounded bg-slate-100 px-2 py-0.5 text-xs dark:bg-slate-800">
                {preview.endpoint}
              </code>
              <Badge variant={preview.isLocal ? 'success' : 'neutral'}>
                {preview.isLocal ? 'Local' : 'Cloud'}
              </Badge>
            </div>
            <dl className="grid grid-cols-2 gap-3 text-xs sm:grid-cols-3">
              <div>
                <dt className="text-slate-500 dark:text-slate-400">Model</dt>
                <dd className="font-medium text-slate-900 dark:text-slate-100">{preview.model}</dd>
              </div>
              <div>
                <dt className="text-slate-500 dark:text-slate-400">Transactions included</dt>
                <dd className="font-medium text-slate-900 dark:text-slate-100">
                  {preview.includedTransactionCount}
                </dd>
              </div>
              <div>
                <dt className="text-slate-500 dark:text-slate-400">Estimated tokens (in / out)</dt>
                <dd className="font-medium text-slate-900 dark:text-slate-100">
                  {preview.estimatedPromptTokens} / {preview.estimatedCompletionTokens}
                </dd>
              </div>
              <div>
                <dt className="text-slate-500 dark:text-slate-400">Estimated cost</dt>
                <dd className="font-medium text-slate-900 dark:text-slate-100">
                  {formatUsdMicros(preview.estimatedCostMicros)}
                </dd>
              </div>
            </dl>
            <pre
              data-testid="egress-body-json"
              className="max-h-96 overflow-auto rounded-lg bg-slate-950 p-4 text-xs text-slate-100"
            >
              {preview.bodyJson}
            </pre>
            <div className="flex items-center justify-between">
              <span className="text-xs text-emerald-600 dark:text-emerald-400">
                {copied ? 'Copied to clipboard' : ''}
              </span>
              <div className="flex gap-2">
                <Button size="sm" variant="secondary" onClick={() => void copyBody()}>
                  {copied ? (
                    <Check className="h-3.5 w-3.5" aria-hidden="true" />
                  ) : (
                    <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                  )}
                  {copied ? 'Copied' : 'Copy to clipboard'}
                </Button>
                <Button size="sm" variant="secondary" onClick={onClose}>
                  Close
                </Button>
              </div>
            </div>
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
