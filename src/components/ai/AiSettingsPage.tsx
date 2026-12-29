import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { Pencil, PlugZap, Plus, ShieldCheck, Trash2 } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import { queryStoreFor } from '../../lib/queryStore';
import type {
  Account,
  AiProviderKind,
  AiProviderView,
  AiAuthMode,
  AiRoutingView,
  AiSettings,
  AiUsageSummary,
  EgressPreviewResult,
  ModelPrice,
  PrivacyScopeView,
  ProbeResult,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { SubscriptionTosNotice } from './SubscriptionTosNotice';
import {
  ROUTING_TASKS,
  ROUTING_TASK_LABELS,
  formatUsdMicros,
  microsToUsd,
  usdToMicros,
} from './aiFormat';
import { EgressPreviewModal } from './EgressPreviewModal';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

const DEFAULT_BASE_URLS: Record<AiProviderKind, string> = {
  openai: 'https://api.openai.com/v1',
  anthropic: 'https://api.anthropic.com',
  openai_compatible: 'http://127.0.0.1:11434/v1',
};

export function AiSettingsPage({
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
  const [formKind, setFormKind] = useState<AiProviderKind>('openai');
  const [formName, setFormName] = useState('');
  const [formBaseUrl, setFormBaseUrl] = useState(DEFAULT_BASE_URLS.openai);
  const [formContextWindow, setFormContextWindow] = useState('32768');
  const [formAllowPrivate, setFormAllowPrivate] = useState(false);
  const [formAuthMode, setFormAuthMode] = useState<AiAuthMode>('api_key');
  const [providerFormError, setProviderFormError] = useState<string | null>(null);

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

  function resetProviderForm(kind: AiProviderKind = 'openai') {
    setEditingProviderId(null);
    setFormKind(kind);
    setFormName('');
    setFormBaseUrl(DEFAULT_BASE_URLS[kind]);
    setFormContextWindow('32768');
    setFormAllowPrivate(false);
    setFormAuthMode('api_key');
    setProviderFormError(null);
  }

  async function submitProvider(e: FormEvent) {
    e.preventDefault();
    setProviderFormError(null);
    const ctx = Number(formContextWindow);
    try {
      await ipc.aiUpsertProvider({
        id: editingProviderId,
        kind: formKind,
        name: formName.trim(),
        baseUrl: formBaseUrl.trim() || null,
        allowPrivateNetwork: formAllowPrivate,
        contextWindow: Number.isFinite(ctx) && ctx > 0 ? Math.round(ctx) : null,
        authMode: formAuthMode,
      });
      resetProviderForm(formKind);
      await refresh();
      setStatus('Provider saved.');
    } catch (err) {
      setProviderFormError(formatIpcError(err));
    }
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

  const monthSpend = usage?.monthSpendMicros ?? 0;
  const capMicros = settings?.monthlyCostCapMicros ?? null;
  const spendPct =
    capMicros && capMicros > 0 ? Math.min(100, (monthSpend / capMicros) * 100) : 0;

  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">AI Settings</h1>
          <p className="text-sm text-slate-500 dark:text-slate-400">
            Bring-your-own-key providers. Keys are stored by the Rust core and never displayed or sent back to the UI.
          </p>
        </div>
        <Button size="sm" variant="secondary" onClick={() => void refresh()}>
          Refresh
        </Button>
      </div>

      {error && (
        <div
          role="alert"
          className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
        >
          {error}
        </div>
      )}
      {status && (
        <div className="rounded-lg bg-emerald-50 px-3 py-2 text-sm text-emerald-700 dark:bg-emerald-950 dark:text-emerald-300">
          {status}
        </div>
      )}

      <Card>
        <CardHeader
          title="Core AI and budget cap"
          description="AI is a required, always-on core feature. Verify & activate a provider below to unlock your budget workspace."
        />
        <CardContent className="space-y-4">
          <div className="flex flex-wrap items-center gap-3 rounded-xl border border-accent-200 bg-accent-50/60 p-3 dark:border-accent-900 dark:bg-accent-950/30">
            <Badge variant="success">AI always on</Badge>
            <Badge variant="accent">Categorization active</Badge>
            <span className="text-xs text-slate-600 dark:text-slate-300">
              A working API key or subscription token is required. Turning AI off is disabled by design.
            </span>
          </div>
          <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
            <input
              type="checkbox"
              checked={settings?.localOnlyMode ?? false}
              onChange={(e) => void patchSettings({ localOnlyMode: e.target.checked })}
              className="h-4 w-4 accent-accent-700"
            />
            Local-only mode (restrict AI calls to local endpoints only)
          </label>

          <form onSubmit={(e) => void saveCostCap(e)} className="flex flex-wrap items-end gap-3">
            <div>
              <label
                htmlFor="monthly-cost-cap-usd"
                className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300"
              >
                Monthly cost cap (USD)
              </label>
              <Input
                id="monthly-cost-cap-usd"
                value={capInput}
                onChange={(e) => setCapInput(e.target.value)}
                placeholder="Empty = no cap"
                className="w-48"
                inputMode="decimal"
              />
            </div>
            <Button type="submit" size="sm" variant="secondary">
              Save cost cap
            </Button>
          </form>

          <div>
            <div className="mb-1 flex justify-between text-xs text-slate-600 dark:text-slate-300">
              <span>Month non-local spend</span>
              <span>
                {formatUsdMicros(monthSpend)}
                {capMicros !== null ? ` of ${formatUsdMicros(capMicros)} cap` : ' (no cap)'}
              </span>
            </div>
            <div
              role="progressbar"
              aria-label="Monthly AI spend"
              aria-valuenow={Math.round(spendPct)}
              aria-valuemin={0}
              aria-valuemax={100}
              className="h-2.5 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800"
            >
              <div
                className={`h-full ${spendPct >= 90 ? 'bg-red-500' : 'bg-accent-600'}`}
                style={{ width: `${capMicros !== null ? spendPct : Math.min(100, spendPct)}%` }}
              />
            </div>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Providers"
          description="Configure OpenAI, Anthropic, or OpenAI-compatible local servers (e.g. Ollama)."
        />
        <CardContent className="space-y-6">
          <form onSubmit={(e) => void submitProvider(e)} className="space-y-3 rounded-lg border border-slate-200 p-4 dark:border-slate-800">
            <h3 className="text-sm font-semibold text-slate-800 dark:text-slate-100">
              {editingProviderId ? 'Edit provider' : 'Add provider'}
            </h3>
            {providerFormError && (
              <p role="alert" className="text-sm text-red-600 dark:text-red-400">
                {providerFormError}
              </p>
            )}
            <div className="grid gap-3 sm:grid-cols-2">
              <div>
                <label htmlFor="provider-kind" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Provider kind
                </label>
                <Select
                  id="provider-kind"
                  value={formKind}
                  onChange={(e) => {
                    const kind = e.target.value as AiProviderKind;
                    setFormKind(kind);
                    if (!editingProviderId) setFormBaseUrl(DEFAULT_BASE_URLS[kind]);
                  }}
                  className="w-full"
                >
                  <option value="openai">OpenAI</option>
                  <option value="anthropic">Anthropic</option>
                  <option value="openai_compatible">OpenAI-compatible (local/custom)</option>
                </Select>
              </div>
              <div>
                <label htmlFor="provider-name" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Provider name
                </label>
                <Input
                  id="provider-name"
                  value={formName}
                  onChange={(e) => setFormName(e.target.value)}
                  placeholder="e.g. OpenAI main or Local Ollama"
                />
              </div>
              <div>
                <label htmlFor="provider-base-url" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Base URL
                </label>
                <Input
                  id="provider-base-url"
                  value={formBaseUrl}
                  onChange={(e) => setFormBaseUrl(e.target.value)}
                  placeholder={DEFAULT_BASE_URLS[formKind]}
                />
              </div>
              <div>
                <label htmlFor="provider-context-window" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Context window (tokens)
                </label>
                <Input
                  id="provider-context-window"
                  value={formContextWindow}
                  onChange={(e) => setFormContextWindow(e.target.value)}
                  inputMode="numeric"
                />
              </div>
              <div className="sm:col-span-2">
                <label htmlFor="provider-auth-mode" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Credential type
                </label>
                <Select
                  id="provider-auth-mode"
                  value={formAuthMode}
                  onChange={(e) => setFormAuthMode(e.target.value as AiAuthMode)}
                  className="w-full"
                >
                  <option value="api_key">API key (pay per token)</option>
                  <option value="oauth">Subscription OAuth token (Claude Pro/Max, ChatGPT Plus, etc.)</option>
                </Select>
              </div>
            </div>
            <label className="flex items-center gap-2 text-xs text-slate-600 dark:text-slate-300">
              <input
                type="checkbox"
                checked={formAllowPrivate}
                onChange={(e) => setFormAllowPrivate(e.target.checked)}
              />
              Allow private network (LAN endpoints)
            </label>
            <div className="flex gap-2">
              <Button type="submit" size="sm">
                <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                {editingProviderId ? 'Save provider' : 'Add provider'}
              </Button>
              {editingProviderId && (
                <Button type="button" size="sm" variant="ghost" onClick={() => resetProviderForm()}>
                  Cancel edit
                </Button>
              )}
            </div>
          </form>

          {providers.length === 0 && (
            <p className="text-sm text-slate-500 dark:text-slate-400">No providers configured yet.</p>
          )}
          <div className="space-y-4">
            {providers.map((p) => (
              <ProviderCard
                key={p.id}
                ipc={ipc}
                provider={p}
                onEdit={(prov) => {
                  setEditingProviderId(prov.id);
                  setFormKind(prov.kind);
                  setFormName(prov.name);
                  setFormBaseUrl(prov.baseUrl);
                  setFormContextWindow(String(prov.contextWindow));
                  setFormAllowPrivate(prov.allowPrivateNetwork);
                  setFormAuthMode(prov.authMode ?? 'api_key');
                  setProviderFormError(null);
                }}
                onDelete={(id) => void deleteProvider(id)}
                onChanged={async () => {
                  await refresh();
                }}
              />
            ))}
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Model routing"
          description="Default provider/model with optional per-task overrides."
        />
        <CardContent className="space-y-4">
          <form onSubmit={(e) => void saveDefaultRoute(e)} className="flex flex-wrap items-end gap-3">
            <div>
              <label htmlFor="default-provider" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                Default provider
              </label>
              <Select
                id="default-provider"
                value={defaultProviderId}
                onChange={(e) => setDefaultProviderId(e.target.value)}
                className="w-56"
              >
                <option value="">None</option>
                {providers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </Select>
            </div>
            <div>
              <label htmlFor="default-model" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                Default model
              </label>
              <Input
                id="default-model"
                value={defaultModel}
                onChange={(e) => setDefaultModel(e.target.value)}
                placeholder="e.g. gpt-4o-mini"
                className="w-56"
              />
            </div>
            <Button type="submit" size="sm">
              Save default route
            </Button>
          </form>

          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="text-xs uppercase text-slate-500 dark:text-slate-400">
                <tr>
                  <th className="py-2 pr-3">Task</th>
                  <th className="py-2 pr-3">Source</th>
                  <th className="py-2 pr-3">Override provider</th>
                  <th className="py-2 pr-3">Override model</th>
                  <th className="py-2">Action</th>
                </tr>
              </thead>
              <tbody>
                {ROUTING_TASKS.map((task) => (
                  <RoutingRow
                    key={task}
                    task={task}
                    providers={providers}
                    entry={routing?.routes.find((r) => r.task === task)}
                    defaultModel={defaultModel}
                    onSave={async (providerId, model) => {
                      try {
                        const next = await ipc.aiSetRouting(task, providerId || null, model || null);
                        setRouting(next);
                        setError(null);
                      } catch (err) {
                        setError(formatIpcError(err));
                      }
                    }}
                  />
                ))}
              </tbody>
            </table>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Privacy scopes & data egress"
          description="Control which accounts and fields are shared with each provider, and inspect exact payloads."
          action={
            <Button
              size="sm"
              variant="secondary"
              disabled={!scopeProviderId || previewLoading}
              onClick={() => void openEgressPreview()}
            >
              <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
              {previewLoading ? 'Building preview…' : 'Data Egress Preview'}
            </Button>
          }
        />
        <CardContent className="space-y-4">
          {providers.length === 0 ? (
            <p className="text-sm text-slate-500 dark:text-slate-400">
              Add a provider first to configure privacy scopes and preview egress.
            </p>
          ) : (
            <>
              <div>
                <label htmlFor="privacy-provider" className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  Privacy provider
                </label>
                <Select
                  id="privacy-provider"
                  value={scopeProviderId}
                  onChange={(e) => setScopeProviderId(e.target.value)}
                  className="w-64"
                >
                  {providers.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </Select>
              </div>
              {scopeProviderId && (
                <PrivacyScopePanel
                  key={scopeProviderId}
                  ipc={ipc}
                  providerId={scopeProviderId}
                  accounts={effectiveAccounts}
                />
              )}
            </>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Model pricing"
          description="Price in USD per 1M tokens (used for cost-cap and estimate calculations)."
        />
        <CardContent>
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="text-xs uppercase text-slate-500 dark:text-slate-400">
                <tr>
                  <th className="py-2 pr-3">Provider kind</th>
                  <th className="py-2 pr-3">Model</th>
                  <th className="py-2 pr-3">Input $ / 1M tokens</th>
                  <th className="py-2 pr-3">Output $ / 1M tokens</th>
                  <th className="py-2">Action</th>
                </tr>
              </thead>
              <tbody>
                {prices.map((p) => (
                  <PriceRow
                    key={`${p.providerId}|${p.model}`}
                    price={p}
                    onSave={async (iMicros, oMicros) => {
                      await ipc.aiSetModelPrice(p.providerId, p.model, iMicros, oMicros);
                      setPrices(await ipc.aiListModelPrices());
                    }}
                  />
                ))}
              </tbody>
            </table>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Recent AI usage"
          description="Last 50 recorded AI calls (local and cloud)."
          action={
            <Button size="sm" variant="ghost" onClick={() => void refreshUsage()}>
              Refresh usage
            </Button>
          }
        />
        <CardContent>
          {usage && usage.recent.length > 0 ? (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-xs">
                <thead className="uppercase text-slate-500 dark:text-slate-400">
                  <tr>
                    <th className="py-2 pr-3">Model</th>
                    <th className="py-2 pr-3">Task</th>
                    <th className="py-2 pr-3">Tokens (in / out)</th>
                    <th className="py-2 pr-3">Cost</th>
                    <th className="py-2 pr-3">Duration</th>
                    <th className="py-2 pr-3">Status</th>
                    <th className="py-2 pr-3">Origin</th>
                    <th className="py-2">Created</th>
                  </tr>
                </thead>
                <tbody>
                  {usage.recent.slice(0, 50).map((u) => (
                    <tr key={u.id} className="border-t border-slate-100 dark:border-slate-800">
                      <td className="py-2 pr-3 font-medium">{u.model}</td>
                      <td className="py-2 pr-3">{u.task}</td>
                      <td className="py-2 pr-3">
                        {u.promptTokens} / {u.completionTokens}
                      </td>
                      <td className="py-2 pr-3">{formatUsdMicros(u.estimatedCostMicros)}</td>
                      <td className="py-2 pr-3">{u.durationMs} ms</td>
                      <td className="py-2 pr-3">{u.status}</td>
                      <td className="py-2 pr-3">{u.isLocal ? 'Local' : 'Cloud'}</td>
                      <td className="py-2">{u.createdAt.slice(0, 19).replace('T', ' ')}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <p className="text-sm text-slate-500 dark:text-slate-400">No AI usage recorded yet.</p>
          )}
        </CardContent>
      </Card>

      {preview && <EgressPreviewModal preview={preview} onClose={() => setPreview(null)} />}
    </div>
  );
}

function ProviderCard({
  ipc,
  provider,
  onEdit,
  onDelete,
  onChanged,
}: {
  ipc: IpcBridge;
  provider: AiProviderView;
  onEdit: (p: AiProviderView) => void;
  onDelete: (id: string) => void;
  onChanged: () => Promise<void>;
}) {
  const capabilityModels = Array.isArray(provider.capabilities?.modelsFound)
    ? (provider.capabilities?.modelsFound as string[])
    : [];
  const [models, setModels] = useState<string[]>(capabilityModels);
  const [model, setModel] = useState(
    (typeof provider.capabilities?.probeModel === 'string' ? provider.capabilities.probeModel : '') ||
      capabilityModels[0] ||
      '',
  );
  const [probe, setProbe] = useState<ProbeResult | null>(null);
  const [probing, setProbing] = useState(false);
  const [keyDraft, setKeyDraft] = useState('');
  const [keyBusy, setKeyBusy] = useState(false);
  const [cardError, setCardError] = useState<string | null>(null);
  const [tosAccepted, setTosAccepted] = useState(false);

  async function runProbe() {
    setProbing(true);
    setCardError(null);
    try {
      const res = await ipc.aiProbeProvider(provider.id, model.trim() || null);
      setProbe(res);
      setModels((prev) => Array.from(new Set([...res.modelsFound, ...prev])));
      if (!model && res.modelsFound[0]) setModel(res.modelsFound[0]);
      await onChanged();
    } catch (err) {
      setCardError(formatIpcError(err));
    } finally {
      setProbing(false);
    }
  }

  async function saveKey() {
    if (!keyDraft.trim()) {
      setCardError('Enter an API key before saving.');
      return;
    }
    setKeyBusy(true);
    setCardError(null);
    try {
      await ipc.aiSaveApiKey(provider.id, keyDraft.trim());
      setKeyDraft('');
      await onChanged();
    } catch (err) {
      setCardError(formatIpcError(err));
    } finally {
      setKeyBusy(false);
    }
  }

  async function activate() {
    if (provider.authMode === 'oauth' && !tosAccepted) {
      setCardError('Please acknowledge the subscription Terms of Service disclaimer before activating a subscription.');
      return;
    }
    setKeyBusy(true);
    setCardError(null);
    try {
      if (keyDraft.trim()) {
        await ipc.aiSaveApiKey(provider.id, keyDraft.trim());
        setKeyDraft('');
      }
      const r = await ipc.aiActivateProvider({ providerId: provider.id, model: model.trim() || null });
      await onChanged();
      queryStoreFor(ipc).invalidate('ai');
      setProbe({
        reachable: r.ready,
        modelsFound: model.trim() ? [model.trim()] : [],
        supportsStructuredOutput: r.ready,
        supportsTools: r.ready,
        supportsVision: false,
        latencyMs: 0,
        detail: r.ready ? `Activated and verified (model ${r.model ?? model}).` : r.reason,
      });
      if (!r.ready) setCardError(r.reason);
    } catch (err) {
      setCardError(formatIpcError(err));
    } finally {
      setKeyBusy(false);
    }
  }

  async function browserSignIn(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setCardError('Please acknowledge the subscription Terms of Service disclaimer before signing in with a subscription.');
      return;
    }
    setKeyBusy(true);
    setCardError(null);
    try {
      const status = await ipc.aiBrowserOauthLogin(source, provider.id);
      if (source === 'codex_cli') setModel('gpt-6-luna');
      await onChanged();
      setProbe({
        reachable: true,
        modelsFound: [],
        supportsStructuredOutput: true,
        supportsTools: true,
        supportsVision: false,
        latencyMs: 0,
        detail: `Signed in to ${source === 'claude_code' ? 'Claude' : 'ChatGPT'} via browser (••••${status.keyLast4 ?? ''}). Tokens are stored in your OS secret store with auto-refresh linked. Click "Verify & activate AI" to verify and activate.`,
      });
    } catch (err) {
      setCardError(formatIpcError(err));
    } finally {
      setKeyBusy(false);
    }
  }

  async function importSubscription(source: 'claude_code' | 'codex_cli') {
    if (!tosAccepted) {
      setCardError('Please acknowledge the subscription Terms of Service disclaimer before importing a subscription login.');
      return;
    }
    setKeyBusy(true);
    setCardError(null);
    try {
      const status = await ipc.aiImportLocalSubscription(source, provider.id);
      if (source === 'codex_cli') setModel('gpt-6-luna');
      await onChanged();
      setProbe(null);
      setCardError(null);
      setProbe({
        reachable: true,
        modelsFound: [],
        supportsStructuredOutput: true,
        supportsTools: true,
        supportsVision: false,
        latencyMs: 0,
        detail: `Imported ${source === 'claude_code' ? 'Claude Code' : 'Codex'} subscription login (••••${status.keyLast4 ?? ''}). Auto-refresh ${source === 'claude_code' ? 'is linked to keep this token fresh' : 'links refresh tokens when present'}. Acknowledge the Terms of Service above and click "Verify & activate AI" to use it.`,
      });
    } catch (err) {
      setCardError(formatIpcError(err));
    } finally {
      setKeyBusy(false);
    }
  }

  async function clearKey() {
    setKeyBusy(true);
    setCardError(null);
    try {
      await ipc.aiClearApiKey(provider.id);
      setKeyDraft('');
      await onChanged();
    } catch (err) {
      setCardError(formatIpcError(err));
    } finally {
      setKeyBusy(false);
    }
  }

  return (
    <div
      data-testid={`provider-card-${provider.id}`}
      className="space-y-3 rounded-lg border border-slate-200 p-4 dark:border-slate-700"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-semibold text-slate-900 dark:text-slate-100">{provider.name}</span>
            <Badge variant="neutral">{provider.kind}</Badge>
            <Badge variant="neutral">{provider.authMode === 'oauth' ? 'Subscription OAuth' : 'API key'}</Badge>
            {provider.authMode === 'oauth' && provider.hasRefreshToken && (
              <Badge variant="accent">
                Auto-refresh on{provider.oauthExpiresAt ? ` (renews before expiry)` : ''}
              </Badge>
            )}
            {provider.autoRefreshError && (
              <Badge variant="warning">Session expired — re-import login</Badge>
            )}
            {provider.hasKey ? (
              <Badge variant="success">Key saved · last4: {provider.keyLast4 ?? '••••'}</Badge>
            ) : (
              <Badge variant="warning">Credential required</Badge>
            )}
          </div>
          <p className="text-xs text-slate-500 dark:text-slate-400">
            {provider.baseUrl} · context {provider.contextWindow.toLocaleString()}
            {provider.allowPrivateNetwork ? ' · private network allowed' : ''}
          </p>
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="secondary" onClick={() => onEdit(provider)}>
            <Pencil className="h-3.5 w-3.5" aria-hidden="true" /> Edit
          </Button>
          <Button size="sm" variant="ghost" onClick={() => onDelete(provider.id)}>
            <Trash2 className="h-3.5 w-3.5" aria-hidden="true" /> Delete
          </Button>
        </div>
      </div>

      {cardError && (
        <p role="alert" className="text-xs text-red-600 dark:text-red-400">
          {cardError}
        </p>
      )}

      <div className="grid gap-3 sm:grid-cols-2">
        <div className="space-y-2">
          <label
            htmlFor={`probe-model-${provider.id}`}
            className="block text-xs font-medium text-slate-600 dark:text-slate-300"
          >
            Model name
          </label>
          {models.length > 0 && (
            <Select
              aria-label={`Model dropdown for ${provider.name}`}
              value={models.includes(model) ? model : ''}
              onChange={(e) => {
                if (e.target.value) setModel(e.target.value);
              }}
              className="mb-2 w-full"
            >
              {!models.includes(model) && <option value="">Select a model…</option>}
              {models.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </Select>
          )}
          <Input
            id={`probe-model-${provider.id}`}
            value={model}
            onChange={(e) => setModel(e.target.value)}
            placeholder="Model name (probe to discover)"
          />
          <div>
            <div className="flex flex-wrap gap-2">
              <Button size="sm" variant="secondary" disabled={probing} onClick={() => void runProbe()}>
                <PlugZap className="h-3.5 w-3.5" aria-hidden="true" />
                {probing ? 'Testing…' : 'Test Connection'}
              </Button>
              <Button
                size="sm"
                disabled={keyBusy || (provider.authMode === 'oauth' && !tosAccepted)}
                data-testid={`activate-${provider.id}`}
                onClick={() => void activate()}
              >
                <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
                Verify &amp; activate AI
              </Button>
            </div>
          </div>

          {probe && (
            <div className="space-y-1.5 rounded-lg bg-slate-50 p-3 text-xs dark:bg-slate-800/50">
              <div className="flex flex-wrap gap-1.5">
                {probe.reachable ? (
                  <Badge variant="success">Reachable</Badge>
                ) : (
                  <span className="inline-flex items-center rounded-full bg-red-100 px-2.5 py-0.5 text-xs font-medium text-red-800 dark:bg-red-950 dark:text-red-300">
                    Unreachable
                  </span>
                )}
                <Badge variant={probe.supportsStructuredOutput ? 'success' : 'neutral'}>
                  Structured output: {probe.supportsStructuredOutput ? 'yes' : 'no'}
                </Badge>
                <Badge variant={probe.supportsTools ? 'success' : 'neutral'}>
                  Tools: {probe.supportsTools ? 'yes' : 'no'}
                </Badge>
                <Badge variant="neutral">{probe.latencyMs} ms</Badge>
              </div>
              <p className="text-slate-600 dark:text-slate-300">{probe.detail}</p>
            </div>
          )}
        </div>

        <div className="space-y-2">
          <label
            htmlFor={`api-key-${provider.id}`}
            className="block text-xs font-medium text-slate-600 dark:text-slate-300"
          >
            {provider.authMode === 'oauth' ? 'Subscription OAuth token for' : 'API key for'} {provider.name}
          </label>
          <Input
            id={`api-key-${provider.id}`}
            type="password"
            autoComplete="off"
            value={keyDraft}
            onChange={(e) => setKeyDraft(e.target.value)}
            placeholder={provider.hasKey ? 'Enter new key to replace stored key' : 'Paste API key'}
          />
          <div className="flex gap-2">
            <Button size="sm" disabled={keyBusy || !keyDraft.trim()} onClick={() => void saveKey()}>
              Save API key
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={keyBusy || !provider.hasKey}
              onClick={() => void clearKey()}
            >
              Clear API key
            </Button>
          </div>
          <SubscriptionTosNotice
            checkboxId={`card-tos-${provider.id}`}
            acknowledged={tosAccepted}
            onAcknowledgedChange={setTosAccepted}
            compact
          />
          <div className="flex flex-wrap items-center gap-1.5 pt-1">
            {provider.kind === 'anthropic' && (
              <Button size="sm" variant="secondary" disabled={keyBusy || !tosAccepted} onClick={() => void browserSignIn('claude_code')}>
                Sign in with Claude (browser)
              </Button>
            )}
            {provider.kind === 'openai' && (
              <Button size="sm" variant="secondary" disabled={keyBusy || !tosAccepted} onClick={() => void browserSignIn('codex_cli')}>
                Sign in with ChatGPT (browser)
              </Button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button size="sm" variant="ghost" disabled={keyBusy || !tosAccepted} onClick={() => void importSubscription('claude_code')}>
              Import Claude Code login
            </Button>
            <Button size="sm" variant="ghost" disabled={keyBusy || !tosAccepted} onClick={() => void importSubscription('codex_cli')}>
              Import Codex login
            </Button>
          </div>
          <p className="text-[11px] text-slate-400">
            Stored keys are write-only here — only the last 4 characters are shown.
          </p>
        </div>
      </div>
    </div>
  );
}

function RoutingRow({
  task,
  providers,
  entry,
  defaultModel,
  onSave,
}: {
  task: string;
  providers: AiProviderView[];
  entry?: { providerId: string | null; model: string | null; source: string };
  defaultModel: string;
  onSave: (providerId: string | null, model: string | null) => Promise<void>;
}) {
  const isOverride = entry?.source === 'override';
  const [providerId, setProviderId] = useState(isOverride ? (entry?.providerId ?? '') : '');
  const [model, setModel] = useState(isOverride ? (entry?.model ?? '') : '');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setProviderId(entry?.source === 'override' ? (entry?.providerId ?? '') : '');
    setModel(entry?.source === 'override' ? (entry?.model ?? '') : '');
  }, [entry?.providerId, entry?.model, entry?.source]);

  return (
    <tr className="border-t border-slate-100 dark:border-slate-800">
      <td className="py-2 pr-3 font-medium">{ROUTING_TASK_LABELS[task] ?? task}</td>
      <td className="py-2 pr-3">
        <Badge
          variant={
            entry?.source === 'override'
              ? 'accent'
              : entry?.source === 'default'
                ? 'success'
                : 'warning'
          }
        >
          {entry?.source ?? 'unrouted'}
        </Badge>
      </td>
      <td className="py-2 pr-3">
        <Select
          aria-label={`Route provider for ${task}`}
          value={providerId}
          onChange={(e) => {
            const pid = e.target.value;
            setProviderId(pid);
            if (pid && !model.trim()) {
              setModel(defaultModel.trim() || '');
            }
          }}
        >
          <option value="">Use default</option>
          {providers.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </Select>
      </td>
      <td className="py-2 pr-3">
        <Input
          aria-label={`Route model for ${task}`}
          value={model}
          onChange={(e) => setModel(e.target.value)}
          placeholder={defaultModel || 'Model'}
          className="w-44"
        />
      </td>
      <td className="py-2">
        <Button
          size="sm"
          variant="secondary"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              await onSave(providerId || null, model.trim() || null);
            } finally {
              setBusy(false);
            }
          }}
        >
          Save route
        </Button>
      </td>
    </tr>
  );
}

function PrivacyScopePanel({
  ipc,
  providerId,
  accounts,
}: {
  ipc: IpcBridge;
  providerId: string;
  accounts: Account[];
}) {
  const [scope, setScope] = useState<PrivacyScopeView | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    ipc
      .aiGetPrivacyScopes(providerId)
      .then((s) => {
        if (!cancelled) setScope(s);
      })
      .catch((err) => {
        if (!cancelled) setError(formatIpcError(err));
      });
    return () => {
      cancelled = true;
    };
  }, [ipc, providerId]);

  async function save(next: PrivacyScopeView) {
    setScope(next);
    try {
      const saved = await ipc.aiSetPrivacyScopes(next);
      setScope(saved);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  if (!scope) {
    return <p className="text-xs text-slate-500 dark:text-slate-400">Loading privacy scope…</p>;
  }

  return (
    <div className="space-y-3 rounded-lg border border-slate-200 p-4 dark:border-slate-800">
      {error && (
        <p role="alert" className="text-xs text-red-600 dark:text-red-400">
          {error}
        </p>
      )}
      <fieldset className="space-y-1.5">
        <legend className="text-xs font-semibold uppercase text-slate-500 dark:text-slate-400">
          Exclude accounts from AI context
        </legend>
        {accounts.length === 0 && (
          <p className="text-xs text-slate-400">No accounts in this budget yet.</p>
        )}
        {accounts.map((a) => (
          <label key={a.id} className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
            <input
              type="checkbox"
              checked={scope.excludedAccountIds.includes(a.id)}
              onChange={(e) => {
                const set = new Set(scope.excludedAccountIds);
                if (e.target.checked) set.add(a.id);
                else set.delete(a.id);
                void save({ ...scope, excludedAccountIds: Array.from(set) });
              }}
            />
            {a.name}
          </label>
        ))}
      </fieldset>
      <div className="flex flex-wrap gap-6">
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.includeRealMerchants}
            onChange={(e) => void save({ ...scope, includeRealMerchants: e.target.checked })}
          />
          Include real merchants
        </label>
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.includeMemosCategorize}
            onChange={(e) => void save({ ...scope, includeMemosCategorize: e.target.checked })}
          />
          Include memos in categorization
        </label>
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.includeMemosChat ?? false}
            onChange={(e) => void save({ ...scope, includeMemosChat: e.target.checked })}
          />
          Include memos in AI Chat
        </label>
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            checked={scope.roundAmounts}
            onChange={(e) => void save({ ...scope, roundAmounts: e.target.checked })}
          />
          Round amounts
        </label>
      </div>
    </div>
  );
}

function PriceRow({
  price,
  onSave,
}: {
  price: ModelPrice;
  onSave: (inputMicros: number, outputMicros: number) => Promise<void>;
}) {
  const [input, setInput] = useState(String(microsToUsd(price.inputPerMillionMicros)));
  const [output, setOutput] = useState(String(microsToUsd(price.outputPerMillionMicros)));
  const [rowError, setRowError] = useState<string | null>(null);

  async function save() {
    const i = Number(input);
    const o = Number(output);
    if (!Number.isFinite(i) || !Number.isFinite(o) || i < 0 || o < 0) {
      setRowError('Prices must be non-negative numbers');
      return;
    }
    try {
      await onSave(usdToMicros(i), usdToMicros(o));
      setRowError(null);
    } catch (err) {
      setRowError(formatIpcError(err));
    }
  }

  return (
    <tr className="border-t border-slate-100 dark:border-slate-800">
      <td className="py-2 pr-3">{price.providerId}</td>
      <td className="py-2 pr-3 font-medium">
        {price.model}
        {rowError && <span className="ml-2 text-xs text-red-600">{rowError}</span>}
      </td>
      <td className="py-2 pr-3">
        <Input
          aria-label={`Input price per 1M for ${price.model}`}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          className="w-28"
        />
      </td>
      <td className="py-2 pr-3">
        <Input
          aria-label={`Output price per 1M for ${price.model}`}
          value={output}
          onChange={(e) => setOutput(e.target.value)}
          className="w-28"
        />
      </td>
      <td className="py-2">
        <Button size="sm" variant="secondary" onClick={() => void save()}>
          Save price
        </Button>
      </td>
    </tr>
  );
}
