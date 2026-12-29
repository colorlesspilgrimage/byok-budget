import { act, render, renderHook, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import {
  AI_PRESETS,
  CODEX_OAUTH_BASE_URL,
  CODEX_OAUTH_CONTEXT_WINDOW,
  CODEX_OAUTH_MODEL,
  OLLAMA_BASE_URL,
  getPresetById,
  getPresetByKindOrId,
  ollamaPullCommand,
  defaultDraftForPreset,
  presetsForSurface,
  type AiPreset,
  type AiPresetId,
} from '../lib/aiProviders';
import {
  buildUpsertProviderInput,
  canSubmitProviderDraft,
  providerDraftReducer,
  validateProviderDraft,
  useAiProviderSetup,
  type ProviderDraftAction,
} from '../hooks/useAiProviderSetup';
import { ProviderSetupPanel } from '../components/ai/ProviderSetupPanel';
import { MockIpc } from '../lib/mockIpc';

function presetById(id: AiPresetId): AiPreset {
  const preset = getPresetById(id);
  if (!preset) throw new Error(`missing preset ${id}`);
  return preset;
}

describe('AI provider preset catalog', () => {
  it('has unique ids and canonical defaults aligned with Rust/mock defaults', () => {
    const ids = AI_PRESETS.map((preset) => preset.id);
    expect(new Set(ids).size).toBe(ids.length);

    expect(JSON.stringify(AI_PRESETS)).not.toContain('llama3.1:8b');
    const ollama = presetById('ollama');
    expect(ollama.defaultModel).toBe('llama3.1');
    expect(ollama.baseUrl).toBe(OLLAMA_BASE_URL);
    expect(ollama.recommendedModels).toContain('llama3.1');
    expect(presetById('openai').defaultModel).toBe('gpt-4o-mini');
    expect(presetById('anthropic').defaultModel).toBe('claude-3-5-haiku-latest');
    expect(getPresetByKindOrId('openai_compatible')?.id).toBe('ollama');
    expect(getPresetByKindOrId('openai')?.id).toBe('openai');
    expect(getPresetByKindOrId('anthropic')?.id).toBe('anthropic');
    expect(getPresetByKindOrId('ollama')?.id).toBe('ollama');
  });

  it('keeps Codex OAuth defaults in the catalog and derives the Ollama pull hint', () => {
    const codex = presetById('codex_oauth');
    expect(codex.baseUrl).toBe(CODEX_OAUTH_BASE_URL);
    expect(codex.defaultModel).toBe(CODEX_OAUTH_MODEL);
    expect(codex.contextWindow).toBe(CODEX_OAUTH_CONTEXT_WINDOW);
    expect(codex.authKind).toBe('oauth');
    expect(ollamaPullCommand(presetById('ollama').defaultModel)).toBe('ollama pull llama3.1');
    expect(ollamaPullCommand('')).toBe('ollama pull llama3.1');
    expect(presetsForSurface('gate').map((preset) => preset.id)).toEqual([
      'ollama',
      'lmstudio',
      'openai',
      'anthropic',
    ]);
  });

  it('builds canonical drafts for every preset', () => {
    const draft = defaultDraftForPreset(presetById('ollama'));
    expect(draft).toMatchObject({
      presetId: 'ollama',
      providerKind: 'openai_compatible',
      baseUrl: OLLAMA_BASE_URL,
      model: 'llama3.1',
      authMode: 'api_key',
      allowPrivateNetwork: true,
      apiKey: '',
    });
    const openai = defaultDraftForPreset(presetById('openai'));
    expect(openai.model).toBe('gpt-4o-mini');
    expect(openai.allowPrivateNetwork).toBe(false);
  });
});

describe('provider draft reducer', () => {
  it('resets defaults when switching presets but preserves a same-preset custom edit', () => {
    const initial = defaultDraftForPreset(presetById('openai'));
    expect(initial.label).toBe('OpenAI');

    const edited = providerDraftReducer(initial, {
      type: 'setField',
      field: 'model',
      value: 'gpt-4o-custom',
    });
    expect(edited.model).toBe('gpt-4o-custom');

    const samePreset = providerDraftReducer(edited, { type: 'selectPreset', presetId: 'openai' });
    expect(samePreset).toBe(edited);

    const withKey = providerDraftReducer(edited, {
      type: 'setField',
      field: 'apiKey',
      value: 'sk-test',
    });
    const switched = providerDraftReducer(withKey, { type: 'selectPreset', presetId: 'ollama' });
    expect(switched).toMatchObject({
      presetId: 'ollama',
      providerKind: 'openai_compatible',
      label: 'Ollama',
      baseUrl: OLLAMA_BASE_URL,
      model: 'llama3.1',
      authMode: 'api_key',
      allowPrivateNetwork: true,
      apiKey: 'sk-test',
      oauthSource: null,
    });
  });

  it('updates controlled fields, auth mode, private network and resets with overrides', () => {
    const initial = defaultDraftForPreset(presetById('anthropic'));
    const withBase = providerDraftReducer(initial, {
      type: 'setField',
      field: 'baseUrl',
      value: 'https://proxy.example/v1',
    });
    expect(withBase.baseUrl).toBe('https://proxy.example/v1');
    const oauth = providerDraftReducer(withBase, { type: 'setAuthMode', authMode: 'oauth' });
    expect(oauth.authMode).toBe('oauth');
    const reset = providerDraftReducer(oauth, { type: 'reset', overrides: { label: '' } });
    expect(reset.label).toBe('');
    expect(reset.baseUrl).toBe('https://api.anthropic.com');
    expect(reset.authMode).toBe('api_key');
  });
});

describe('provider draft validation and IPC payload building', () => {
  it('validates labels, keys, OAuth TOS and OAuth connection state', () => {
    const openai = defaultDraftForPreset(presetById('openai'));
    expect(canSubmitProviderDraft(openai)).toBe(true);
    expect(validateProviderDraft({ ...openai, label: ' ' }, { requireLabel: true })).toBe(
      'Provider name is required.',
    );
    expect(
      validateProviderDraft(openai, { requireApiKey: true }),
    ).toBe('API key is required.');
    expect(
      canSubmitProviderDraft(openai, { requireApiKey: true }),
    ).toBe(false);
    const withKey = { ...openai, apiKey: 'sk-test' };
    expect(canSubmitProviderDraft(withKey, { requireApiKey: true })).toBe(true);

    const ollama = defaultDraftForPreset(presetById('ollama'));
    expect(canSubmitProviderDraft(ollama, { requireApiKey: true })).toBe(true);

    const oauthDraft = { ...openai, authMode: 'oauth' as const, apiKey: '' };
    expect(
      validateProviderDraft(oauthDraft, { requireTosForOauth: true, tosAccepted: false }),
    ).toContain('Terms of Service');
    expect(
      validateProviderDraft(oauthDraft, {
        requireTosForOauth: true,
        tosAccepted: true,
        requireOauthConnected: true,
        oauthConnected: false,
      }),
    ).toContain('browser sign-in');
    expect(
      canSubmitProviderDraft(oauthDraft, {
        requireTosForOauth: true,
        tosAccepted: true,
        requireOauthConnected: true,
        oauthConnected: true,
      }),
    ).toBe(true);
  });

  it('builds the aiUpsertProvider payload with parsed context window and overrides', () => {
    const draft = {
      ...defaultDraftForPreset(presetById('openai')),
      label: '  OpenAI Main  ',
      contextWindow: '128000',
    };
    expect(buildUpsertProviderInput(draft)).toEqual({
      id: null,
      kind: 'openai',
      name: 'OpenAI Main',
      baseUrl: 'https://api.openai.com/v1',
      allowPrivateNetwork: false,
      contextWindow: 128000,
      authMode: 'api_key',
    });
    expect(
      buildUpsertProviderInput(draft, {
        id: 'prov-1',
        kind: 'anthropic',
        name: 'Custom Name',
        baseUrl: null,
        allowPrivateNetwork: true,
        contextWindow: null,
        authMode: 'oauth',
      }),
    ).toEqual({
      id: 'prov-1',
      kind: 'anthropic',
      name: 'Custom Name',
      baseUrl: null,
      allowPrivateNetwork: true,
      contextWindow: null,
      authMode: 'oauth',
    });
    expect(
      buildUpsertProviderInput({ ...draft, contextWindow: 'not-a-number' }).contextWindow,
    ).toBeNull();
  });
});

describe('useAiProviderSetup and ProviderSetupPanel', () => {
  it('initializes from a preset and performs the same draft transitions', () => {
    const ipc = new MockIpc();
    const { result } = renderHook(() =>
      useAiProviderSetup({
        ipc,
        initialPresetId: 'openai',
        initialDraft: { label: '' },
        validation: { requireLabel: true, requireModel: false },
      }),
    );
    expect(result.current.draft.label).toBe('');
    expect(result.current.canSubmit).toBe(false);
    act(() => result.current.setField('label', 'My OpenAI'));
    expect(result.current.canSubmit).toBe(true);
    act(() => result.current.selectPreset('ollama'));
    expect(result.current.draft.model).toBe('llama3.1');
    expect(result.current.draft.baseUrl).toBe(OLLAMA_BASE_URL);
  });

  it('renders shared preset cards, model datalist, password key input and pull hint', async () => {
    const user = userEvent.setup();
    let lastAction: ProviderDraftAction | null = null;
    const dispatch = (action: ProviderDraftAction) => {
      lastAction = action;
    };
    const draft = defaultDraftForPreset(presetById('ollama'));
    render(
      <ProviderSetupPanel
        draft={draft}
        dispatch={dispatch}
        idPrefix="test"
        presets={presetsForSurface('onboarding')}
        showModelField
        showBaseUrlField
        showApiKeyField
      />,
    );
    expect(screen.getByRole('button', { name: /Ollama \(local, free\)/ })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByText('ollama pull llama3.1')).toBeInTheDocument();
    expect((screen.getByLabelText('Model') as HTMLInputElement).value).toBe('llama3.1');
    expect(document.querySelector('datalist option[value="llama3.1"]')).not.toBeNull();
    const keyInput = screen.getByLabelText('API key') as HTMLInputElement;
    expect(keyInput.type).toBe('password');
    await user.type(keyInput, 'x');
    expect(lastAction).toEqual({ type: 'setField', field: 'apiKey', value: 'x' });

    await user.click(screen.getByRole('button', { name: /^OpenAI / }));
    expect(lastAction).toEqual({ type: 'selectPreset', presetId: 'openai' });
  });
});
