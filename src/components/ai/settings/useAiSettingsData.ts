import { useCallback, useEffect, useState, type FormEvent } from 'react';
import type { IpcBridge } from '../../../lib/ipc';
import { formatIpcError } from '../../../lib/ipc';
import type {
  Account,
  AiProviderView,
  AiRoutingView,
  AiSettings,
  AiUsageSummary,
  EgressPreviewResult,
  ModelPrice,
} from '../../../types';
import {
  buildUpsertProviderInput,
  useAiProviderSetup,
  validateProviderDraft,
} from '../../../hooks/useAiProviderSetup';
import { microsToUsd, usdToMicros } from '../aiFormat';
import { useOptionalWorkspace, useResolvedIpc } from '../../../lib/workspace';

/** Load/mutation state for the AI settings page (settings, providers, routing, usage, prices, egress preview). */
export function useAiSettingsData({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  accounts,
}: {
  ipc?: IpcBridge;
  budgetId?: string | null;
  accounts?: Account[];
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? null;
  const [settings, setSettings] = useState<AiSettings | null>(null);
  const [providers, setProviders] = useState<AiProviderView[]>([]);
  const [routing, setRouting] = useState<AiRoutingView | null>(null);
  const [usage, setUsage] = useState<AiUsageSummary | null>(null);
  const [prices, setPrices] = useState<ModelPrice[]>([]);
  const [loadedAccounts, setLoadedAccounts] = useState<Account[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  const [capInput, setCapInput] = useState('');
  const [editingProviderId, setEditingProviderId] = useState<string | null>(null);
  const providerForm = useAiProviderSetup({
    ipc,
    initialPresetId: 'openai',
    initialDraft: { label: '' },
    validation: { requireLabel: true, requireModel: false },
  });

  const [defaultProviderId, setDefaultProviderId] = useState('');
  const [defaultModel, setDefaultModel] = useState('');
  const [scopeProviderId, setScopeProviderId] = useState('');
  const [preview, setPreview] = useState<EgressPreviewResult | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);

  const effectiveAccounts = accounts ?? loadedAccounts;

  const refreshUsage = useCallback(async () => {
    try {
      const u = await ipc.aiUsageSummary();
      setUsage(u);
    } catch {
      // usage summary failure is non-fatal to other sections
    }
  }, [ipc]);

  const refresh = useCallback(async () => {
    try {
      const [s, p, r, pr] = await Promise.all([
        ipc.aiGetSettings(),
        ipc.aiListProviders(),
        ipc.aiGetRouting(),
        ipc.aiListModelPrices(),
      ]);
      setSettings(s);
      setProviders(p);
      setRouting(r);
      setPrices(pr);
      setCapInput(s.monthlyCostCapMicros === null ? '' : String(microsToUsd(s.monthlyCostCapMicros)));
      setDefaultProviderId(r.defaultProviderId ?? '');
      setDefaultModel(r.defaultModel ?? '');
      setError(null);
      await refreshUsage();
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc, refreshUsage]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (accounts !== undefined || !budgetId) return;
    let cancelled = false;
    ipc
      .listAccounts(budgetId)
      .then((list) => {
        if (!cancelled) setLoadedAccounts(list);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [ipc, budgetId, accounts]);

  useEffect(() => {
    if (providers.length === 0) {
      setScopeProviderId('');
    } else if (!providers.some((p) => p.id === scopeProviderId)) {
      setScopeProviderId(providers[0].id);
    }
  }, [providers, scopeProviderId]);

  async function patchSettings(patch: Parameters<IpcBridge['aiUpdateSettings']>[0]) {
    try {
      const next = await ipc.aiUpdateSettings(patch);
      setSettings(next);
      if (patch.monthlyCostCapMicros !== undefined) {
        setCapInput(next.monthlyCostCapMicros === null ? '' : String(microsToUsd(next.monthlyCostCapMicros)));
      }
      await refreshUsage();
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function saveCostCap(e: FormEvent) {
    e.preventDefault();
    const trimmed = capInput.trim();
    if (!trimmed) {
      await patchSettings({ monthlyCostCapMicros: null });
      setStatus('Monthly cost cap cleared (no cap).');
      return;
    }
    const num = Number(trimmed.replace(/[$,\s]/g, ''));
    if (!Number.isFinite(num) || num < 0) {
      setError('Monthly cost cap must be a non-negative dollar amount (or empty for no cap).');
      return;
    }
    await patchSettings({ monthlyCostCapMicros: usdToMicros(num) });
    setStatus('Monthly cost cap saved.');
  }

  function resetProviderForm() {
    setEditingProviderId(null);
    providerForm.resetDraft(providerForm.draft.presetId, { label: '' });
    providerForm.setError(null);
  }

  async function submitProvider(e: FormEvent) {
    e.preventDefault();
    const validationError = validateProviderDraft(providerForm.draft, {
      requireLabel: true,
      requireModel: false,
    });
    if (validationError) {
      providerForm.setError(validationError);
      return;
    }
    providerForm.setError(null);
    const ctx = Number(providerForm.draft.contextWindow);
    const payload = buildUpsertProviderInput(providerForm.draft, {
      id: editingProviderId,
      name: providerForm.draft.label.trim(),
      baseUrl: providerForm.draft.baseUrl.trim() || null,
      allowPrivateNetwork: providerForm.draft.allowPrivateNetwork,
      contextWindow: Number.isFinite(ctx) && ctx > 0 ? Math.round(ctx) : null,
      authMode: providerForm.draft.authMode,
    });
    await providerForm.runAction(async () => {
      await ipc.aiUpsertProvider(payload);
      setEditingProviderId(null);
      providerForm.resetDraft(providerForm.draft.presetId, { label: '' });
      await refresh();
      setStatus('Provider saved.');
    });
  }

  async function deleteProvider(id: string) {
    try {
      await ipc.aiDeleteProvider(id);
      if (editingProviderId === id) resetProviderForm();
      await refresh();
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  function editProvider(prov: AiProviderView) {
    setEditingProviderId(prov.id);
    providerForm.hydrateProvider(prov);
    providerForm.setError(null);
  }

  async function saveDefaultRoute(e: FormEvent) {
    e.preventDefault();
    try {
      await ipc.aiUpdateSettings({
        defaultProviderId: defaultProviderId || null,
        defaultModel: defaultModel.trim() || null,
      });
      await refresh();
      setStatus('Default route saved.');
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function openEgressPreview() {
    if (!scopeProviderId) return;
    setPreviewLoading(true);
    setError(null);
    try {
      const route = routing?.routes.find((r) => r.task === 'categorize');
      const p = await ipc.aiPreviewEgress({
        providerId: scopeProviderId,
        model: route?.model ?? (defaultModel.trim() || null),
        budgetId: budgetId || null,
        limit: 5,
      });
      setPreview(p);
    } catch (err) {
      setError(formatIpcError(err));
    } finally {
      setPreviewLoading(false);
    }
  }

  async function saveRouting(task: string, providerId: string | null, model: string | null) {
    try {
      const next = await ipc.aiSetRouting(task, providerId, model);
      setRouting(next);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function saveModelPrice(providerId: string, model: string, inputMicros: number, outputMicros: number) {
    await ipc.aiSetModelPrice(providerId, model, inputMicros, outputMicros);
    setPrices(await ipc.aiListModelPrices());
  }

  return {
    ipc,
    settings,
    providers,
    routing,
    usage,
    prices,
    effectiveAccounts,
    error,
    status,
    capInput,
    setCapInput,
    editingProviderId,
    providerForm,
    defaultProviderId,
    setDefaultProviderId,
    defaultModel,
    setDefaultModel,
    scopeProviderId,
    setScopeProviderId,
    preview,
    setPreview,
    previewLoading,
    refresh,
    refreshUsage,
    patchSettings,
    saveCostCap,
    resetProviderForm,
    submitProvider,
    deleteProvider,
    editProvider,
    saveDefaultRoute,
    openEgressPreview,
    saveRouting,
    saveModelPrice,
  };
}
