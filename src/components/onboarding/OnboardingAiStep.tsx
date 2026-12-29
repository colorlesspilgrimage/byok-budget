import { useState } from 'react';
import { CheckCircle2, Copy } from 'lucide-react';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { SubscriptionTosNotice } from '../ai/SubscriptionTosNotice';
import { ProviderSetupPanel } from '../ai/ProviderSetupPanel';
import { ollamaPullCommand, presetsForSurface } from '../../lib/aiProviders';
import type { OnboardingAiController } from './useOnboardingAi';

export function OnboardingAiStep({ ai }: { ai: OnboardingAiController }) {
  const {
    draft,
    dispatch,
    busy,
    probe,
    preset,
    providerLabel,
    tosAccepted,
    setTosAccepted,
    handlePresetSelected,
    handleCreateProvider,
    handleProbe,
    handleBrowserSignIn,
    handleImportLogin,
  } = ai;
  const [copied, setCopied] = useState(false);
  const ollamaPull = ollamaPullCommand(preset.defaultModel);

  return (
    <div className="space-y-4">
      <div className="rounded-xl border border-accent-200 bg-accent-50 p-4 dark:border-accent-900 dark:bg-accent-950/40">
        <p className="text-sm font-semibold text-accent-900 dark:text-accent-100">
          AI is required and always on in byok-budget
        </p>
        <p className="mt-1 text-xs text-slate-600 dark:text-slate-300">
          Your transaction feed, proactive insights, and goals are managed by your AI agent. Connect an API key
          or subscription credential and verify it live to continue. Privacy scopes and your monthly cost cap
          still apply.
        </p>
      </div>

      <ProviderSetupPanel
        draft={draft}
        dispatch={dispatch}
        idPrefix="onboarding"
        presets={presetsForSurface('onboarding')}
        presetLayout="card"
        onPresetSelect={handlePresetSelected}
        showAuthModeField={preset.providerKind !== 'openai_compatible'}
        showModelField
        showBaseUrlField
        showApiKeyField
        apiKeyId="onboarding-ai-key"
        apiKeyAutoComplete="new-password"
        apiKeyLabel={
          <>
            {draft.authMode === 'oauth' ? 'Subscription OAuth token' : 'API key'}{' '}
            {preset.providerKind === 'openai_compatible'
              ? '(optional — local placeholder used if blank)'
              : '(required, stored in OS keychain)'}
          </>
        }
        apiKeyPlaceholder={
          preset.providerKind === 'openai_compatible'
            ? 'Leave blank to use local placeholder token'
            : draft.authMode === 'oauth'
              ? 'Paste subscription access token'
              : 'sk-...'
        }
        showLocalHint={false}
      />

      {(preset.id === 'ollama' || preset.id === 'lmstudio') && (
        <div className="space-y-2 rounded-xl bg-slate-100 p-4 text-xs text-slate-700 dark:bg-slate-900 dark:text-slate-300">
          {preset.id === 'ollama' ? (
            <>
              <p>
                Install Ollama on Linux: <code className="font-mono">curl -fsSL https://ollama.com/install.sh | sh</code>
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <code className="rounded bg-white px-2 py-1 font-mono dark:bg-slate-950">{ollamaPull}</code>
                <Button
                  type="button"
                  size="sm"
                  variant="secondary"
                  onClick={() => {
                    try {
                      void navigator.clipboard?.writeText(ollamaPull);
                    } catch {
                      // ignore clipboard denial
                    }
                    setCopied(true);
                    setTimeout(() => setCopied(false), 2000);
                  }}
                >
                  <Copy className="h-3 w-3" aria-hidden="true" /> {copied ? 'Copied' : 'Copy'}
                </Button>
                <span className="text-slate-500">
                  A placeholder local token is stored automatically if you leave the key blank.
                </span>
              </div>
            </>
          ) : (
            <p>Start the LM Studio local server (Developer → Local Server) on port 1234 before testing.</p>
          )}
        </div>
      )}

      <SubscriptionTosNotice
        checkboxId="onboarding-subscription-tos"
        acknowledged={tosAccepted}
        onAcknowledgedChange={setTosAccepted}
        compact
      />

      <div className="grid grid-cols-1 gap-4 rounded-xl border border-slate-200 bg-white p-4 sm:grid-cols-2 dark:border-slate-800 dark:bg-slate-900">
        <div className="flex flex-wrap items-center gap-2 sm:col-span-2">
          <Button type="button" size="sm" variant="secondary" onClick={() => void handleCreateProvider()} disabled={busy}>
            Save credential
          </Button>
          <Button type="button" size="sm" variant="ghost" onClick={() => void handleProbe()} disabled={busy}>
            Test connection (Probe)
          </Button>
          {preset.providerKind !== 'openai_compatible' && (
            <>
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled={busy || !tosAccepted}
                onClick={() => void handleBrowserSignIn()}
              >
                Sign in with {preset.providerKind === 'anthropic' ? 'Claude' : 'ChatGPT'} (browser)
              </Button>
              <Button
                type="button"
                size="sm"
                variant="ghost"
                disabled={busy || !tosAccepted}
                onClick={() => void handleImportLogin()}
              >
                Import {preset.providerKind === 'anthropic' ? 'Claude Code' : 'Codex'} login
              </Button>
            </>
          )}
          {providerLabel && (
            <Badge variant="success">
              <CheckCircle2 className="mr-1 h-3 w-3" aria-hidden="true" />
              Saved
            </Badge>
          )}
        </div>
        {probe && (
          <div role="status" className="space-y-2 rounded-lg bg-slate-50 p-3 text-xs sm:col-span-2 dark:bg-slate-950">
            <div className="flex flex-wrap items-center gap-2">
              <Badge variant={probe.reachable ? 'success' : 'warning'}>
                {probe.reachable ? 'reachable' : 'not reachable'}
              </Badge>
              {probe.supportsStructuredOutput && <Badge variant="accent">structured output</Badge>}
              <span className="text-slate-600 dark:text-slate-300">latency {probe.latencyMs} ms</span>
            </div>
            {probe.detail && <p className="text-slate-500 dark:text-slate-400">{probe.detail}</p>}
          </div>
        )}
      </div>
    </div>
  );
}
