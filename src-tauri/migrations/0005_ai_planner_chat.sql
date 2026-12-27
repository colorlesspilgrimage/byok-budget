-- M4 AI budget builder, action proposals, and conversational assistant.

ALTER TABLE ai_privacy_scopes ADD COLUMN include_memos_chat INTEGER NOT NULL DEFAULT 0 CHECK (include_memos_chat IN (0, 1));

CREATE TABLE ai_proposals (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('budget_plan', 'recategorize', 'allocation', 'rule')),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'applied', 'rejected', 'expired')),
    title TEXT NOT NULL,
    rationale TEXT NOT NULL DEFAULT '',
    payload_json TEXT NOT NULL,
    preview_diff_json TEXT NOT NULL,
    base_revision INTEGER NOT NULL,
    applied_batch_id TEXT REFERENCES change_batches(id) ON DELETE SET NULL,
    source TEXT NOT NULL DEFAULT 'ai_proposal',
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    resolved_at TEXT
);
CREATE INDEX idx_ai_proposals_budget_status ON ai_proposals(budget_id, status, created_at DESC);

CREATE TABLE chat_conversations (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_chat_conversations_budget ON chat_conversations(budget_id, updated_at DESC);

CREATE TABLE chat_messages (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES chat_conversations(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content TEXT NOT NULL,
    cards_json TEXT NOT NULL DEFAULT '[]',
    tool_trace_json TEXT NOT NULL DEFAULT '[]',
    prompt_tokens INTEGER,
    completion_tokens INTEGER,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_chat_messages_conversation ON chat_messages(conversation_id, created_at);
