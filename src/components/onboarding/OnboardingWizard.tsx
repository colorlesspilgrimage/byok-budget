import { useEffect, useRef, useState } from 'react';
import { CheckCircle2, Copy, Sparkles } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { queryStoreFor } from '../../lib/queryStore';
import { useResolvedIpc } from '../../lib/workspace';
import type { Budget } from '../../types';
import { PlaidCredentialsCard } from '../plaid/PlaidCredentialsCard';
import type { TabId } from '../../lib/tabs';
import { BudgetFormFields } from '../common/BudgetFormFields';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { SubscriptionTosNotice } from '../ai/SubscriptionTosNotice';
import { ProviderSetupPanel } from '../ai/ProviderSetupPanel';
import {
  AI_PRESETS,
  CODEX_OAUTH_BASE_URL,
  CODEX_OAUTH_CONTEXT_WINDOW,
  CODEX_OAUTH_MODEL,
  LOCAL_PLACEHOLDER_KEY,
  getPresetById,
  ollamaPullCommand,
  presetsForSurface,
  type AiPreset,
} from '../../lib/aiProviders';
import { useAiProviderSetup } from '../../hooks/useAiProviderSetup';

export interface OnboardingCompletion {
  landingTab: TabId;
  budgetId?: string;
}

type StartingPoint = 'demo' | 'csv' | 'plaid' | 'clean';

const STEP_TITLES = [
  'Welcome & budget',
  'Starting point',
  'Plaid setup (optional)',
  'AI / BYOK setup (required)',
  'Ready summary',
];

export function OnboardingWizard({
  ipc: ipcProp,
  budgets,
  onCompleted,
}: {
  ipc?: IpcBridge;
  budgets: Budget[];
  onCompleted: (completion: OnboardingCompletion) => void | Promise<void>;
}) {
  const ipc = useResolvedIpc(ipcProp);
  const [step, setStep] = useState(1);
  const [budgetMode, setBudgetMode] = useState<'existing' | 'new'>(budgets.length > 0 ? 'existing' : 'new');
  const [budgetName, setBudgetName] = useState('My Budget');
  const [currency, setCurrency] = useState('USD');
  const [source, setSource] = useState<StartingPoint>(budgets.length > 0 ? 'clean' : 'clean');

  const [createdBudget, setCreatedBudget] = useState<Budget | null>(null);
  const [demoBudget, setDemoBudget] = useState<Budget | null>(null);

  const [plaidReady, setPlaidReady] = useState(false);
  const [providerId, setProviderId] = useState<string | null>(null);
  const [providerLabel, setProviderLabel] = useState<string | null>(null);
  const [aiEnabled, setAiEnabled] = useState(false);
  const [tosAccepted, setTosAccepted] = useState(false);
  const [copied, setCopied] = useState(false);
  const workingBudgetRef = useRef<string | null>(null);

  const setup = useAiProviderSetup({
    ipc,
    initialPresetId: 'ollama',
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
    probe,
    setError,
    setProbe,
    setField,
    runAction,
  } = setup;

  const preset = getPresetById(draft.presetId) ?? AI_PRESETS[0];

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const cfg = await ipc.plaidGetConfig();
        if (active && cfg.hasSecret) setPlaidReady(true);
      } catch {
        // Best-effort status badge only.
      }
    })();
    return () => {
      active = false;
    };
  }, [ipc]);

  async function ensureWorkingBudget(): Promise<string> {
    if (workingBudgetRef.current) return workingBudgetRef.current;
    if (budgetMode === 'existing' && budgets.length > 0) {
      workingBudgetRef.current = budgets[0].id;
      return budgets[0].id;
    }
    const created = await ipc.createBudget(budgetName.trim() || 'My Budget', currency);
    workingBudgetRef.current = created.id;
    setCreatedBudget(created);
    return created.id;
  }

  async function handleSkip() {
    await runAction(async () => {
      await ipc.setAppFlag('onboarding_completed', 'true');
      await onCompleted({ landingTab: 'budget', budgetId: workingBudgetRef.current ?? budgets[0]?.id });
    });
  }

  async function handleStep1Next() {
    await runAction(async () => {
      await ensureWorkingBudget();
      setStep(2);
    });
  }

  async function chooseStartingPoint(next: StartingPoint) {
    setSource(next);
    if (next === 'demo') {
      await runAction(async () => {
        if (!demoBudget) {
          const demo = await ipc.createDemoBudget();
          setDemoBudget(demo);
        }
        setStep(3);
      });
      return;
    }
    await runAction(async () => {
      await ensureWorkingBudget();
      setStep(3);
    });
  }

  function effectiveOauthBaseUrl(): string {
    return draft.oauthSource === 'codex_cli' ? CODEX_OAUTH_BASE_URL : (preset.baseUrl ?? '');
  }

  function effectiveAiModel(): string {
    return draft.oauthSource === 'codex_cli'
      ? CODEX_OAUTH_MODEL
      : draft.model.trim() || preset.defaultModel;
  }

  function handlePresetSelected(_next: AiPreset) {
    setProviderId(null);
    setProviderLabel(null);
    setProbe(null);
    setAiEnabled(false);
    setError(null);
  }

  async function createAiProvider(): Promise<string> {
    const oauthSource = draft.oauthSource;
    const baseUrl = oauthSource ? effectiveOauthBaseUrl() : (preset.baseUrl ?? '');
    const created = await setup.upsertProvider({
      id: providerId,
      kind: preset.providerKind,
      name: preset.providerName,
      baseUrl,
      contextWindow:
        oauthSource === 'codex_cli' ? CODEX_OAUTH_CONTEXT_WINDOW : preset.contextWindow,
      authMode: oauthSource ? 'oauth' : draft.authMode,
    });
    const localPlaceholder =
      !draft.apiKey.trim() && preset.authKind === 'local' ? LOCAL_PLACEHOLDER_KEY : '';
    const keyToSave = oauthSource ? '' : draft.apiKey.trim() || localPlaceholder;
    if (keyToSave) {
      await ipc.aiSaveApiKey(created.id, keyToSave);
    }
    setProviderId(created.id);
    setProviderLabel(`${preset.label} · ${baseUrl}`);
    setField('apiKey', '');
    setAiEnabled(false);
    return created.id;
  }

  async function handleCreateProvider() {
    await runAction(async () => {
      await createAiProvider();
    });
  }

  async function handleProbe() {
    await runAction(async () => {
      const id = await createAiProvider();
      const result = await ipc.aiProbeProvider(id, effectiveAiModel());
      setProbe(result);
    });
  }

  async function handleStep4Next() {
    await runAction(async () => {
      const id = await createAiProvider();
      const r = await ipc.aiActivateProvider({
        providerId: id,
        model: effectiveAiModel(),
      });
      if (!r.ready) {
        throw new Error(r.reason);
      }
      setAiEnabled(true);
      queryStoreFor(ipc).invalidate('ai');
      setStep(5);
    });
  }

  async function handleFinish() {
    await runAction(async () => {
      const r = await ipc.aiGetReadiness();
      if (!r.ready) {
        setStep(4);
        setAiEnabled(false);
        throw new Error('Verify and activate an AI provider credential before finishing setup.');
      }
      await ipc.setAppFlag('onboarding_completed', 'true');
      const landingTab: TabId =
        source === 'csv' ? 'import' : source === 'plaid' ? 'banks' : 'budget';
      const budgetId =
        source === 'demo'
          ? (demoBudget?.id ?? workingBudgetRef.current ?? undefined)
          : (workingBudgetRef.current ?? createdBudget?.id ?? budgets[0]?.id);
      await onCompleted({ landingTab, budgetId });
    });
  }

  const currentBudgetLabel =
    source === 'demo'
      ? (demoBudget?.name ?? 'Synthetic Demo Budget')
      : budgetMode === 'new'
        ? (createdBudget?.name ?? budgetName)
        : (budgets[0]?.name ?? 'Existing budget');
  const currentCurrency =
    source !== 'demo' && budgetMode === 'new'
      ? currency
      : source !== 'demo' && budgets[0]
        ? budgets[0].currencyCode
        : currency;

  const ollamaModel = preset.defaultModel;
  const ollamaPull = ollamaPullCommand(ollamaModel);

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Onboarding guide"
      className="fixed inset-0 animate-backdrop-in z-50 flex items-center justify-center bg-black/50 p-4"
    >
      <div className="animate-modal-in flex max-h-[92vh] w-full max-w-4xl flex-col overflow-hidden rounded-2xl bg-slate-50 shadow-2xl dark:bg-slate-950">
        <div className="flex items-center justify-between border-b border-slate-200 bg-white px-6 py-4 dark:border-slate-800 dark:bg-slate-900">
          <div>
            <h1 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
              Welcome to byok-budget — setup guide
            </h1>
            <p className="text-xs text-slate-500 dark:text-slate-400">
              Step {step} of 5 · {STEP_TITLES[step - 1]}
            </p>
          </div>
          {step < 4 && (
            <Button type="button" size="sm" variant="ghost" onClick={() => void handleSkip()} disabled={busy}>
              Skip
            </Button>
          )}
        </div>

        <div className="grid grid-cols-5 gap-2 px-6 pt-4" aria-label={`Step ${step} of 5`}>
          {[1, 2, 3, 4, 5].map((n) => (
            <div
              key={n}
              className={`h-1.5 rounded-full ${n <= step ? 'bg-accent-600' : 'bg-slate-200 dark:bg-slate-800'}`}
            />
          ))}
        </div>

        <div className="flex-1 space-y-4 overflow-y-auto p-6">
          {error && (
            <p role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
              {error}
            </p>
          )}

          {step === 1 && (
            <div className="space-y-5 rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
              <div className="space-y-2">
                <h2 className="text-base font-semibold text-slate-900 dark:text-slate-100">
                  Your money data stays on your device
                </h2>
                <p className="text-sm text-slate-600 dark:text-slate-300">
                  byok-budget is local-first and MIT licensed. Your budget database and secrets never leave this
                  computer unless you explicitly connect Plaid or a cloud AI provider.{' '}
                  <strong>AI is a core feature</strong> — you&apos;ll verify an API key or subscription on step 4. v1 tracks one home currency per budget.
                </p>
              </div>

              <fieldset className="space-y-2">
                <legend className="text-xs font-semibold uppercase tracking-wide text-slate-500">
                  Budget setup
                </legend>
                {budgets.length > 0 && (
                  <div className="flex items-center gap-2">
                    <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
                      <input
                        type="radio"
                        name="onboarding-budget-mode"
                        value="existing"
                        checked={budgetMode === 'existing'}
                        onChange={() => setBudgetMode('existing')}
                      />
                      Use current budget
                    </label>
                    <span className="text-xs text-slate-500 dark:text-slate-400">({budgets[0].name})</span>
                  </div>
                )}
                <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
                  <input
                    type="radio"
                    name="onboarding-budget-mode"
                    value="new"
                    checked={budgetMode === 'new'}
                    onChange={() => setBudgetMode('new')}
                  />
                  Create a new budget
                </label>
              </fieldset>

              {(budgetMode === 'new' || budgets.length === 0) && (
                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  <BudgetFormFields
                    nameId="onboarding-budget-name"
                    currencyId="onboarding-currency"
                    currencyLabel="Home currency"
                    name={budgetName}
                    currency={currency}
                    onNameChange={setBudgetName}
                    onCurrencyChange={setCurrency}
                    namePlaceholder="My Budget"
                  />
                </div>
              )}
            </div>
          )}

          {step === 2 && (
            <div className="space-y-4">
              <p className="text-sm text-slate-600 dark:text-slate-300">
                Choose how you want to start. CSV import and manual entry are first-class, permanent workflows.
              </p>
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                {(
                  [
                    {
                      id: 'demo',
                      title: 'Explore a synthetic demo',
                      desc: 'Create and open a synthetic six-month demo budget labeled DEMO DATA — safe to experiment with.',
                    },
                    {
                      id: 'csv',
                      title: 'Import bank CSV',
                      desc: 'Finish onboarding on the Import page with a 4-step bank CSV wizard and rollback support.',
                    },
                    {
                      id: 'plaid',
                      title: 'Connect banks with Plaid',
                      desc: 'Configure your own Plaid developer credentials and connect banks via Hosted Link.',
                    },
                    {
                      id: 'clean',
                      title: 'Start clean',
                      desc: 'Use a clean real budget with default categories and add accounts manually.',
                    },
                  ] as Array<{ id: StartingPoint; title: string; desc: string }>
                ).map((card) => (
                  <button
                    key={card.id}
                    type="button"
                    disabled={busy}
                    onClick={() => void chooseStartingPoint(card.id)}
                    aria-pressed={source === card.id}
                    className={`cursor-pointer rounded-xl border p-4 text-left transition-colors ${
                      source === card.id
                        ? 'border-accent-600 bg-accent-50/70 dark:border-accent-500 dark:bg-accent-950/40'
                        : 'border-slate-200 bg-white hover:border-accent-400 dark:border-slate-800 dark:bg-slate-900'
                    }`}
                  >
                    <div className="text-sm font-semibold text-slate-900 dark:text-slate-100">{card.title}</div>
                    <p className="mt-1.5 text-xs leading-relaxed text-slate-600 dark:text-slate-400">{card.desc}</p>
                  </button>
                ))}
              </div>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                Select a card above to continue to the next step. You can go back at any time.
              </p>
            </div>
          )}

          {step === 3 && (
            <div className="space-y-4">
              <div className="rounded-xl border border-slate-200 bg-white p-4 text-xs leading-relaxed text-slate-600 dark:border-slate-800 dark:bg-slate-900 dark:text-slate-300">
                <h2 className="mb-1 text-sm font-semibold text-slate-900 dark:text-slate-100">
                  Plaid billing — candid summary
                </h2>
                <ul className="list-disc space-y-1 pl-5">
                  <li>
                    <strong>Trial:</strong> free Production access for up to <strong>10 Production Items</strong> for
                    eligible new US/CA teams created on or after <strong>April 15, 2026</strong>.
                  </li>
                  <li>
                    <strong>Pay-as-you-go:</strong> per-item/product usage billing — check current rates in the Plaid
                    Dashboard before linking real banks.
                  </li>
                  <li>
                    Bank linking uses <strong>Hosted Link</strong>, which opens in your system browser. Secrets and
                    access tokens live in the OS keychain only.
                  </li>
                </ul>
              </div>
              <PlaidCredentialsCard
                ipc={ipc}
                onSaved={async () => {
                  const cfg = await ipc.plaidGetConfig();
                  setPlaidReady(cfg.hasSecret);
                }}
              />
            </div>
          )}

          {step === 4 && (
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
                        onClick={() =>
                          void runAction(async () => {
                            if (!tosAccepted) {
                              throw new Error('Please acknowledge the subscription Terms of Service disclaimer before signing in with a subscription.');
                            }
                            const src = preset.providerKind === 'anthropic' ? 'claude_code' : 'codex_cli';
                            // Upsert the base provider without touching any stored browser OAuth tokens.
                            const baseUrl = src === 'codex_cli' ? CODEX_OAUTH_BASE_URL : (preset.baseUrl ?? '');
                            const modelToUse = src === 'codex_cli' ? CODEX_OAUTH_MODEL : preset.defaultModel;
                            const created = await ipc.aiUpsertProvider({
                              id: providerId,
                              kind: preset.providerKind,
                              name: preset.providerName,
                              baseUrl,
                              contextWindow:
                                src === 'codex_cli'
                                  ? CODEX_OAUTH_CONTEXT_WINDOW
                                  : preset.contextWindow,
                              authMode: 'oauth',
                            });
                            await ipc.aiBrowserOauthLogin(src, created.id);
                            setProviderId(created.id);
                            setField('apiKey', '');
                            setField('baseUrl', baseUrl);
                            setField('model', modelToUse);
                            dispatch({ type: 'setAuthMode', authMode: 'oauth' });
                            dispatch({ type: 'setOauthSource', source: src });
                            setProviderLabel(`${preset.label} · browser sign-in connected`);
                          })
                        }
                      >
                        Sign in with {preset.providerKind === 'anthropic' ? 'Claude' : 'ChatGPT'} (browser)
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        disabled={busy || !tosAccepted}
                        onClick={() =>
                          void runAction(async () => {
                            if (!tosAccepted) {
                              throw new Error('Please acknowledge the subscription Terms of Service disclaimer before importing a subscription login.');
                            }
                            const id = await createAiProvider();
                            const src = preset.providerKind === 'anthropic' ? 'claude_code' : 'codex_cli';
                            await ipc.aiImportLocalSubscription(src, id);
                            dispatch({ type: 'setOauthSource', source: src });
                            setProviderId(id);
                            setProviderLabel(`${preset.label} · subscription token imported`);
                          })
                        }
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
          )}

          {step === 5 && (
            <div className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
              <div className="flex items-center gap-2">
                <Sparkles className="h-5 w-5 text-accent-600" aria-hidden="true" />
                <h2 className="text-base font-semibold text-slate-900 dark:text-slate-100">You&apos;re ready to budget</h2>
              </div>
              <dl className="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
                <div>
                  <dt className="text-xs text-slate-500">Budget</dt>
                  <dd className="font-medium text-slate-800 dark:text-slate-200">{currentBudgetLabel}</dd>
                </div>
                <div>
                  <dt className="text-xs text-slate-500">Currency</dt>
                  <dd className="font-medium text-slate-800 dark:text-slate-200">{currentCurrency}</dd>
                </div>
                <div>
                  <dt className="text-xs text-slate-500">Starting point</dt>
                  <dd className="font-medium text-slate-800 dark:text-slate-200">
                    {source === 'demo'
                      ? 'Explore a synthetic demo'
                      : source === 'csv'
                        ? 'Import bank CSV'
                        : source === 'plaid'
                          ? 'Connect banks with Plaid'
                          : 'Start clean'}
                  </dd>
                </div>
                <div>
                  <dt className="text-xs text-slate-500">Plaid</dt>
                  <dd className="font-medium text-slate-800 dark:text-slate-200">
                    {plaidReady ? 'Credentials saved (connect banks on Banks & Sync)' : 'Skipped — manual & CSV ready'}
                  </dd>
                </div>
                <div>
                  <dt className="text-xs text-slate-500">AI features</dt>
                  <dd className="font-medium text-slate-800 dark:text-slate-200">
                    {aiEnabled ? `Verified & active (${preset.label})` : 'Required — verify on step 4 before finishing'}
                  </dd>
                </div>
              </dl>
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-slate-200 bg-white px-6 py-4 dark:border-slate-800 dark:bg-slate-900">
          <div>
            {step > 1 && (
              <Button type="button" variant="ghost" size="sm" onClick={() => setStep((s) => Math.max(1, s - 1))} disabled={busy}>
                Back
              </Button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {step === 1 && (
              <Button type="button" onClick={() => void handleStep1Next()} disabled={busy}>
                Next
              </Button>
            )}
            {step === 2 && (
              <Button type="button" variant="secondary" onClick={() => void chooseStartingPoint(source)} disabled={busy}>
                Continue with selected option
              </Button>
            )}
            {step === 3 && (
              <>
                <Button type="button" variant="secondary" onClick={() => setStep(4)} disabled={busy}>
                  Continue without Plaid
                </Button>
                <Button type="button" onClick={() => setStep(4)} disabled={busy}>
                  Next
                </Button>
              </>
            )}
            {step === 4 && (
              <Button
                type="button"
                onClick={() => void handleStep4Next()}
                disabled={busy || !setup.canSubmit}
              >
                {busy ? 'Verifying…' : 'Verify & activate AI'}
              </Button>
            )}
            {step === 5 && (
              <Button type="button" onClick={() => void handleFinish()} disabled={busy}>
                Finish
              </Button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
