import { useEffect, useState } from 'react';
import { Sparkles } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { useResolvedIpc } from '../../lib/workspace';
import type { Budget } from '../../types';
import { PlaidCredentialsCard } from '../plaid/PlaidCredentialsCard';
import type { TabId } from '../../lib/tabs';
import { BudgetFormFields } from '../common/BudgetFormFields';
import { Button } from '../ui/button';
import { OnboardingAiStep } from './OnboardingAiStep';
import {
  STARTING_POINTS,
  STEP_TITLES,
  landingTabFor,
  startingPointTitle,
  type StartingPoint,
} from './onboardingModel';
import { useOnboardingAi } from './useOnboardingAi';
import { useOnboardingBudget } from './useOnboardingBudget';

export interface OnboardingCompletion {
  landingTab: TabId;
  budgetId?: string;
}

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
  const [source, setSource] = useState<StartingPoint>('clean');
  const [plaidReady, setPlaidReady] = useState(false);

  const ai = useOnboardingAi({ ipc, onActivated: () => setStep(5) });
  const { busy, error, preset, aiEnabled, runAction } = ai;
  const { createdBudget, demoBudget, ensureWorkingBudget, ensureDemoBudget, skipBudgetId, finishBudgetId } =
    useOnboardingBudget({ ipc, budgets, budgetMode, budgetName, currency });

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

  async function handleSkip() {
    await runAction(async () => {
      await ipc.setAppFlag('onboarding_completed', 'true');
      await onCompleted({ landingTab: 'budget', budgetId: skipBudgetId() });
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
        await ensureDemoBudget();
        setStep(3);
      });
      return;
    }
    await runAction(async () => {
      await ensureWorkingBudget();
      setStep(3);
    });
  }

  async function handleFinish() {
    await runAction(async () => {
      const r = await ipc.aiGetReadiness();
      if (!r.ready) {
        setStep(4);
        ai.setAiEnabled(false);
        throw new Error('Verify and activate an AI provider credential before finishing setup.');
      }
      await ipc.setAppFlag('onboarding_completed', 'true');
      await onCompleted({ landingTab: landingTabFor(source), budgetId: finishBudgetId(source) });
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
                {STARTING_POINTS.map((card) => (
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

          {step === 4 && <OnboardingAiStep ai={ai} />}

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
                    {startingPointTitle(source)}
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
                onClick={() => void ai.handleStep4Next()}
                disabled={busy || !ai.canSubmit}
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
