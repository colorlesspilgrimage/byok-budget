import type { Dispatch, ReactNode } from 'react';
import { Input, Select } from '../ui/input';
import {
  AI_PRESETS,
  getPresetById,
  ollamaPullCommand,
  type AiPreset,
  type ProviderDraft,
} from '../../lib/aiProviders';
import type { ProviderDraftAction } from '../../hooks/useAiProviderSetup';

export interface ProviderSetupPanelProps {
  draft: ProviderDraft;
  dispatch: Dispatch<ProviderDraftAction>;
  idPrefix: string;
  presets?: readonly AiPreset[];
  presetLayout?: 'compact' | 'card';
  showPresets?: boolean;
  showLabelField?: boolean;
  showAuthModeField?: boolean;
  showModelField?: boolean;
  showBaseUrlField?: boolean;
  showContextWindowField?: boolean;
  showAllowPrivateField?: boolean;
  showApiKeyField?: boolean;
  labelPlaceholder?: string;
  apiKeyLabel?: ReactNode;
  apiKeyPlaceholder?: string;
  apiKeyAutoComplete?: string;
  apiKeyId?: string;
  presetDisabled?: boolean;
  showLocalHint?: boolean;
  onPresetSelect?: (preset: AiPreset) => void;
}

export function ProviderSetupPanel({
  draft,
  dispatch,
  idPrefix,
  presets,
  presetLayout = 'card',
  showPresets = true,
  showLabelField = false,
  showAuthModeField = false,
  showModelField = false,
  showBaseUrlField = false,
  showContextWindowField = false,
  showAllowPrivateField = false,
  showApiKeyField = false,
  labelPlaceholder,
  apiKeyLabel,
  apiKeyPlaceholder,
  apiKeyAutoComplete = 'off',
  apiKeyId,
  presetDisabled = false,
  showLocalHint = true,
  onPresetSelect,
}: ProviderSetupPanelProps) {
  const visiblePresets = presets ?? AI_PRESETS;
  const preset = getPresetById(draft.presetId) ?? AI_PRESETS[0];
  const modelListId = `${idPrefix}-model-list`;
  const apiKeyInputId = apiKeyId ?? `${idPrefix}-api-key`;

  return (
    <div className="space-y-3">
      {showPresets && (
        <div
          className={
            presetLayout === 'compact'
              ? 'grid grid-cols-2 gap-2 sm:grid-cols-4'
              : 'grid grid-cols-1 gap-3 sm:grid-cols-2'
          }
        >
          {visiblePresets.map((p) => {
            const selected = draft.presetId === p.id;
            return (
              <button
                key={p.id}
                type="button"
                disabled={presetDisabled}
                aria-pressed={selected}
                onClick={() => {
                  dispatch({ type: 'selectPreset', presetId: p.id });
                  onPresetSelect?.(p);
                }}
                className={
                  presetLayout === 'compact'
                    ? `cursor-pointer rounded-xl border px-3 py-2 text-left text-xs font-semibold transition-all ${
                        selected
                          ? 'border-accent-600 bg-accent-50 text-accent-900 dark:border-accent-500 dark:bg-accent-950 dark:text-accent-100'
                          : 'border-slate-200 text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800'
                      }`
                    : `cursor-pointer rounded-xl border p-3 text-left ${
                        selected
                          ? 'border-accent-600 bg-accent-50 dark:border-accent-500 dark:bg-accent-950/40'
                          : 'border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900'
                      }`
                }
              >
                {presetLayout === 'compact' ? (
                  p.label
                ) : (
                  <>
                    <div className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                      {p.label}
                    </div>
                    {p.baseUrl && (
                      <div className="mt-0.5 font-mono text-[11px] text-slate-500 dark:text-slate-400">
                        {p.baseUrl}
                      </div>
                    )}
                    <p className="mt-1 text-xs text-slate-600 dark:text-slate-300">
                      {p.description}
                    </p>
                  </>
                )}
              </button>
            );
          })}
        </div>
      )}

      {showLocalHint && preset.id === 'ollama' && (
        <p className="rounded-lg bg-slate-100 px-3 py-2 text-[11px] text-slate-600 dark:bg-slate-900 dark:text-slate-300">
          Local model hint:{' '}
          <code className="rounded bg-white px-1.5 py-0.5 font-mono dark:bg-slate-950">
            {ollamaPullCommand(preset.defaultModel)}
          </code>
        </p>
      )}

      {(showLabelField ||
        showAuthModeField ||
        showModelField ||
        showBaseUrlField ||
        showContextWindowField ||
        showAllowPrivateField ||
        showApiKeyField) && (
        <div className="grid gap-3 sm:grid-cols-2">
          {showLabelField && (
            <div>
              <label
                htmlFor={`${idPrefix}-name`}
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                Provider name
              </label>
              <Input
                id={`${idPrefix}-name`}
                value={draft.label}
                onChange={(e) =>
                  dispatch({ type: 'setField', field: 'label', value: e.target.value })
                }
                placeholder={labelPlaceholder}
              />
            </div>
          )}

          {showAuthModeField && (
            <div className={showLabelField ? '' : 'sm:col-span-2'}>
              <label
                htmlFor={`${idPrefix}-auth-mode`}
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                Credential type
              </label>
              <Select
                id={`${idPrefix}-auth-mode`}
                value={draft.authMode}
                onChange={(e) =>
                  dispatch({
                    type: 'setAuthMode',
                    authMode: e.target.value === 'oauth' ? 'oauth' : 'api_key',
                  })
                }
                className="w-full"
              >
                <option value="api_key">API key (pay per token)</option>
                <option value="oauth">Subscription OAuth token (Pro / Plus)</option>
              </Select>
            </div>
          )}

          {showModelField && (
            <div>
              <label
                htmlFor={`${idPrefix}-model`}
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                Model
              </label>
              <Input
                id={`${idPrefix}-model`}
                list={modelListId}
                value={draft.model}
                onChange={(e) =>
                  dispatch({ type: 'setField', field: 'model', value: e.target.value })
                }
                placeholder={preset.defaultModel}
              />
              <datalist id={modelListId}>
                {preset.recommendedModels.map((model) => (
                  <option key={model} value={model} />
                ))}
              </datalist>
            </div>
          )}

          {showBaseUrlField && (
            <div className={showLabelField ? '' : 'sm:col-span-2'}>
              <label
                htmlFor={`${idPrefix}-base-url`}
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                Endpoint URL
              </label>
              <Input
                id={`${idPrefix}-base-url`}
                value={draft.baseUrl}
                onChange={(e) =>
                  dispatch({ type: 'setField', field: 'baseUrl', value: e.target.value })
                }
                placeholder={preset.baseUrl ?? ''}
              />
            </div>
          )}

          {showContextWindowField && (
            <div>
              <label
                htmlFor={`${idPrefix}-context-window`}
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                Context window (tokens)
              </label>
              <Input
                id={`${idPrefix}-context-window`}
                value={draft.contextWindow}
                onChange={(e) =>
                  dispatch({
                    type: 'setField',
                    field: 'contextWindow',
                    value: e.target.value,
                  })
                }
                inputMode="numeric"
              />
            </div>
          )}

          {showApiKeyField && (
            <div className={showLabelField ? '' : 'sm:col-span-2'}>
              <label
                htmlFor={apiKeyInputId}
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                {apiKeyLabel ??
                  (draft.authMode === 'oauth' ? 'Subscription OAuth access token' : 'API key')}
              </label>
              <Input
                id={apiKeyInputId}
                type="password"
                autoComplete={apiKeyAutoComplete}
                value={draft.apiKey}
                onChange={(e) =>
                  dispatch({ type: 'setField', field: 'apiKey', value: e.target.value })
                }
                placeholder={apiKeyPlaceholder ?? 'Paste your secret key or token'}
              />
            </div>
          )}

          {showAllowPrivateField && (
            <label className="flex items-center gap-2 text-xs text-slate-600 sm:col-span-2 dark:text-slate-300">
              <input
                type="checkbox"
                checked={draft.allowPrivateNetwork}
                onChange={(e) =>
                  dispatch({
                    type: 'setAllowPrivateNetwork',
                    value: e.target.checked,
                  })
                }
              />
              Allow private network (LAN endpoints)
            </label>
          )}
        </div>
      )}
    </div>
  );
}
