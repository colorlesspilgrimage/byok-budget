import { Plus, ShieldCheck } from 'lucide-react';
import type { Account } from '../../types';
import type { IpcBridge } from '../../lib/ipc';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { ProviderSetupPanel } from './ProviderSetupPanel';
import { presetsForSurface } from '../../lib/aiProviders';
import { ROUTING_TASKS, formatUsdMicros } from './aiFormat';
import { EgressPreviewModal } from './EgressPreviewModal';
import { ProviderCard } from './settings/ProviderCard';
import { RoutingRow } from './settings/RoutingRow';
import { PrivacyScopePanel } from './settings/PrivacyScopePanel';
import { PriceRow } from './settings/PriceRow';
import { useAiSettingsData } from './settings/useAiSettingsData';

export function AiSettingsPage({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  accounts,
}: {
  ipc?: IpcBridge;
  budgetId?: string | null;
  accounts?: Account[];
}) {
  const {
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
  } = useAiSettingsData({ ipc: ipcProp, budgetId: budgetIdProp, accounts });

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
            {providerForm.error && (
              <p role="alert" className="text-sm text-red-600 dark:text-red-400">
                {providerForm.error}
              </p>
            )}
            <ProviderSetupPanel
              draft={providerForm.draft}
              dispatch={providerForm.dispatch}
              idPrefix="provider"
              presets={presetsForSurface('settings')}
              presetLayout="compact"
              showLabelField
              showAuthModeField
              showBaseUrlField
              showContextWindowField
              showAllowPrivateField
              showLocalHint={false}
              labelPlaceholder="e.g. OpenAI main or Local Ollama"
            />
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
                onEdit={editProvider}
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
                      await saveRouting(task, providerId, model);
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
                      await saveModelPrice(p.providerId, p.model, iMicros, oMicros);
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
