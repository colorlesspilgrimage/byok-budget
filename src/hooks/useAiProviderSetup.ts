import { useReducer, useState } from 'react';
import type { IpcBridge } from '../lib/ipc';
import { formatIpcError } from '../lib/ipc';
import {
  AI_PRESETS,
  defaultDraftForPreset,
  getPresetById,
  getPresetByKindOrId,
  isLocalEndpoint,
  type AiPresetId,
  type ProviderDraft,
  type ProviderUpsertOverrides,
} from '../lib/aiProviders';
import type {
  AiAuthMode,
  AiProviderView,
  ProbeResult,
  UpsertProviderInput,
} from '../types';

export type ProviderDraftTextField =
  | 'label'
  | 'baseUrl'
  | 'model'
  | 'contextWindow'
  | 'apiKey';

export type ProviderDraftAction =
  | { type: 'selectPreset'; presetId: AiPresetId }
  | { type: 'setField'; field: ProviderDraftTextField; value: string }
  | { type: 'setAuthMode'; authMode: AiAuthMode }
  | { type: 'setAllowPrivateNetwork'; value: boolean }
  | { type: 'setOauthSource'; source: 'claude_code' | 'codex_cli' | null }
  | { type: 'hydrateFromProvider'; provider: AiProviderView }
  | { type: 'reset'; presetId?: AiPresetId; overrides?: Partial<ProviderDraft> };

/**
 * Draft reducer rules (documented for tests):
 * - `selectPreset` to a DIFFERENT preset resets label/baseUrl/model/contextWindow/
 *   authMode/allowPrivateNetwork/oauthSource to that preset's defaults, while
 *   preserving any typed `apiKey`.
 * - `selectPreset` to the SAME preset is a no-op, so user-edited model/baseUrl
 *   text is not wiped by re-clicking the already selected preset.
 * - `setField` updates one controlled text field without touching the others.
 * - `hydrateFromProvider` loads an existing provider for editing.
 * - `reset` returns to preset defaults (optional overrides, e.g. empty label).
 */
export function providerDraftReducer(
  state: ProviderDraft,
  action: ProviderDraftAction,
): ProviderDraft {
  switch (action.type) {
    case 'selectPreset': {
      if (state.presetId === action.presetId) return state;
      const preset = getPresetById(action.presetId) ?? AI_PRESETS[0];
      return { ...defaultDraftForPreset(preset), apiKey: state.apiKey };
    }
    case 'setField':
      return { ...state, [action.field]: action.value };
    case 'setAuthMode':
      return { ...state, authMode: action.authMode };
    case 'setAllowPrivateNetwork':
      return { ...state, allowPrivateNetwork: action.value };
    case 'setOauthSource':
      return { ...state, oauthSource: action.source };
    case 'hydrateFromProvider': {
      const preset = getPresetByKindOrId(action.provider.kind) ?? AI_PRESETS[0];
      const source = action.provider.oauthSource;
      return {
        presetId: preset.id,
        providerKind: action.provider.kind,
        label: action.provider.name,
        baseUrl: action.provider.baseUrl,
        model: preset.defaultModel,
        contextWindow: String(action.provider.contextWindow),
        authMode: action.provider.authMode ?? 'api_key',
        apiKey: '',
        allowPrivateNetwork: action.provider.allowPrivateNetwork,
        oauthSource: source === 'claude_code' || source === 'codex_cli' ? source : null,
      };
    }
    case 'reset': {
      const preset =
        getPresetById(action.presetId ?? state.presetId) ?? AI_PRESETS[0];
      return { ...defaultDraftForPreset(preset), ...action.overrides };
    }
  }
}

export interface ProviderDraftValidationOptions {
  requireLabel?: boolean;
  requireBaseUrl?: boolean;
  requireModel?: boolean;
  requireApiKey?: boolean;
  requireTosForOauth?: boolean;
  tosAccepted?: boolean;
  requireOauthConnected?: boolean;
  oauthConnected?: boolean;
}

function isLocalDraft(draft: ProviderDraft): boolean {
  return draft.providerKind === 'openai_compatible' || isLocalEndpoint(draft.baseUrl);
}

export function validateProviderDraft(
  draft: ProviderDraft,
  options: ProviderDraftValidationOptions = {},
): string | null {
  if (options.requireLabel && !draft.label.trim()) {
    return 'Provider name is required.';
  }
  if (options.requireBaseUrl !== false && !draft.baseUrl.trim()) {
    return 'Endpoint URL is required.';
  }
  if (options.requireModel !== false && !draft.model.trim()) {
    return 'Model is required.';
  }
  if (draft.authMode === 'oauth') {
    if (options.requireTosForOauth && !options.tosAccepted) {
      return 'Please read and acknowledge the subscription Terms of Service disclaimer before connecting a subscription.';
    }
    if (options.requireOauthConnected && !options.oauthConnected) {
      return 'Complete subscription browser sign-in or CLI import before continuing.';
    }
  } else if (options.requireApiKey && !draft.apiKey.trim() && !isLocalDraft(draft)) {
    return 'API key is required.';
  }
  return null;
}

export function canSubmitProviderDraft(
  draft: ProviderDraft,
  options: ProviderDraftValidationOptions = {},
): boolean {
  return validateProviderDraft(draft, options) === null;
}

/** Build the exact `ipc.aiUpsertProvider` payload from a provider draft. */
export function buildUpsertProviderInput(
  draft: ProviderDraft,
  overrides: ProviderUpsertOverrides = {},
): UpsertProviderInput {
  const rawContextWindow = Number(draft.contextWindow);
  const parsedContextWindow =
    Number.isFinite(rawContextWindow) && rawContextWindow > 0
      ? Math.round(rawContextWindow)
      : null;
  const preset = getPresetById(draft.presetId);
  return {
    id: overrides.id ?? null,
    kind: overrides.kind ?? draft.providerKind,
    name: overrides.name ?? (draft.label.trim() || preset?.providerName || 'AI Provider'),
    baseUrl:
      overrides.baseUrl !== undefined
        ? overrides.baseUrl
        : draft.baseUrl.trim() || null,
    allowPrivateNetwork: overrides.allowPrivateNetwork ?? draft.allowPrivateNetwork,
    contextWindow:
      overrides.contextWindow !== undefined
        ? overrides.contextWindow
        : parsedContextWindow,
    authMode: overrides.authMode ?? draft.authMode,
  };
}

/** Resolve a stored provider's capability probe model, if any. */
export function probeModelFromProvider(provider: AiProviderView): string {
  const capabilityModels = Array.isArray(provider.capabilities?.modelsFound)
    ? (provider.capabilities?.modelsFound as string[])
    : [];
  const probeModel =
    typeof provider.capabilities?.probeModel === 'string'
      ? provider.capabilities.probeModel
      : '';
  return probeModel || capabilityModels[0] || '';
}

export interface UseAiProviderSetupOptions {
  ipc: IpcBridge;
  initialPresetId?: AiPresetId;
  initialDraft?: Partial<ProviderDraft>;
  validation?: ProviderDraftValidationOptions;
}

export function useAiProviderSetup({
  ipc,
  initialPresetId = 'openai',
  initialDraft,
  validation = {},
}: UseAiProviderSetupOptions) {
  const [draft, dispatch] = useReducer(
    providerDraftReducer,
    { initialPresetId, initialDraft },
    (init): ProviderDraft => {
      const preset = getPresetById(init.initialPresetId) ?? AI_PRESETS[0];
      return { ...defaultDraftForPreset(preset), ...init.initialDraft };
    },
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [probe, setProbe] = useState<ProbeResult | null>(null);

  const validationError = validateProviderDraft(draft, validation);
  const canSubmit = validationError === null;

  function setField(field: ProviderDraftTextField, value: string) {
    dispatch({ type: 'setField', field, value });
  }

  function selectPreset(presetId: AiPresetId) {
    dispatch({ type: 'selectPreset', presetId });
  }

  function resetDraft(presetId?: AiPresetId, overrides?: Partial<ProviderDraft>) {
    dispatch({ type: 'reset', presetId, overrides });
  }

  function hydrateProvider(provider: AiProviderView) {
    dispatch({ type: 'hydrateFromProvider', provider });
  }

  async function runAction<T>(fn: () => Promise<T>): Promise<T | undefined> {
    setBusy(true);
    setError(null);
    try {
      return await fn();
    } catch (err) {
      setError(formatIpcError(err));
      return undefined;
    } finally {
      setBusy(false);
    }
  }

  async function upsertProvider(
    overrides: ProviderUpsertOverrides = {},
  ): Promise<AiProviderView> {
    return ipc.aiUpsertProvider(buildUpsertProviderInput(draft, overrides));
  }

  return {
    ipc,
    draft,
    dispatch,
    validationError,
    canSubmit,
    busy,
    error,
    notice,
    probe,
    setBusy,
    setError,
    setNotice,
    setProbe,
    setField,
    selectPreset,
    resetDraft,
    hydrateProvider,
    runAction,
    upsertProvider,
  };
}
