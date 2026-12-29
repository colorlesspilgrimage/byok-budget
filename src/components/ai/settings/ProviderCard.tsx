import { useState } from 'react';
import { Pencil, PlugZap, ShieldCheck, Trash2 } from 'lucide-react';
import type { AiProviderView } from '../../../types';
import type { IpcBridge } from '../../../lib/ipc';
import { formatIpcError } from '../../../lib/ipc';
import { queryStoreFor } from '../../../lib/queryStore';
import { Badge } from '../../ui/badge';
import { Button } from '../../ui/button';
import { Input, Select } from '../../ui/input';
import { SubscriptionTosNotice } from '../SubscriptionTosNotice';
import { CODEX_OAUTH_MODEL, presetForProviderKind } from '../../../lib/aiProviders';
import { probeModelFromProvider, useAiProviderSetup } from '../../../hooks/useAiProviderSetup';

export function ProviderCard({
  ipc,
  provider,
  onEdit,
  onDelete,
  onChanged,
}: {
  ipc: IpcBridge;
  provider: AiProviderView;
  onEdit: (p: AiProviderView) => void;
  onDelete: (id: string) => void;
  onChanged: () => Promise<void>;
}) {
  const capabilityModels = Array.isArray(provider.capabilities?.modelsFound)
    ? (provider.capabilities?.modelsFound as string[])
    : [];
  const preset = presetForProviderKind(provider.kind);
  const [models, setModels] = useState<string[]>(capabilityModels);
  const [probing, setProbing] = useState(false);
  const [tosAccepted, setTosAccepted] = useState(false);
  const setup = useAiProviderSetup({
    ipc,
    initialPresetId: preset.id,
    initialDraft: {
      label: provider.name,
      baseUrl: provider.baseUrl,
      model: probeModelFromProvider(provider),
      contextWindow: String(provider.contextWindow),
      authMode: provider.authMode ?? 'api_key',
      allowPrivateNetwork: provider.allowPrivateNetwork,
      oauthSource:
        provider.oauthSource === 'claude_code' || provider.oauthSource === 'codex_cli'
          ? provider.oauthSource
          : null,
    },
  });
  const { draft, busy: keyBusy, error: cardError, probe, setError: setCardError, setProbe, setField, runAction } = setup;
  const model = draft.model;
  const keyDraft = draft.apiKey;

  async function runProbe() {
    setProbing(true);
    setCardError(null);
    try {
      const res = await ipc.aiProbeProvider(provider.id, model.trim() || null);
      setProbe(res);
      setModels((prev) => Array.from(new Set([...res.modelsFound, ...prev])));
      if (!model && res.modelsFound[0]) setField('model', res.modelsFound[0]);
      await onChanged();
    } catch (err) {
      setCardError(formatIpcError(err));
    } finally {
      setProbing(false);
    }
  }

  async function saveKey() {
    if (!keyDraft.trim()) {
      setCardError('Enter an API key before saving.');
      return;
    }
    await runAction(async () => {
      await ipc.aiSaveApiKey(provider.id, keyDraft.trim());
      setField('apiKey', '');
      await onChanged();
    });
  }

  async function activate() {
    if (provider.authMode === 'oauth' && !tosAccepted) {
      setCardError('Please acknowledge the subscription Terms of Service disclaimer before activating a subscription.');
      return;
    }
    await runAction(async () => {
      if (keyDraft.trim()) {
        await ipc.aiSaveApiKey(provider.id, keyDraft.trim());
        setField('apiKey', '');
      }
      const r = await ipc.aiActivateProvider({ providerId: provider.id, model: model.trim() || null });
      await onChanged();
      queryStoreFor(ipc).invalidate('ai');
      setProbe({
        reachable: r.ready,
        modelsFound: model.trim() ? [model.trim()] : [],
        supportsStructuredOutput: r.ready,
        supportsTools: r.ready,
        supportsVision: false,
        latencyMs: 0,
        detail: r.ready ? `Activated and verified (model ${r.model ?? model}).` : r.reason,
      });
      if (!r.ready) setCardError(r.reason);
    });
  }

  async function browserSignIn(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setCardError('Please acknowledge the subscription Terms of Service disclaimer before signing in with a subscription.');
      return;
    }
    await runAction(async () => {
      const status = await ipc.aiBrowserOauthLogin(source, provider.id);
      if (source === 'codex_cli') setField('model', CODEX_OAUTH_MODEL);
      await onChanged();
      setProbe({
        reachable: true,
        modelsFound: [],
        supportsStructuredOutput: true,
        supportsTools: true,
        supportsVision: false,
        latencyMs: 0,
        detail: `Signed in to ${source === 'claude_code' ? 'Claude' : 'ChatGPT'} via browser (••••${status.keyLast4 ?? ''}). Tokens are stored in your OS secret store with auto-refresh linked. Click "Verify & activate AI" to verify and activate.`,
      });
    });
  }

  async function importSubscription(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setCardError('Please acknowledge the subscription Terms of Service disclaimer before importing a subscription login.');
      return;
    }
    await runAction(async () => {
      const status = await ipc.aiImportLocalSubscription(source, provider.id);
      if (source === 'codex_cli') setField('model', CODEX_OAUTH_MODEL);
      await onChanged();
      setProbe({
        reachable: true,
        modelsFound: [],
        supportsStructuredOutput: true,
        supportsTools: true,
        supportsVision: false,
        latencyMs: 0,
        detail: `Imported ${source === 'claude_code' ? 'Claude Code' : 'Codex'} subscription login (••••${status.keyLast4 ?? ''}). Auto-refresh ${source === 'claude_code' ? 'is linked to keep this token fresh' : 'links refresh tokens when present'}. Acknowledge the Terms of Service above and click "Verify & activate AI" to use it.`,
      });
    });
  }

  async function clearKey() {
    await runAction(async () => {
      await ipc.aiClearApiKey(provider.id);
      setField('apiKey', '');
      await onChanged();
    });
  }

  return (
    <div
      data-testid={`provider-card-${provider.id}`}
      className="space-y-3 rounded-lg border border-slate-200 p-4 dark:border-slate-700"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-semibold text-slate-900 dark:text-slate-100">{provider.name}</span>
            <Badge variant="neutral">{provider.kind}</Badge>
            <Badge variant="neutral">{provider.authMode === 'oauth' ? 'Subscription OAuth' : 'API key'}</Badge>
            {provider.authMode === 'oauth' && provider.hasRefreshToken && (
              <Badge variant="accent">
                Auto-refresh on{provider.oauthExpiresAt ? ` (renews before expiry)` : ''}
              </Badge>
            )}
            {provider.autoRefreshError && (
              <Badge variant="warning">Session expired — re-import login</Badge>
            )}
            {provider.hasKey ? (
              <Badge variant="success">Key saved · last4: {provider.keyLast4 ?? '••••'}</Badge>
            ) : (
              <Badge variant="warning">Credential required</Badge>
            )}
          </div>
          <p className="text-xs text-slate-500 dark:text-slate-400">
            {provider.baseUrl} · context {provider.contextWindow.toLocaleString()}
            {provider.allowPrivateNetwork ? ' · private network allowed' : ''}
          </p>
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="secondary" onClick={() => onEdit(provider)}>
            <Pencil className="h-3.5 w-3.5" aria-hidden="true" /> Edit
          </Button>
          <Button size="sm" variant="ghost" onClick={() => onDelete(provider.id)}>
            <Trash2 className="h-3.5 w-3.5" aria-hidden="true" /> Delete
          </Button>
        </div>
      </div>

      {cardError && (
        <p role="alert" className="text-xs text-red-600 dark:text-red-400">
          {cardError}
        </p>
      )}

      <div className="grid gap-3 sm:grid-cols-2">
        <div className="space-y-2">
          <label
            htmlFor={`probe-model-${provider.id}`}
            className="block text-xs font-medium text-slate-600 dark:text-slate-300"
          >
            Model name
          </label>
          {models.length > 0 && (
            <Select
              aria-label={`Model dropdown for ${provider.name}`}
              value={models.includes(model) ? model : ''}
              onChange={(e) => {
                if (e.target.value) setField('model', e.target.value);
              }}
              className="mb-2 w-full"
            >
              {!models.includes(model) && <option value="">Select a model…</option>}
              {models.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </Select>
          )}
          <Input
            id={`probe-model-${provider.id}`}
            value={model}
            onChange={(e) => setField('model', e.target.value)}
            placeholder="Model name (probe to discover)"
          />
          <div>
            <div className="flex flex-wrap gap-2">
              <Button size="sm" variant="secondary" disabled={probing} onClick={() => void runProbe()}>
                <PlugZap className="h-3.5 w-3.5" aria-hidden="true" />
                {probing ? 'Testing…' : 'Test Connection'}
              </Button>
              <Button
                size="sm"
                disabled={keyBusy || (provider.authMode === 'oauth' && !tosAccepted)}
                data-testid={`activate-${provider.id}`}
                onClick={() => void activate()}
              >
                <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
                Verify &amp; activate AI
              </Button>
            </div>
          </div>

          {probe && (
            <div className="space-y-1.5 rounded-lg bg-slate-50 p-3 text-xs dark:bg-slate-800/50">
              <div className="flex flex-wrap gap-1.5">
                {probe.reachable ? (
                  <Badge variant="success">Reachable</Badge>
                ) : (
                  <span className="inline-flex items-center rounded-full bg-red-100 px-2.5 py-0.5 text-xs font-medium text-red-800 dark:bg-red-950 dark:text-red-300">
                    Unreachable
                  </span>
                )}
                <Badge variant={probe.supportsStructuredOutput ? 'success' : 'neutral'}>
                  Structured output: {probe.supportsStructuredOutput ? 'yes' : 'no'}
                </Badge>
                <Badge variant={probe.supportsTools ? 'success' : 'neutral'}>
                  Tools: {probe.supportsTools ? 'yes' : 'no'}
                </Badge>
                <Badge variant="neutral">{probe.latencyMs} ms</Badge>
              </div>
              <p className="text-slate-600 dark:text-slate-300">{probe.detail}</p>
            </div>
          )}
        </div>

        <div className="space-y-2">
          <label
            htmlFor={`api-key-${provider.id}`}
            className="block text-xs font-medium text-slate-600 dark:text-slate-300"
          >
            {provider.authMode === 'oauth' ? 'Subscription OAuth token for' : 'API key for'} {provider.name}
          </label>
          <Input
            id={`api-key-${provider.id}`}
            type="password"
            autoComplete="off"
            value={keyDraft}
            onChange={(e) => setField('apiKey', e.target.value)}
            placeholder={provider.hasKey ? 'Enter new key to replace stored key' : 'Paste API key'}
          />
          <div className="flex gap-2">
            <Button size="sm" disabled={keyBusy || !keyDraft.trim()} onClick={() => void saveKey()}>
              Save API key
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={keyBusy || !provider.hasKey}
              onClick={() => void clearKey()}
            >
              Clear API key
            </Button>
          </div>
          <SubscriptionTosNotice
            checkboxId={`card-tos-${provider.id}`}
            acknowledged={tosAccepted}
            onAcknowledgedChange={setTosAccepted}
            compact
          />
          <div className="flex flex-wrap items-center gap-1.5 pt-1">
            {provider.kind === 'anthropic' && (
              <Button size="sm" variant="secondary" disabled={keyBusy || !tosAccepted} onClick={() => void browserSignIn('claude_code')}>
                Sign in with Claude (browser)
              </Button>
            )}
            {provider.kind === 'openai' && (
              <Button size="sm" variant="secondary" disabled={keyBusy || !tosAccepted} onClick={() => void browserSignIn('codex_cli')}>
                Sign in with ChatGPT (browser)
              </Button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button size="sm" variant="ghost" disabled={keyBusy || !tosAccepted} onClick={() => void importSubscription('claude_code')}>
              Import Claude Code login
            </Button>
            <Button size="sm" variant="ghost" disabled={keyBusy || !tosAccepted} onClick={() => void importSubscription('codex_cli')}>
              Import Codex login
            </Button>
          </div>
          <p className="text-[11px] text-slate-400">
            Stored keys are write-only here — only the last 4 characters are shown.
          </p>
        </div>
      </div>
    </div>
  );
}
