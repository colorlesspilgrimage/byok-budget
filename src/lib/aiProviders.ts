import type { AiAuthMode, AiProviderKind } from '../types';

/** Surfaces that offer quick-pick presets. Existing-provider editors omit this list. */
export type AiPresetSurface = 'gate' | 'onboarding' | 'settings';

/**
 * How a preset obtains its credential:
 * - `local`: loopback / local server; a placeholder key is accepted when blank.
 * - `apiKey`: cloud API key pasted by the user.
 * - `oauth`: subscription token obtained via browser sign-in or CLI import.
 */
export type AiPresetAuthKind = 'api_key' | 'oauth' | 'local';

export type AiPresetId =
  | 'ollama'
  | 'lmstudio'
  | 'openai'
  | 'anthropic'
  | 'codex_oauth'
  | 'claude_subscription';

export interface AiPreset {
  readonly id: AiPresetId;
  readonly label: string;
  readonly providerKind: AiProviderKind;
  readonly providerName: string;
  readonly baseUrl: string | null;
  readonly defaultModel: string;
  readonly contextWindow: number;
  readonly recommendedModels: readonly string[];
  readonly authKind: AiPresetAuthKind;
  readonly defaultAuthMode: AiAuthMode;
  readonly envOrPlaceholder: string;
  readonly description: string;
  readonly surfaces: readonly AiPresetSurface[];
  readonly docsUrl?: string;
}

export const OLLAMA_BASE_URL = 'http://127.0.0.1:11434/v1';
export const LMSTUDIO_BASE_URL = 'http://127.0.0.1:1234/v1';
/** Must match Rust `default_probe_model_for_kind` in `src-tauri/src/ai/activation.rs` and `probe.rs`. */
export const OLLAMA_DEFAULT_MODEL = 'llama3.1';
export const CODEX_OAUTH_BASE_URL = 'https://chatgpt.com/backend-api/codex';
export const CODEX_OAUTH_MODEL = 'gpt-6-luna';
export const CODEX_OAUTH_CONTEXT_WINDOW = 272_000;
export const LOCAL_PLACEHOLDER_KEY = 'local-llm';

/**
 * Single source of truth for AI provider presets, default models, base URLs,
 * context windows and OAuth subscription defaults.
 */
export const AI_PRESETS = [
  {
    id: 'ollama',
    label: 'Ollama (local, free)',
    providerKind: 'openai_compatible',
    providerName: 'Ollama',
    baseUrl: OLLAMA_BASE_URL,
    defaultModel: OLLAMA_DEFAULT_MODEL,
    contextWindow: 32_768,
    recommendedModels: ['llama3.1', 'qwen2.5'],
    authKind: 'local',
    defaultAuthMode: 'api_key',
    envOrPlaceholder: LOCAL_PLACEHOLDER_KEY,
    description: 'Runs models entirely on your machine — no API key or cloud cost required.',
    surfaces: ['gate', 'onboarding', 'settings'],
    docsUrl: 'https://ollama.com',
  },
  {
    id: 'lmstudio',
    label: 'LM Studio (local)',
    providerKind: 'openai_compatible',
    providerName: 'LM Studio',
    baseUrl: LMSTUDIO_BASE_URL,
    defaultModel: 'local-model',
    contextWindow: 8_192,
    recommendedModels: ['local-model', 'llama3.1'],
    authKind: 'local',
    defaultAuthMode: 'api_key',
    envOrPlaceholder: LOCAL_PLACEHOLDER_KEY,
    description: 'Uses the OpenAI-compatible local server from LM Studio on port 1234.',
    surfaces: ['gate', 'onboarding', 'settings'],
    docsUrl: 'https://lmstudio.ai',
  },
  {
    id: 'openai',
    label: 'OpenAI',
    providerKind: 'openai',
    providerName: 'OpenAI',
    baseUrl: 'https://api.openai.com/v1',
    defaultModel: 'gpt-4o-mini',
    contextWindow: 128_000,
    recommendedModels: ['gpt-4o-mini', 'gpt-4o'],
    authKind: 'api_key',
    defaultAuthMode: 'api_key',
    envOrPlaceholder: 'sk-...',
    description: 'Use an OpenAI API key, or sign in with a ChatGPT Plus/Pro subscription via browser below.',
    surfaces: ['gate', 'onboarding', 'settings'],
    docsUrl: 'https://platform.openai.com/api-keys',
  },
  {
    id: 'anthropic',
    label: 'Anthropic',
    providerKind: 'anthropic',
    providerName: 'Anthropic',
    baseUrl: 'https://api.anthropic.com',
    defaultModel: 'claude-3-5-haiku-latest',
    contextWindow: 200_000,
    recommendedModels: ['claude-3-5-haiku-latest', 'claude-sonnet-4-5'],
    authKind: 'api_key',
    defaultAuthMode: 'api_key',
    envOrPlaceholder: 'sk-ant-...',
    description: 'Use an Anthropic API key, or sign in with a Claude Pro/Max subscription via browser below.',
    surfaces: ['gate', 'onboarding', 'settings'],
    docsUrl: 'https://console.anthropic.com/settings/keys',
  },
  {
    id: 'codex_oauth',
    label: 'ChatGPT / Codex Subscription',
    providerKind: 'openai',
    providerName: 'ChatGPT / Codex Subscription',
    baseUrl: CODEX_OAUTH_BASE_URL,
    defaultModel: CODEX_OAUTH_MODEL,
    contextWindow: CODEX_OAUTH_CONTEXT_WINDOW,
    recommendedModels: [CODEX_OAUTH_MODEL],
    authKind: 'oauth',
    defaultAuthMode: 'oauth',
    envOrPlaceholder: 'Paste OAuth bearer token',
    description: 'ChatGPT Plus/Pro subscription via browser sign-in or local Codex CLI import.',
    // Not a quick-pick card: OAuth subscriptions are launched from the provider panels' sign-in buttons.
    surfaces: [],
  },
  {
    id: 'claude_subscription',
    label: 'Claude Subscription',
    providerKind: 'anthropic',
    providerName: 'Claude Subscription',
    baseUrl: 'https://api.anthropic.com',
    defaultModel: 'claude-3-5-haiku-latest',
    contextWindow: 200_000,
    recommendedModels: ['claude-3-5-haiku-latest', 'claude-sonnet-4-5'],
    authKind: 'oauth',
    defaultAuthMode: 'oauth',
    envOrPlaceholder: 'Paste OAuth bearer token',
    description: 'Claude Pro/Max subscription via browser sign-in or local Claude Code CLI import.',
    // Not a quick-pick card: OAuth subscriptions are launched from the provider panels' sign-in buttons.
    surfaces: [],
  },
] as const satisfies readonly AiPreset[];

/** Draft state for a single provider setup form. */
export interface ProviderDraft {
  presetId: AiPresetId;
  providerKind: AiProviderKind;
  label: string;
  baseUrl: string;
  model: string;
  contextWindow: string;
  authMode: AiAuthMode;
  apiKey: string;
  allowPrivateNetwork: boolean;
  oauthSource: 'claude_code' | 'codex_cli' | null;
}

export interface ProviderUpsertOverrides {
  id?: string | null;
  kind?: AiProviderKind;
  name?: string;
  baseUrl?: string | null;
  allowPrivateNetwork?: boolean;
  contextWindow?: number | null;
  authMode?: AiAuthMode;
}

export function presetsForSurface(surface: AiPresetSurface): readonly AiPreset[] {
  return AI_PRESETS.filter((preset) =>
    (preset.surfaces as readonly AiPresetSurface[]).includes(surface),
  );
}

export function getPresetById(id: string): AiPreset | undefined {
  return AI_PRESETS.find((preset) => preset.id === id);
}

/**
 * Resolve a preset by explicit preset id or by provider kind
 * (`openai`, `anthropic`, `openai_compatible`). For a kind, the first
 * quick-pick preset for that kind wins (e.g. `openai_compatible` -> Ollama).
 */
export function getPresetByKindOrId(kindOrId: string): AiPreset | undefined {
  const byId = AI_PRESETS.find((preset) => preset.id === kindOrId);
  if (byId) return byId;
  return AI_PRESETS.find(
    (preset) => preset.providerKind === kindOrId && preset.surfaces.length > 0,
  );
}

export function presetForProviderKind(kind: AiProviderKind): AiPreset {
  if (kind === 'openai') return getPresetById('openai') ?? AI_PRESETS[0];
  if (kind === 'anthropic') return getPresetById('anthropic') ?? AI_PRESETS[0];
  return getPresetById('ollama') ?? AI_PRESETS[0];
}

export function oauthPresetForSource(source: 'claude_code' | 'codex_cli'): AiPreset {
  return (
    getPresetById(source === 'claude_code' ? 'claude_subscription' : 'codex_oauth') ??
    AI_PRESETS[0]
  );
}

export function isLocalEndpoint(baseUrl: string): boolean {
  const trimmed = baseUrl.trim().toLowerCase();
  return trimmed.includes('127.0.0.1') || trimmed.includes('localhost') || trimmed.includes('[::1]');
}

export function isLocalPresetAuth(preset: AiPreset): boolean {
  return preset.authKind === 'local';
}

export function defaultDraftForPreset(preset: AiPreset): ProviderDraft {
  return {
    presetId: preset.id,
    providerKind: preset.providerKind,
    label: preset.providerName,
    baseUrl: preset.baseUrl ?? '',
    model: preset.defaultModel,
    contextWindow: String(preset.contextWindow),
    authMode: preset.defaultAuthMode,
    apiKey: '',
    allowPrivateNetwork: preset.providerKind === 'openai_compatible',
    oauthSource: null,
  };
}

export function ollamaPullCommand(model: string): string {
  return `ollama pull ${model.trim() || OLLAMA_DEFAULT_MODEL}`;
}
