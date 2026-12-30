import { useCallback, useEffect, useState } from 'react';
import { AlertTriangle, CheckCircle2, Lightbulb, RefreshCw, Sparkles, Target, Wallet } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type { AiReadiness, ProactiveInsight } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { ChatPage } from '../ai/ChatPage';
import { notifyChanged } from '../../lib/actions';
import { useDomainVersion, queryStoreFor } from '../../lib/queryStore';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

const QUICK_PROMPTS = [
  'Give me a snapshot of my financial health this month',
  'How are my savings goals tracking?',
  'Which bills are coming up soon?',
  'Categorize my uncategorized transactions',
];

export function AgentPanel({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
  readiness,
  externalPrompt,
  onOpenAiSettings,
  onDataChanged,
}: {
  ipc?: IpcBridge;
  budgetId?: string | null;
  currencyCode?: string;
  readiness: AiReadiness | null;
  externalPrompt?: { text: string; nonce: number } | null;
  onOpenAiSettings: () => void;
  onDataChanged?: () => void;
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? null;
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const version = useDomainVersion(['ai', 'goals', 'budgetMonth', 'transactions'], ipc);
  const [insights, setInsights] = useState<ProactiveInsight[]>([]);
  const [insightsOpen, setInsightsOpen] = useState(true);
  const [insightsLoading, setInsightsLoading] = useState(false);
  const [localPrompt, setLocalPrompt] = useState<{ text: string; nonce: number } | null>(externalPrompt ?? null);
  const [insightError, setInsightError] = useState<string | null>(null);

  useEffect(() => {
    if (externalPrompt) setLocalPrompt(externalPrompt);
  }, [externalPrompt]);

  const loadInsights = useCallback(async () => {
    if (!budgetId) {
      setInsights([]);
      return;
    }
    setInsightsLoading(true);
    try {
      const list = await ipc.aiProactiveInsights(budgetId);
      setInsights(list);
      setInsightError(null);
    } catch (err) {
      setInsightError(formatIpcError(err));
    } finally {
      setInsightsLoading(false);
    }
  }, [ipc, budgetId]);

  useEffect(() => {
    void loadInsights();
  }, [loadInsights, version]);

  function sendPrompt(text: string) {
    setLocalPrompt({ text, nonce: Date.now() });
  }

  async function runCategorizeAction() {
    if (!budgetId) return;
    try {
      await ipc.aiEnqueueCategorizeJob(budgetId);
      setTimeout(() => {
        queryStoreFor(ipc).invalidate('ai', 'transactions', 'budgetMonth');
        void onDataChanged?.();
        void loadInsights();
      }, 2500);
    } catch (err) {
      setInsightError(formatIpcError(err));
    }
  }

  const headerSlot = budgetId ? (
    <div className="space-y-2.5">
      {/* Quick prompt chips */}
      <div className="grid grid-cols-2 gap-1.5">
        {QUICK_PROMPTS.map((q) => (
          <button
            key={q}
            type="button"
            onClick={() => sendPrompt(q)}
            className="cursor-pointer rounded-lg border border-slate-200 bg-white/75 px-2.5 py-1.5 text-left text-[11px] leading-snug font-medium text-slate-600 transition-colors hover:border-accent-400 hover:text-accent-800 dark:border-slate-700 dark:bg-slate-900/70 dark:text-slate-300 dark:hover:border-accent-600"
          >
            {q}
          </button>
        ))}
      </div>

      {/* Proactive insights */}
      <div className="rounded-xl border border-slate-200 bg-white/85 dark:border-slate-800 dark:bg-slate-900/85">
        <div className="flex items-center justify-between px-3 py-1.5">
          <button
            type="button"
            onClick={() => setInsightsOpen((o) => !o)}
            className="flex cursor-pointer items-center gap-1.5 text-xs font-semibold text-slate-700 dark:text-slate-200"
            aria-expanded={insightsOpen}
          >
            <Lightbulb className="h-3.5 w-3.5 text-amber-500" aria-hidden="true" />
            Proactive insights ({insights.length})
          </button>
          <button
            type="button"
            onClick={() => void loadInsights()}
            aria-label="Refresh insights"
            className="cursor-pointer rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-600 dark:hover:bg-slate-800"
          >
            <RefreshCw className={`h-3 w-3 ${insightsLoading ? 'animate-spin' : ''}`} />
          </button>
        </div>

        {insightError && <p className="px-3 pb-2 text-[11px] text-red-600 dark:text-red-400">{insightError}</p>}

        {insightsOpen && (
          <div className="max-h-56 space-y-1.5 overflow-y-auto px-2.5 pb-2.5">
            {insights.map((ins) => (
              <div
                key={ins.id}
                data-testid={`insight-card-${ins.id}`}
                className={`rounded-lg border p-2.5 ${
                  ins.severity === 'warning'
                    ? 'border-amber-200 bg-amber-50/60 dark:border-amber-900/60 dark:bg-amber-950/25'
                    : ins.severity === 'positive'
                      ? 'border-emerald-200 bg-emerald-50/60 dark:border-emerald-900/60 dark:bg-emerald-950/25'
                      : 'border-slate-200 bg-slate-50/80 dark:border-slate-800 dark:bg-slate-950/50'
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <InsightIcon kind={ins.kind} severity={ins.severity} />
                    <span className="truncate text-xs font-semibold text-slate-900 dark:text-slate-100">{ins.title}</span>
                  </div>
                  {ins.metricLabel && (
                    <Badge variant={ins.severity === 'warning' ? 'warning' : 'accent'}>{ins.metricLabel}</Badge>
                  )}
                </div>
                <p className="mt-1 text-[11px] leading-snug text-slate-600 dark:text-slate-300">{ins.body}</p>
                <div className="mt-1.5 flex justify-end">
                  {ins.actionKind === 'categorize' ? (
                    <Button type="button" size="sm" variant="secondary" className="h-6 px-2 text-[11px]" onClick={() => void runCategorizeAction()}>
                      <Sparkles className="h-3 w-3" aria-hidden="true" /> Categorize now
                    </Button>
                  ) : (
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      className="h-6 px-2 text-[11px]"
                      onClick={() => ins.prompt && sendPrompt(ins.prompt)}
                    >
                      Ask agent →
                    </Button>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  ) : undefined;

  return (
    <aside
      aria-label="AI budget agent"
      data-testid="agent-panel"
      className="flex h-full min-h-0 flex-col border-l border-slate-200 bg-[var(--desk)] dark:border-slate-800"
    >
      <div className="flex items-center justify-between border-b border-slate-200 bg-white/70 px-4 py-3 backdrop-blur-sm dark:border-slate-800 dark:bg-slate-900/70">
        <div className="flex items-center gap-2.5">
          <span className="flex h-8 w-8 items-center justify-center rounded-lg bg-[var(--rail)] text-[var(--rail-ink)] shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]">
            <Sparkles className="h-4 w-4" aria-hidden="true" />
          </span>
          <div>
            <h2 className="font-display text-lg leading-tight font-medium text-slate-900 dark:text-slate-100">
              Budget Agent
            </h2>
            <p className="flex items-center gap-1.5 text-[11px] text-slate-500 dark:text-slate-400">
              <span className="inline-block h-1.5 w-1.5 rounded-full bg-emerald-500" />
              {readiness?.providerName ? `${readiness.providerName} · ${readiness.model ?? 'active'}` : 'AI always on'}
            </p>
          </div>
        </div>
        <Badge variant="accent">Auto-managed</Badge>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-3">
        <ChatPage
          ipc={ipc}
          budgetId={budgetId}
          currencyCode={currencyCode}
          variant="panel"
          headerSlot={headerSlot}
          externalPrompt={localPrompt}
          onOpenAiSettings={onOpenAiSettings}
          onDataChanged={() => {
            void notifyChanged(ipc, ['transactions', 'budgetMonth', 'ai', 'goals', 'accounts'], onDataChanged);
            void loadInsights();
          }}
        />
      </div>
    </aside>
  );
}

function InsightIcon({ kind, severity }: { kind: string; severity: string }) {
  const cls = 'h-3.5 w-3.5 shrink-0';
  if (kind === 'goal') return <Target className={`${cls} text-accent-600`} aria-hidden="true" />;
  if (kind === 'budget' || kind === 'spending') {
    return <Wallet className={`${cls} text-accent-600`} aria-hidden="true" />;
  }
  if (severity === 'warning') return <AlertTriangle className={`${cls} text-amber-500`} aria-hidden="true" />;
  return <CheckCircle2 className={`${cls} text-emerald-500`} aria-hidden="true" />;
}
