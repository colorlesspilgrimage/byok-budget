import { useCallback, useEffect, useState } from 'react';
import { KeyRound, Lock, Sparkles, Terminal, Globe } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type { AiAuthMode, AiProviderKind, AiProviderView, AiReadiness } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { SubscriptionTosNotice } from './SubscriptionTosNotice';
import { Input, Select } from '../ui/input';

type PresetKey = 'openai' | 'anthropic' | 'ollama';

const CODEX_OAUTH_BASE_URL = 'https://chatgpt.com/backend-api/codex';
const CODEX_OAUTH_MODEL = 'gpt-6-luna';

const PRESETS: Record<
  PresetKey,
  { label: string; kind: AiProviderKind; name: string; baseUrl: string; model: string; contextWindow: number }
> = {
  openai: {
    label: 'OpenAI',
    kind: 'openai',
    name: 'OpenAI',
    baseUrl: 'https://api.openai.com/v1',
    model: 'gpt-4o-mini',
    contextWindow: 128000,
  },
  anthropic: {
    label: 'Anthropic',
    kind: 'anthropic',
    name: 'Anthropic',
    baseUrl: 'https://api.anthropic.com',
    model: 'claude-3-5-haiku-latest',
    contextWindow: 200000,
  },
  ollama: {
    label: 'Local (Ollama / LM Studio)',
    kind: 'openai_compatible',
    name: 'Local LLM',
    baseUrl: 'http://127.0.0.1:11434/v1',
    model: 'llama3.1',
    contextWindow: 32768,
  },
};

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
  const [presetKey, setPresetKey] = useState<PresetKey>('openai');
  const [baseUrl, setBaseUrl] = useState(PRESETS.openai.baseUrl);
  const [model, setModel] = useState(PRESETS.openai.model);
  const [authMode, setAuthMode] = useState<AiAuthMode>('api_key');
  const [tosAccepted, setTosAccepted] = useState(false);
  const [apiKey, setApiKey] = useState('');
  const [passphrase, setPassphrase] = useState('');
  const [showUnlock, setShowUnlock] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [readiness, setReadiness] = useState<AiReadiness | null>(initialReadiness ?? null);

  const refresh = useCallback(async () => {
    try {
      const [r, list] = await Promise.all([ipc.aiGetReadiness(), ipc.aiListProviders()]);
      setReadiness(r);
      setProviders(list);
      if (r.ready) {
        onActivated(r);
        return;
      }
      if (r.providerId && !selectedProviderId) {
        const p = list.find((x) => x.id === r.providerId);
        setSelectedProviderId(p ? p.id : '__new__');
        if (p) {
          setAuthMode(p.authMode ?? 'api_key');
          setBaseUrl(p.baseUrl);
          setModel(r.model ?? model);
        }
      } else if (!selectedProviderId && list.length === 0) {
        setSelectedProviderId('__new__');
      }
    } catch (err) {
      setError(formatIpcError(err));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ipc]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  function pickPreset(k: PresetKey) {
    setPresetKey(k);
    setSelectedProviderId('__new__');
    setBaseUrl(PRESETS[k].baseUrl);
    setModel(PRESETS[k].model);
    setNotice(null);
    setError(null);
  }

  function pickExisting(id: string) {
    setSelectedProviderId(id);
    if (id === '__new__') return;
    const p = providers.find((x) => x.id === id);
    if (p) {
      setAuthMode(p.authMode ?? 'api_key');
      setBaseUrl(p.baseUrl);
    }
    setNotice(null);
    setError(null);
  }

  async function ensureProvider(kind?: AiProviderKind): Promise<string> {
    const preset = PRESETS[presetKey];
    const targetKind = kind ?? preset.kind;
    if (selectedProviderId && selectedProviderId !== '__new__') {
      const existing = providers.find((x) => x.id === selectedProviderId);
      if (existing) {
        await ipc.aiUpsertProvider({
          id: existing.id,
          kind: existing.kind,
          name: existing.name,
          baseUrl,
          allowPrivateNetwork: existing.allowPrivateNetwork,
          contextWindow: existing.contextWindow,
          authMode,
        });
        return existing.id;
      }
    }
    const created = await ipc.aiUpsertProvider({
      kind: targetKind,
      name: preset.label === 'Local (Ollama / LM Studio)' ? 'Local LLM' : `${preset.name} (${authMode === 'oauth' ? 'Subscription' : 'API key'})`,
      baseUrl,
      allowPrivateNetwork: targetKind === 'openai_compatible',
      contextWindow: preset.contextWindow,
      authMode: kind ? 'oauth' : authMode,
    });
    setProviders(await ipc.aiListProviders());
    setSelectedProviderId(created.id);
    return created.id;
  }

  async function handleActivate() {
    if (authMode === 'oauth' && !tosAccepted) {
      setError('Please read and acknowledge the subscription Terms of Service disclaimer before connecting a subscription.');
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const isLocalNew = presetKey === 'ollama' && selectedProviderId === '__new__';
      const pid = await ensureProvider();
      const keyToSave = apiKey.trim() || (isLocalNew || baseUrl.includes('127.0.0.1') || baseUrl.includes('localhost') ? 'local-llm' : '');
      if (keyToSave) {
        await ipc.aiSaveApiKey(pid, keyToSave);
      }
      const r = await ipc.aiActivateProvider({
        providerId: pid,
        model: model.trim() || null,
      });
      setReadiness(r);
      if (r.ready) {
        window.dispatchEvent(new CustomEvent('byok:ai-readiness-changed'));
        onActivated(r);
      } else {
        setError(r.reason);
      }
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleBrowserSignIn(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setError('Please read and acknowledge the subscription Terms of Service disclaimer before signing in with a subscription.');
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      if (source === 'claude_code') {
        pickPreset('anthropic');
      } else {
        pickPreset('openai');
      }
      setAuthMode('oauth');
      const targetPreset = source === 'claude_code' ? PRESETS.anthropic : PRESETS.openai;
      const isCodex = source === 'codex_cli';
      const baseUrlToUse = isCodex ? CODEX_OAUTH_BASE_URL : targetPreset.baseUrl;
      const modelToUse = isCodex ? CODEX_OAUTH_MODEL : targetPreset.model;
      const created = await ipc.aiUpsertProvider({
        kind: targetPreset.kind,
        name: source === 'claude_code' ? 'Claude Subscription' : 'ChatGPT / Codex Subscription',
        baseUrl: baseUrlToUse,
        contextWindow: isCodex ? 272000 : targetPreset.contextWindow,
        authMode: 'oauth',
      });
      setNotice('Opening secure sign-in window… Complete sign-in with your subscription provider.');
      const status = await ipc.aiBrowserOauthLogin(source, created.id);
      setSelectedProviderId(created.id);
      setModel(modelToUse);
      setProviders(await ipc.aiListProviders());
      setNotice(`Signed in via browser (••••${status.keyLast4 ?? ''}). Verifying…`);
      const r = await ipc.aiActivateProvider({ providerId: created.id, model: modelToUse });
      setReadiness(r);
      if (r.ready) {
        window.dispatchEvent(new CustomEvent('byok:ai-readiness-changed'));
        onActivated(r);
      } else {
        setNotice(null);
        setError(r.reason);
      }
    } catch (err) {
      setNotice(null);
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleImportSubscription(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setError('Please read and acknowledge the subscription Terms of Service disclaimer before importing a subscription login.');
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      // Ensure an OAuth provider of the matching family exists.
      if (source === 'claude_code') {
        pickPreset('anthropic');
      } else {
        pickPreset('openai');
      }
      setAuthMode('oauth');
      const targetPreset = source === 'claude_code' ? PRESETS.anthropic : PRESETS.openai;
      const isCodex = source === 'codex_cli';
      const created = await ipc.aiUpsertProvider({
        kind: targetPreset.kind,
        name: source === 'claude_code' ? 'Claude Subscription' : 'ChatGPT / Codex Subscription',
        baseUrl: isCodex ? CODEX_OAUTH_BASE_URL : targetPreset.baseUrl,
        contextWindow: isCodex ? 272000 : targetPreset.contextWindow,
        authMode: 'oauth',
      });
      const status = await ipc.aiImportLocalSubscription(source, created.id);
      setSelectedProviderId(created.id);
      setProviders(await ipc.aiListProviders());
      const modelToUse = source === 'claude_code' ? targetPreset.model : CODEX_OAUTH_MODEL;
      setModel(modelToUse);
      setNotice(`Imported subscription token (••••${status.keyLast4 ?? ''}). Verifying…`);
      const r = await ipc.aiActivateProvider({ providerId: created.id, model: modelToUse });
      setReadiness(r);
      if (r.ready) {
        window.dispatchEvent(new CustomEvent('byok:ai-readiness-changed'));
        onActivated(r);
      } else {
        setNotice(null);
        setError(r.reason);
      }
    } catch (err) {
      setNotice(null);
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleUnlockVault() {
    setBusy(true);
    setError(null);
    try {
      await ipc.unlockVault(passphrase);
      setPassphrase('');
      setShowUnlock(false);
      await refresh();
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setBusy(false);
    }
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
        <div className="bg-gradient-to-br from-accent-600 to-accent-800 px-6 py-5 text-white">
          <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-accent-100">
            <Sparkles className="h-4 w-4" aria-hidden="true" />
            AI is core to byok-budget
          </div>
          <h1 className="mt-2 text-2xl font-bold">Activate your AI budget manager</h1>
          <p className="mt-1 text-sm text-accent-50/95">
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
                  <Button size="sm" disabled={busy || !passphrase} onClick={() => void handleUnlockVault()}>
                    Unlock
                  </Button>
                </div>
              )}
            </div>
          )}

          <div className="grid grid-cols-3 gap-2">
            {(Object.keys(PRESETS) as PresetKey[]).map((k) => (
              <button
                key={k}
                type="button"
                aria-pressed={selectedProviderId === '__new__' && presetKey === k}
                onClick={() => pickPreset(k)}
                className={`cursor-pointer rounded-xl border px-3 py-2 text-left text-xs font-semibold transition-all ${
                  selectedProviderId === '__new__' && presetKey === k
                    ? 'border-accent-600 bg-accent-50 text-accent-900 dark:border-accent-500 dark:bg-accent-950 dark:text-accent-100'
                    : 'border-slate-200 text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800'
                }`}
              >
                {PRESETS[k].label}
              </button>
            ))}
          </div>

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

          <div className="grid gap-3 sm:grid-cols-2">
            <div>
              <label htmlFor="gate-auth-mode" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                Credential type
              </label>
              <Select
                id="gate-auth-mode"
                value={authMode}
                onChange={(e) => setAuthMode(e.target.value as AiAuthMode)}
                className="w-full"
              >
                <option value="api_key">API key (pay per token)</option>
                <option value="oauth">Subscription OAuth token (Pro / Plus)</option>
              </Select>
            </div>
            <div>
              <label htmlFor="gate-model" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                Model
              </label>
              <Input id="gate-model" value={model} onChange={(e) => setModel(e.target.value)} />
            </div>
            <div className="sm:col-span-2">
              <label htmlFor="gate-base-url" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                Endpoint URL
              </label>
              <Input id="gate-base-url" value={baseUrl} onChange={(e) => setBaseUrl(e.target.value)} />
            </div>
            <div className="sm:col-span-2">
              <label htmlFor="gate-api-key" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                {authMode === 'oauth' ? 'Subscription OAuth access token' : 'API key'}
              </label>
              <Input
                id="gate-api-key"
                type="password"
                autoComplete="off"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder={
                  authMode === 'oauth'
                    ? 'Paste OAuth bearer token (e.g. sk-ant-oat01-...)'
                    : presetKey === 'ollama' && selectedProviderId === '__new__'
                      ? 'Paste key, or type any value like "ollama" for local servers'
                      : 'Paste your secret key or token'
                }
              />
            </div>
          </div>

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
              disabled={busy || !baseUrl.trim() || (authMode === 'oauth' && !tosAccepted)}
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
