import { useCallback, useEffect, useRef, useState } from 'react';
import { KeyRound, Lock, Sparkles, Terminal, Globe } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type { AiProviderView, AiReadiness } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { SubscriptionTosNotice } from './SubscriptionTosNotice';
import { ProviderSetupPanel } from './ProviderSetupPanel';
import { Input, Select } from '../ui/input';
import { queryStoreFor } from '../../lib/queryStore';
import {
  AI_PRESETS,
  CODEX_OAUTH_BASE_URL,
  CODEX_OAUTH_CONTEXT_WINDOW,
  CODEX_OAUTH_MODEL,
  LOCAL_PLACEHOLDER_KEY,
  getPresetById,
  isLocalEndpoint,
  presetsForSurface,
} from '../../lib/aiProviders';
import { useAiProviderSetup } from '../../hooks/useAiProviderSetup';

export function AiActivationGate({
  ipc,
  readiness: initialReadiness,
  onActivated,
}: {
  ipc: IpcBridge;
  readiness?: AiReadiness | null;
  onActivated: (r: AiReadiness) => void;
}) {
  const [providers, setProviders] = useState<AiProviderView[]>([]);
  const [selectedProviderId, setSelectedProviderId] = useState<string>('');
  const [tosAccepted, setTosAccepted] = useState(false);
  const [passphrase, setPassphrase] = useState('');
  const [showUnlock, setShowUnlock] = useState(false);
  const [readiness, setReadiness] = useState<AiReadiness | null>(initialReadiness ?? null);

  const setup = useAiProviderSetup({
    ipc,
    initialPresetId: 'openai',
    validation: {
      requireBaseUrl: true,
      requireModel: true,
      requireTosForOauth: true,
      tosAccepted,
    },
  });
  const {
    draft,
    dispatch,
    busy,
    error,
    notice,
    setError,
    setNotice,
    setField,
    selectPreset,
    runAction,
  } = setup;

  const selectedProviderIdRef = useRef(selectedProviderId);
  const onActivatedRef = useRef(onActivated);
  useEffect(() => {
    selectedProviderIdRef.current = selectedProviderId;
  }, [selectedProviderId]);
  useEffect(() => {
    onActivatedRef.current = onActivated;
  }, [onActivated]);

  const refresh = useCallback(async () => {
    try {
      const [r, list] = await Promise.all([ipc.aiGetReadiness(), ipc.aiListProviders()]);
      setReadiness(r);
      setProviders(list);
      if (r.ready) {
        onActivatedRef.current(r);
        return;
      }
      const currentSelected = selectedProviderIdRef.current;
      if (r.providerId && !currentSelected) {
        const p = list.find((x) => x.id === r.providerId);
        setSelectedProviderId(p ? p.id : '__new__');
        if (p) {
          dispatch({ type: 'setAuthMode', authMode: p.authMode ?? 'api_key' });
          dispatch({ type: 'setField', field: 'baseUrl', value: p.baseUrl });
          dispatch({
            type: 'setField',
            field: 'model',
            value:
              r.model ??
              getPresetById('openai')?.defaultModel ??
              AI_PRESETS[0].defaultModel,
          });
        }
      } else if (!currentSelected && list.length === 0) {
        setSelectedProviderId('__new__');
      }
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc, dispatch, setError]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  function pickExisting(id: string) {
    setSelectedProviderId(id);
    if (id === '__new__') return;
    const p = providers.find((x) => x.id === id);
    if (p) {
      dispatch({ type: 'setAuthMode', authMode: p.authMode ?? 'api_key' });
      dispatch({ type: 'setField', field: 'baseUrl', value: p.baseUrl });
    }
    setNotice(null);
    setError(null);
  }

  async function ensureProvider(kind?: 'openai' | 'anthropic' | 'openai_compatible'): Promise<string> {
    const preset = getPresetById(draft.presetId) ?? AI_PRESETS[0];
    const targetKind = kind ?? draft.providerKind;
    if (selectedProviderId && selectedProviderId !== '__new__') {
      const existing = providers.find((x) => x.id === selectedProviderId);
      if (existing) {
        await setup.upsertProvider({
          id: existing.id,
          kind: existing.kind,
          name: existing.name,
          baseUrl: draft.baseUrl,
          allowPrivateNetwork: existing.allowPrivateNetwork,
          contextWindow: existing.contextWindow,
          authMode: draft.authMode,
        });
        return existing.id;
      }
    }
    const created = await setup.upsertProvider({
      kind: targetKind,
      name:
        preset.authKind === 'local'
          ? 'Local LLM'
          : `${preset.providerName} (${draft.authMode === 'oauth' ? 'Subscription' : 'API key'})`,
      baseUrl: draft.baseUrl,
      allowPrivateNetwork: targetKind === 'openai_compatible',
      contextWindow: preset.contextWindow,
      authMode: kind ? 'oauth' : draft.authMode,
    });
    setProviders(await ipc.aiListProviders());
    setSelectedProviderId(created.id);
    return created.id;
  }

  async function handleActivate() {
    if (draft.authMode === 'oauth' && !tosAccepted) {
      setError(
        'Please read and acknowledge the subscription Terms of Service disclaimer before connecting a subscription.',
      );
      return;
    }
    setNotice(null);
    await runAction(async () => {
      const preset = getPresetById(draft.presetId) ?? AI_PRESETS[0];
      const isLocalNew = preset.authKind === 'local' && selectedProviderId === '__new__';
      const pid = await ensureProvider();
      const keyToSave =
        draft.apiKey.trim() ||
        (isLocalNew || isLocalEndpoint(draft.baseUrl) ? LOCAL_PLACEHOLDER_KEY : '');
      if (keyToSave) {
        await ipc.aiSaveApiKey(pid, keyToSave);
        setField('apiKey', '');
      }
      const r = await ipc.aiActivateProvider({
        providerId: pid,
        model: draft.model.trim() || null,
      });
      setReadiness(r);
      if (r.ready) {
        queryStoreFor(ipc).invalidate('ai');
        onActivated(r);
      } else {
        setError(r.reason);
      }
    });
  }

  async function handleBrowserSignIn(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setError(
        'Please read and acknowledge the subscription Terms of Service disclaimer before signing in with a subscription.',
      );
      return;
    }
    setNotice(null);
    const ok = await runAction(async () => {
      const targetPreset =
        getPresetById(source === 'claude_code' ? 'anthropic' : 'openai') ?? AI_PRESETS[0];
      selectPreset(targetPreset.id);
      dispatch({ type: 'setAuthMode', authMode: 'oauth' });
      const isCodex = source === 'codex_cli';
      const baseUrlToUse = isCodex ? CODEX_OAUTH_BASE_URL : targetPreset.baseUrl;
      const modelToUse = isCodex ? CODEX_OAUTH_MODEL : targetPreset.defaultModel;
      setField('baseUrl', baseUrlToUse ?? '');
      setField('model', modelToUse);
      dispatch({ type: 'setOauthSource', source });
      const created = await setup.upsertProvider({
        kind: targetPreset.providerKind,
        name:
          source === 'claude_code'
            ? 'Claude Subscription'
            : 'ChatGPT / Codex Subscription',
        baseUrl: baseUrlToUse,
        contextWindow: isCodex ? CODEX_OAUTH_CONTEXT_WINDOW : targetPreset.contextWindow,
        authMode: 'oauth',
      });
      setNotice('Opening secure sign-in window… Complete sign-in with your subscription provider.');
      const status = await ipc.aiBrowserOauthLogin(source, created.id);
      setSelectedProviderId(created.id);
      setProviders(await ipc.aiListProviders());
      setNotice(`Signed in via browser (••••${status.keyLast4 ?? ''}). Verifying…`);
      const r = await ipc.aiActivateProvider({ providerId: created.id, model: modelToUse });
      setReadiness(r);
      if (r.ready) {
        queryStoreFor(ipc).invalidate('ai');
        onActivated(r);
      } else {
        setNotice(null);
        setError(r.reason);
      }
      return r.ready;
    });
    if (ok === undefined) setNotice(null);
  }

  async function handleImportSubscription(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setError(
        'Please read and acknowledge the subscription Terms of Service disclaimer before importing a subscription login.',
      );
      return;
    }
    setNotice(null);
    const ok = await runAction(async () => {
      const targetPreset =
        getPresetById(source === 'claude_code' ? 'anthropic' : 'openai') ?? AI_PRESETS[0];
      selectPreset(targetPreset.id);
      dispatch({ type: 'setAuthMode', authMode: 'oauth' });
      const isCodex = source === 'codex_cli';
      const baseUrlToUse = isCodex ? CODEX_OAUTH_BASE_URL : targetPreset.baseUrl;
      const modelToUse = isCodex ? CODEX_OAUTH_MODEL : targetPreset.defaultModel;
      setField('baseUrl', baseUrlToUse ?? '');
      setField('model', modelToUse);
      dispatch({ type: 'setOauthSource', source });
      const created = await setup.upsertProvider({
        kind: targetPreset.providerKind,
        name:
          source === 'claude_code'
            ? 'Claude Subscription'
            : 'ChatGPT / Codex Subscription',
        baseUrl: baseUrlToUse,
        contextWindow: isCodex ? CODEX_OAUTH_CONTEXT_WINDOW : targetPreset.contextWindow,
        authMode: 'oauth',
      });
      const status = await ipc.aiImportLocalSubscription(source, created.id);
      setSelectedProviderId(created.id);
      setProviders(await ipc.aiListProviders());
      setNotice(`Imported subscription token (••••${status.keyLast4 ?? ''}). Verifying…`);
      const r = await ipc.aiActivateProvider({ providerId: created.id, model: modelToUse });
      setReadiness(r);
      if (r.ready) {
        queryStoreFor(ipc).invalidate('ai');
        onActivated(r);
      } else {
        setNotice(null);
        setError(r.reason);
      }
      return r.ready;
    });
    if (ok === undefined) setNotice(null);
  }

  async function handleUnlockVault() {
    await runAction(async () => {
      await ipc.unlockVault(passphrase);
      setPassphrase('');
      setShowUnlock(false);
      await refresh();
    });
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="AI activation required"
      data-testid="ai-activation-gate"
      className="fixed inset-0 z-[70] flex items-center justify-center overflow-y-auto bg-slate-950/60 p-4 backdrop-blur-sm dark:bg-slate-950/85"
    >
      <div className="animate-modal-in my-auto w-full max-w-2xl overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-800 dark:bg-slate-900">
        <div className="bg-[var(--rail)] px-6 py-6 text-[var(--rail-ink)]">
          <div className="flex items-center gap-2 text-xs font-semibold tracking-wider text-[var(--rail-muted)] uppercase">
            <Sparkles className="h-4 w-4" aria-hidden="true" />
            AI is core to byok-budget
          </div>
          <h1 className="font-display mt-2 text-3xl leading-tight font-medium">
            Activate your AI budget manager
          </h1>
          <p className="mt-1.5 text-sm text-[var(--rail-muted)]">
            Your workspace is managed by an always-on agent. Connect an API key or an AI subscription token and
            verify the connection once to open your budget.
          </p>
        </div>

        <div className="space-y-4 p-6">
          <div className="flex flex-wrap items-center gap-2 rounded-lg bg-slate-50 px-3 py-2 text-xs text-slate-600 dark:bg-slate-950 dark:text-slate-300">
            <Lock className="h-3.5 w-3.5 text-accent-600" aria-hidden="true" />
            Credentials are stored in your OS keychain. AI calls go directly from your device to the provider —
            never through a byok-budget server. Monthly cost cap and privacy scopes apply.
          </div>

          {readiness && !readiness.ready && readiness.reason && (
            <p className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-900 dark:bg-amber-950 dark:text-amber-200">
              {readiness.reason}
            </p>
          )}

          {readiness?.vaultLocked && (
            <div className="space-y-2 rounded-xl border border-amber-300 bg-amber-50 p-3 dark:border-amber-900 dark:bg-amber-950/40">
              <p className="text-xs font-medium text-amber-900 dark:text-amber-200">
                Your encrypted secret vault is locked. Enter its passphrase to load your saved AI credential.
              </p>
              {!showUnlock ? (
                <Button size="sm" variant="secondary" onClick={() => setShowUnlock(true)}>
                  Unlock secret vault
                </Button>
              ) : (
                <div className="flex flex-wrap gap-2">
                  <Input
                    type="password"
                    value={passphrase}
                    onChange={(e) => setPassphrase(e.target.value)}
                    placeholder="Vault passphrase"
                    className="min-w-0 flex-1"
                  />
                  <Button
                    size="sm"
                    disabled={busy || !passphrase}
                    onClick={() => void handleUnlockVault()}
                  >
                    Unlock
                  </Button>
                </div>
              )}
            </div>
          )}

          <ProviderSetupPanel
            draft={draft}
            dispatch={dispatch}
            idPrefix="gate"
            presets={presetsForSurface('gate')}
            presetLayout="compact"
            onPresetSelect={() => {
              setSelectedProviderId('__new__');
              setError(null);
              setNotice(null);
            }}
            showAuthModeField
            showModelField
            showBaseUrlField
            showApiKeyField
            apiKeyLabel={
              draft.authMode === 'oauth' ? 'Subscription OAuth access token' : 'API key'
            }
            apiKeyPlaceholder={
              draft.authMode === 'oauth'
                ? 'Paste OAuth bearer token'
                : getPresetById(draft.presetId)?.authKind === 'local' &&
                    selectedProviderId === '__new__'
                  ? 'Paste key, or type any value like "ollama" for local servers'
                  : 'Paste your secret key or token'
            }
          />

          {providers.length > 0 && (
            <div>
              <label htmlFor="gate-existing-provider" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                Saved provider
              </label>
              <Select
                id="gate-existing-provider"
                value={selectedProviderId || '__new__'}
                onChange={(e) => pickExisting(e.target.value)}
                className="w-full"
              >
                <option value="__new__">+ Configure new / preset provider</option>
                {providers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({p.hasKey ? `••••${p.keyLast4 ?? ''}` : 'no credential yet'})
                  </option>
                ))}
              </Select>
            </div>
          )}

          <SubscriptionTosNotice
            checkboxId="gate-subscription-tos"
            acknowledged={tosAccepted}
            onAcknowledgedChange={setTosAccepted}
            compact
          />

          <div className="space-y-2 rounded-xl border border-accent-200 bg-accent-50/40 p-3 dark:border-accent-900/50 dark:bg-accent-950/20">
            <p className="text-xs font-semibold text-slate-800 dark:text-slate-100">Sign in with your Claude or ChatGPT subscription</p>
            <p className="text-[11px] text-slate-600 dark:text-slate-300">
              Opens a secure sign-in window directly inside byok-budget. Tokens are captured and stored in your OS secret store — never pasted into a file.
            </p>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                type="button"
                size="sm"
                disabled={busy || !tosAccepted}
                onClick={() => void handleBrowserSignIn('claude_code')}
              >
                <Globe className="h-3.5 w-3.5" aria-hidden="true" />
                Sign in with Claude (browser)
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={busy || !tosAccepted}
                onClick={() => void handleBrowserSignIn('codex_cli')}
              >
                <Globe className="h-3.5 w-3.5" aria-hidden="true" />
                Sign in with ChatGPT (browser)
              </Button>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2 rounded-xl border border-dashed border-slate-300 p-3 dark:border-slate-700">
            <span className="text-xs font-medium text-slate-600 dark:text-slate-300">Or reuse an existing CLI login (macOS Keychain supported):</span>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              disabled={busy || !tosAccepted}
              onClick={() => void handleImportSubscription('claude_code')}
            >
              <Terminal className="h-3.5 w-3.5" aria-hidden="true" />
              Use Claude Code login
            </Button>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              disabled={busy || !tosAccepted}
              onClick={() => void handleImportSubscription('codex_cli')}
            >
              <Terminal className="h-3.5 w-3.5" aria-hidden="true" />
              Use Codex login
            </Button>
          </div>

          {notice && <p role="status" className="text-xs text-accent-700 dark:text-accent-300">{notice}</p>}
          {error && (
            <p role="alert" className="rounded-lg bg-red-50 p-3 text-xs font-medium text-red-700 dark:bg-red-950 dark:text-red-300">
              {error}
            </p>
          )}

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-slate-100 pt-4 dark:border-slate-800">
            <div className="flex flex-wrap items-center gap-2 text-[11px] text-slate-500 dark:text-slate-400">
              <Badge variant="accent">Non-bypassable</Badge>
              <span>AI cannot be switched off once active.</span>
            </div>
            <Button
              type="button"
              data-testid="gate-activate-btn"
              disabled={busy || !setup.canSubmit}
              onClick={() => void handleActivate()}
            >
              <KeyRound className="h-4 w-4" aria-hidden="true" />
              {busy ? 'Verifying…' : 'Verify & activate AI'}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
