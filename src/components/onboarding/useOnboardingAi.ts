import { useState } from 'react';
import type { IpcBridge } from '../../lib/ipc';
import { queryStoreFor } from '../../lib/queryStore';
import {
  AI_PRESETS, CODEX_OAUTH_BASE_URL, CODEX_OAUTH_CONTEXT_WINDOW, CODEX_OAUTH_MODEL,
  LOCAL_PLACEHOLDER_KEY, getPresetById, type AiPreset,
} from '../../lib/aiProviders';
import { useAiProviderSetup } from '../../hooks/useAiProviderSetup';

export interface OnboardingAiOptions {
  ipc: IpcBridge;
  onActivated: () => void;
}

export function useOnboardingAi({ ipc, onActivated }: OnboardingAiOptions) {
  const [providerId, setProviderId] = useState<string | null>(null);
  const [providerLabel, setProviderLabel] = useState<string | null>(null);
  const [aiEnabled, setAiEnabled] = useState(false);
  const [tosAccepted, setTosAccepted] = useState(false);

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
  const { draft, dispatch, busy, error, probe, setError, setProbe, setField, runAction } = setup;
  const preset = getPresetById(draft.presetId) ?? AI_PRESETS[0];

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
      onActivated();
    });
  }

  async function handleBrowserSignIn() {
    await runAction(async () => {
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
          src === 'codex_cli' ? CODEX_OAUTH_CONTEXT_WINDOW : preset.contextWindow,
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
    });
  }

  async function handleImportLogin() {
    await runAction(async () => {
      if (!tosAccepted) {
        throw new Error('Please acknowledge the subscription Terms of Service disclaimer before importing a subscription login.');
      }
      const id = await createAiProvider();
      const src = preset.providerKind === 'anthropic' ? 'claude_code' : 'codex_cli';
      await ipc.aiImportLocalSubscription(src, id);
      dispatch({ type: 'setOauthSource', source: src });
      setProviderId(id);
      setProviderLabel(`${preset.label} · subscription token imported`);
    });
  }

  return {
    draft, dispatch, busy, error, probe, runAction, canSubmit: setup.canSubmit,
    preset, providerLabel, aiEnabled, tosAccepted, setTosAccepted, setAiEnabled,
    handlePresetSelected, handleCreateProvider, handleProbe, handleStep4Next,
    handleBrowserSignIn, handleImportLogin,
  };
}

export type OnboardingAiController = ReturnType<typeof useOnboardingAi>;
