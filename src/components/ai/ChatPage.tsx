import { useCallback, useEffect, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from 'react';
import { Plus, Send, Sparkles, Square, Trash2 } from 'lucide-react';
import { Select } from '../ui/input';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type {
  AiProposalView,
  ChatConversationView,
  ChatEvent,
  ChatMessageView,
  ToolTraceEntry,
  UiCard,
} from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { UiCardView } from './UiCardView';
import { queryStoreFor } from '../../lib/queryStore';

interface TurnContext {
  requestId: string;
  sentConversationId: string | null;
  seq: number;
  producedProposal: boolean;
}

export function ChatPage({
  ipc,
  budgetId,
  currencyCode = 'USD',
  onOpenAiSettings,
  onOpenTransactions,
  onDataChanged,
  variant = 'page',
  headerSlot,
  externalPrompt,
}: {
  ipc: IpcBridge;
  budgetId: string | null;
  currencyCode?: string;
  onOpenAiSettings?: () => void;
  onOpenTransactions?: () => void;
  onDataChanged?: () => void;
  variant?: 'page' | 'panel';
  headerSlot?: ReactNode;
  externalPrompt?: { text: string; nonce: number } | null;
}): JSX.Element {
  const isPanel = variant === 'panel';
  const [conversations, setConversations] = useState<ChatConversationView[]>([]);
  const [activeConversationId, setActiveConversationId] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChatMessageView[]>([]);
  const [draft, setDraft] = useState('');
  const [isStreaming, setIsStreaming] = useState(false);
  const [streamingText, setStreamingText] = useState('');
  const [activeToolLabel, setActiveToolLabel] = useState<string | null>(null);
  const [liveCards, setLiveCards] = useState<UiCard[]>([]);
  const [liveTrace, setLiveTrace] = useState<ToolTraceEntry[]>([]);
  const [error, setError] = useState<string | null>(null);

  const activeRequestIdRef = useRef<string | null>(null);
  const activeConversationIdRef = useRef<string | null>(null);
  const turnSeqRef = useRef(0);
  const requestCounterRef = useRef(0);

  useEffect(() => {
    activeConversationIdRef.current = activeConversationId;
  }, [activeConversationId]);

  useEffect(() => {
    let cancelled = false;
    activeRequestIdRef.current = null;
    turnSeqRef.current += 1;
    setIsStreaming(false);
    setStreamingText('');
    setLiveCards([]);
    setLiveTrace([]);
    setActiveToolLabel(null);
    setError(null);

    if (!budgetId) {
      setConversations([]);
      setActiveConversationId(null);
      activeConversationIdRef.current = null;
      setMessages([]);
      return;
    }

    void (async () => {
      try {
        const list = await ipc.aiChatListConversations(budgetId);
        if (cancelled) return;
        setConversations(list);
        const firstId = list[0]?.id ?? null;
        activeConversationIdRef.current = firstId;
        setActiveConversationId(firstId);
        setMessages(firstId ? await ipc.aiChatGetMessages(firstId) : []);
      } catch (err) {
        if (!cancelled) setError(formatIpcError(err));
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [ipc, budgetId]);

  const handleProposalChanged = useCallback(async () => {
    const convId = activeConversationIdRef.current;
    if (convId) {
      try {
        const msgs = await ipc.aiChatGetMessages(convId);
        setMessages(msgs);
      } catch {
        // Keep existing messages if refresh fails.
      }
    }
    queryStoreFor(ipc).invalidate('transactions', 'budgetMonth', 'ai', 'goals', 'accounts');
    onDataChanged?.();
  }, [ipc, onDataChanged]);

  async function reloadConversation(convId: string | null) {
    const list = budgetId ? await ipc.aiChatListConversations(budgetId) : [];
    setConversations(list);
    const targetId = convId ?? list[0]?.id ?? null;
    activeConversationIdRef.current = targetId;
    setActiveConversationId(targetId);
    setMessages(targetId ? await ipc.aiChatGetMessages(targetId) : []);
  }

  async function handleEvent(ev: ChatEvent, ctx: TurnContext) {
    if (ev.requestId !== activeRequestIdRef.current) return;

    if (ev.type === 'token') {
      setStreamingText((prev) => prev + ev.delta);
      return;
    }

    if (ev.type === 'toolStart') {
      setActiveToolLabel(ev.label || ev.name);
      return;
    }

    if (ev.type === 'toolResult') {
      setActiveToolLabel(null);
      setLiveTrace((prev) => [
        ...prev,
        { name: ev.name, summary: ev.summary, status: 'ok' },
      ]);
      if (ev.card) {
        const card = ev.card;
        setLiveCards((prev) => {
          if (card.kind === 'proposal') {
            return upsertProposalCard(prev, card.proposal);
          }
          return [...prev, card];
        });
      }
      return;
    }

    if (ev.type === 'proposal') {
      ctx.producedProposal = true;
      setLiveCards((prev) => upsertProposalCard(prev, ev.proposal));
      return;
    }

    if (ev.type === 'done') {
      activeRequestIdRef.current = null;
      setIsStreaming(false);
      setStreamingText('');
      setActiveToolLabel(null);
      setLiveCards([]);
      setLiveTrace([]);
      try {
        await reloadConversation(ctx.sentConversationId);
      } catch (err) {
        setError(formatIpcError(err));
      }
      if (ctx.producedProposal) {
        queryStoreFor(ipc).invalidate('transactions', 'budgetMonth', 'ai', 'goals', 'accounts');
        onDataChanged?.();
      }
      return;
    }

    if (ev.type === 'error') {
      activeRequestIdRef.current = null;
      setIsStreaming(false);
      setStreamingText('');
      setActiveToolLabel(null);
      setLiveCards([]);
      setLiveTrace([]);
      if (ev.message === 'cancelled') {
        try {
          await reloadConversation(ctx.sentConversationId);
        } catch {
          // Cancellation should settle quietly without an error banner.
        }
        return;
      }
      setError(formatIpcError(ev.message));
      try {
        await reloadConversation(ctx.sentConversationId);
      } catch {
        // Ignore reload failure on error path.
      }
    }
  }

  async function handleSend() {
    await sendText(draft);
  }

  async function sendText(rawText: string) {
    const text = rawText.trim();
    if (!budgetId || !text || isStreaming) return;

    const requestId = `chat-${Date.now()}-${++requestCounterRef.current}`;
    const sentConversationId = activeConversationIdRef.current;
    const seq = ++turnSeqRef.current;
    const ctx: TurnContext = {
      requestId,
      sentConversationId,
      seq,
      producedProposal: false,
    };

    activeRequestIdRef.current = requestId;
    setDraft('');
    setError(null);
    setIsStreaming(true);
    setStreamingText('');
    setActiveToolLabel(null);
    setLiveCards([]);
    setLiveTrace([]);

    void ipc
      .aiChatSend({ budgetId, conversationId: sentConversationId, message: text, requestId }, (ev) => {
        void handleEvent(ev, ctx);
      })
      .catch(async (err) => {
        if (activeRequestIdRef.current !== requestId) return;
        activeRequestIdRef.current = null;
        setIsStreaming(false);
        setStreamingText('');
        setActiveToolLabel(null);
        setLiveCards([]);
        setLiveTrace([]);
        setError(formatIpcError(err));
        try {
          await reloadConversation(sentConversationId);
        } catch {
          // Ignore reload failure.
        }
      });
  }

  const sendTextRef = useRef(sendText);
  sendTextRef.current = sendText;
  const lastExternalNonceRef = useRef<number | null>(null);
  const externalNonce = externalPrompt?.nonce ?? null;

  useEffect(() => {
    if (!externalPrompt || externalNonce === null) return;
    if (lastExternalNonceRef.current === externalNonce) return;
    lastExternalNonceRef.current = externalNonce;
    void sendTextRef.current(externalPrompt.text);
  }, [externalPrompt, externalNonce]);

  async function selectConversation(id: string) {
    activeConversationIdRef.current = id;
    setActiveConversationId(id);
    setError(null);
    try {
      setMessages(await ipc.aiChatGetMessages(id));
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  function startNewChat() {
    activeConversationIdRef.current = null;
    setActiveConversationId(null);
    setMessages([]);
    setError(null);
    setDraft('');
  }

  async function deleteConversation(conv: ChatConversationView) {
    if (!budgetId) return;
    try {
      await ipc.aiChatDeleteConversation(conv.id);
      const list = await ipc.aiChatListConversations(budgetId);
      setConversations(list);
      if (activeConversationIdRef.current === conv.id) {
        const nextId = list[0]?.id ?? null;
        activeConversationIdRef.current = nextId;
        setActiveConversationId(nextId);
        setMessages(nextId ? await ipc.aiChatGetMessages(nextId) : []);
      }
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  if (!budgetId) {
    return (
      <div className="mx-auto max-w-3xl rounded-xl border border-slate-200 bg-white p-8 text-center dark:border-slate-800 dark:bg-slate-900">
        <Sparkles className="mx-auto mb-3 h-8 w-8 text-accent-600" aria-hidden="true" />
        <p className="text-base font-medium text-slate-700 dark:text-slate-200">
          Select a budget to start AI Chat
        </p>
      </div>
    );
  }

  const activeConversation = conversations.find((c) => c.id === activeConversationId);
  const aiDisabledError =
    error !== null &&
    /ai_disabled|ai_auth_failed|no model routed|api key|subscription token|credential|ai features are disabled/i.test(error);

  function onComposerKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void handleSend();
    }
  }

  const panelToolbar = (
    <div className="flex flex-wrap items-center justify-between gap-1.5 rounded-lg border border-slate-200 bg-white px-2 py-1 dark:border-slate-800 dark:bg-slate-900">
      <Select
        aria-label="Active conversation"
        value={activeConversationId ?? ''}
        onChange={(e) => {
          const val = e.target.value;
          if (val) void selectConversation(val);
          else startNewChat();
        }}
        className="h-7 min-w-0 flex-1 border-0 bg-transparent px-1 text-xs shadow-none"
      >
        <option value="">New conversation</option>
        {conversations.map((c) => (
          <option key={c.id} value={c.id}>
            {c.title}
          </option>
        ))}
      </Select>
      <Button size="sm" variant="ghost" disabled={isStreaming} onClick={startNewChat} title="New chat">
        <Plus className="h-3.5 w-3.5" aria-hidden="true" />
        New
      </Button>
      {onOpenAiSettings && (
        <Button size="sm" variant="ghost" onClick={onOpenAiSettings}>
          AI Settings
        </Button>
      )}
    </div>
  );

  return (
    <div className={isPanel ? 'flex h-full min-h-0 flex-col gap-2' : 'flex h-full min-h-[32rem] flex-col gap-4'}>
      {isPanel ? (
        panelToolbar
      ) : (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">AI Chat</h1>
            <p className="text-xs text-slate-500 dark:text-slate-400">
              {activeConversation ? 'Conversation saved locally' : 'Start a new conversation'}
            </p>
          </div>
          <div className="flex flex-wrap gap-2">
            {onOpenTransactions && (
              <Button size="sm" variant="ghost" onClick={onOpenTransactions}>
                Transactions
              </Button>
            )}
            <Button size="sm" variant="secondary" onClick={onOpenAiSettings}>
              AI Settings
            </Button>
          </div>
        </div>
      )}
      {headerSlot}

      {error && (
        <div
          role="alert"
          className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300"
        >
          <span>{error}</span>
          {aiDisabledError && (
            <Button size="sm" variant="secondary" onClick={onOpenAiSettings}>
              Open AI Settings
            </Button>
          )}
        </div>
      )}

      <div className={isPanel ? 'flex min-h-[10rem] flex-1 flex-col' : 'grid flex-1 gap-4 md:grid-cols-[16rem_1fr]'}>
        {!isPanel && (
        <aside
          data-testid="chat-conversation-list"
          className="flex flex-col gap-2 rounded-xl border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900"
        >
          <Button size="sm" variant="secondary" disabled={isStreaming} onClick={startNewChat}>
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
            New chat
          </Button>
          <div className="space-y-1">
            {conversations.map((conv) => (
              <div
                key={conv.id}
                className={`flex items-center justify-between gap-1 rounded-lg px-2 py-1.5 text-xs ${
                  conv.id === activeConversationId
                    ? 'bg-accent-50 text-accent-900 dark:bg-accent-950 dark:text-accent-100'
                    : 'text-slate-700 dark:text-slate-300'
                }`}
              >
                <button
                  type="button"
                  onClick={() => void selectConversation(conv.id)}
                  className="min-w-0 flex-1 cursor-pointer truncate text-left font-medium"
                  title={conv.title}
                >
                  {conv.title}
                </button>
                <button
                  type="button"
                  aria-label={`Delete conversation ${conv.title}`}
                  onClick={() => void deleteConversation(conv)}
                  className="cursor-pointer rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-red-600 dark:hover:bg-slate-800"
                >
                  <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                </button>
              </div>
            ))}
            {conversations.length === 0 && (
              <p className="px-1 py-2 text-xs text-slate-400">No conversations yet.</p>
            )}
          </div>
        </aside>
        )}

        <section
          className={
            isPanel
              ? 'flex min-h-0 flex-1 flex-col rounded-xl border border-slate-200 bg-white shadow-[0_1px_0_rgba(27,30,25,0.04)] dark:border-slate-800 dark:bg-slate-900'
              : 'flex flex-col rounded-xl border border-slate-200 bg-white shadow-[0_1px_0_rgba(27,30,25,0.04)] dark:border-slate-800 dark:bg-slate-900'
          }
        >
          <div className={isPanel ? 'flex-1 space-y-3 overflow-y-auto p-3' : 'flex-1 space-y-4 overflow-y-auto p-4'}>
            {messages.length === 0 && !isStreaming && (
              <p className="py-8 text-center text-sm text-slate-400">
                Ask about your budget, spending, upcoming bills, or proposals. Nothing is applied
                without your approval.
              </p>
            )}

            {messages.map((m) => {
              const isUser = m.role === 'user';
              return (
                <div
                  key={m.id}
                  data-testid={`chat-bubble-${m.role}`}
                  className={`flex ${isUser ? 'justify-end' : 'justify-start'}`}
                >
                  <div
                    className={`max-w-[85%] space-y-3 rounded-2xl px-4 py-3 text-sm ${
                      isUser
                        ? 'bg-[var(--rail)] text-[var(--rail-ink)]'
                        : 'border border-slate-200 bg-slate-100 text-slate-900 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100'
                    }`}
                  >
                    {m.content && <div className="whitespace-pre-wrap">{m.content}</div>}
                    {m.cards.length > 0 && (
                      <div className="space-y-3">
                        {m.cards.map((c, idx) => (
                          <UiCardView
                            key={c.kind === 'proposal' ? c.proposal.id : `${c.kind}-${idx}`}
                            card={c}
                            ipc={ipc}
                            currencyCode={currencyCode}
                            onProposalChanged={() => void handleProposalChanged()}
                          />
                        ))}
                      </div>
                    )}
                    {m.toolTrace.length > 0 && (
                      <ul
                        data-testid="chat-tool-trace"
                        className="space-y-1 rounded-lg bg-white/70 p-2 text-[11px] text-slate-600 dark:bg-slate-900/70 dark:text-slate-300"
                      >
                        {m.toolTrace.map((t, idx) => (
                          <li key={`${t.name}-${idx}`} className="flex flex-wrap items-center gap-2">
                            <span className="font-medium">{t.name}</span>
                            <Badge variant={t.status === 'blocked' ? 'warning' : 'neutral'}>
                              {t.status}
                            </Badge>
                            {t.summary && <span className="text-slate-500">{t.summary}</span>}
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                </div>
              );
            })}

            {isStreaming && (
              <div data-testid="chat-streaming" className="flex justify-start">
                <div className="max-w-[85%] space-y-3 rounded-2xl bg-slate-100 px-4 py-3 text-sm text-slate-900 dark:bg-slate-800 dark:text-slate-100">
                  {streamingText && (
                    <div data-testid="chat-streaming-text" className="whitespace-pre-wrap">
                      {streamingText}
                    </div>
                  )}
                  {activeToolLabel && (
                    <p className="text-xs text-slate-500 dark:text-slate-400">{activeToolLabel}</p>
                  )}
                  {liveCards.length > 0 && (
                    <div className="space-y-3">
                      {liveCards.map((c, idx) => (
                        <UiCardView
                          key={c.kind === 'proposal' ? c.proposal.id : `${c.kind}-${idx}`}
                          card={c}
                          ipc={ipc}
                          currencyCode={currencyCode}
                          onProposalChanged={() => void handleProposalChanged()}
                        />
                      ))}
                    </div>
                  )}
                  {liveTrace.length > 0 && (
                    <ul data-testid="chat-live-tool-trace" className="text-[11px] text-slate-500">
                      {liveTrace.map((t, idx) => (
                        <li key={`${t.name}-${idx}`}>
                          {t.name}: {t.summary}
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              </div>
            )}
          </div>

          <form
            onSubmit={(e) => {
              e.preventDefault();
              void handleSend();
            }}
            className="border-t border-slate-200 p-3 dark:border-slate-800"
          >
            <div className="flex items-end gap-2">
              <textarea
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                onKeyDown={onComposerKeyDown}
                aria-label="Ask about your budget..."
                placeholder="Ask about your budget..."
                rows={2}
                className="flex-1 rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 placeholder:text-slate-400 focus:border-accent-600 focus:outline-2 focus:outline-accent-600/30 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100"
              />
              {isStreaming ? (
                <Button
                  type="button"
                  variant="secondary"
                  onClick={() => {
                    const rid = activeRequestIdRef.current;
                    if (rid) void ipc.aiChatCancel(rid);
                  }}
                >
                  <Square className="h-3.5 w-3.5" aria-hidden="true" />
                  Stop
                </Button>
              ) : (
                <Button type="submit" disabled={!draft.trim()}>
                  <Send className="h-3.5 w-3.5" aria-hidden="true" />
                  Send
                </Button>
              )}
            </div>
          </form>
        </section>
      </div>
    </div>
  );
}

function upsertProposalCard(cards: UiCard[], proposal: AiProposalView): UiCard[] {
  const next: UiCard[] = [];
  let replaced = false;
  for (const c of cards) {
    if (c.kind === 'proposal' && c.proposal.id === proposal.id) {
      next.push({ kind: 'proposal', proposal });
      replaced = true;
    } else {
      next.push(c);
    }
  }
  if (!replaced) next.push({ kind: 'proposal', proposal });
  return next;
}
