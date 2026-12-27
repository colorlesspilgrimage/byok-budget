-- M3 BYOK inference layer, privacy scopes, cost accounting, and background job queue.

CREATE TABLE ai_providers (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('openai', 'anthropic', 'openai_compatible')),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    base_url TEXT NOT NULL CHECK (length(trim(base_url)) > 0),
    allow_private_network INTEGER NOT NULL DEFAULT 0 CHECK (allow_private_network IN (0, 1)),
    context_window INTEGER NOT NULL DEFAULT 32768 CHECK (context_window >= 1024),
    key_last4 TEXT,
    capabilities_json TEXT,
    probed_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE ai_routing (
    task TEXT PRIMARY KEY CHECK (task IN ('categorize', 'merchant_clean', 'budget_plan', 'chat', 'csv_map')),
    provider_id TEXT NOT NULL REFERENCES ai_providers(id) ON DELETE CASCADE,
    model TEXT NOT NULL CHECK (length(trim(model)) > 0),
    updated_at TEXT NOT NULL
);

CREATE TABLE ai_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    local_only_mode INTEGER NOT NULL DEFAULT 0 CHECK (local_only_mode IN (0, 1)),
    categorize_enabled INTEGER NOT NULL DEFAULT 0 CHECK (categorize_enabled IN (0, 1)),
    auto_apply_enabled INTEGER NOT NULL DEFAULT 0 CHECK (auto_apply_enabled IN (0, 1)),
    auto_apply_threshold REAL NOT NULL DEFAULT 0.90 CHECK (auto_apply_threshold >= 0.0 AND auto_apply_threshold <= 1.0),
    monthly_cost_cap_micros INTEGER DEFAULT 5000000 CHECK (monthly_cost_cap_micros IS NULL OR monthly_cost_cap_micros >= 0),
    allow_amount_rounding INTEGER NOT NULL DEFAULT 0 CHECK (allow_amount_rounding IN (0, 1)),
    default_max_concurrency_cloud INTEGER NOT NULL DEFAULT 3 CHECK (default_max_concurrency_cloud >= 1),
    default_max_concurrency_local INTEGER NOT NULL DEFAULT 1 CHECK (default_max_concurrency_local >= 1),
    default_provider_id TEXT REFERENCES ai_providers(id) ON DELETE SET NULL,
    default_model TEXT,
    updated_at TEXT NOT NULL
);
INSERT INTO ai_settings (id, updated_at) VALUES (1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE ai_privacy_scopes (
    provider_id TEXT PRIMARY KEY REFERENCES ai_providers(id) ON DELETE CASCADE,
    excluded_account_ids_json TEXT NOT NULL DEFAULT '[]',
    include_real_merchants INTEGER NOT NULL DEFAULT 0 CHECK (include_real_merchants IN (0, 1)),
    include_memos_categorize INTEGER NOT NULL DEFAULT 0 CHECK (include_memos_categorize IN (0, 1)),
    round_amounts INTEGER NOT NULL DEFAULT 0 CHECK (round_amounts IN (0, 1))
);

CREATE TABLE ai_usage_events (
    id TEXT PRIMARY KEY,
    provider_id TEXT REFERENCES ai_providers(id) ON DELETE SET NULL,
    model TEXT NOT NULL,
    task TEXT NOT NULL,
    prompt_tokens INTEGER NOT NULL DEFAULT 0,
    completion_tokens INTEGER NOT NULL DEFAULT 0,
    estimated_cost_micros INTEGER NOT NULL DEFAULT 0,
    item_count INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    is_local INTEGER NOT NULL DEFAULT 0 CHECK (is_local IN (0, 1)),
    created_at TEXT NOT NULL
);
CREATE INDEX idx_ai_usage_events_created ON ai_usage_events(created_at DESC);
CREATE INDEX idx_ai_usage_events_provider_model ON ai_usage_events(provider_id, model);

CREATE TABLE model_prices (
    provider_id TEXT NOT NULL,
    model TEXT NOT NULL,
    input_per_million_micros INTEGER NOT NULL CHECK (input_per_million_micros >= 0),
    output_per_million_micros INTEGER NOT NULL CHECK (output_per_million_micros >= 0),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (provider_id, model)
);

INSERT INTO model_prices (provider_id, model, input_per_million_micros, output_per_million_micros, updated_at) VALUES
    ('openai', 'gpt-4o-mini', 150000, 600000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('openai', 'gpt-4o', 2500000, 10000000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('openai', 'gpt-4.1-mini', 400000, 1600000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('openai', 'gpt-4.1', 2000000, 8000000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('anthropic', 'claude-3-5-haiku', 800000, 4000000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('anthropic', 'claude-3-5-sonnet', 3000000, 15000000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('anthropic', 'claude-sonnet-4', 3000000, 15000000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('anthropic', 'claude-haiku-4-5', 1000000, 5000000, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

ALTER TABLE transactions ADD COLUMN suggested_category_id TEXT REFERENCES categories(id) ON DELETE SET NULL;
ALTER TABLE transactions ADD COLUMN suggested_payee TEXT;
ALTER TABLE transactions ADD COLUMN ai_confidence REAL;
ALTER TABLE transactions ADD COLUMN ai_dismissed INTEGER NOT NULL DEFAULT 0 CHECK (ai_dismissed IN (0, 1));
ALTER TABLE transactions ADD COLUMN ai_suggested_at TEXT;

CREATE INDEX idx_transactions_budget_review ON transactions(budget_id, review_status);
CREATE INDEX idx_transactions_ai_suggestions ON transactions(budget_id, suggested_category_id) WHERE suggested_category_id IS NOT NULL;

CREATE TABLE jobs (
    id TEXT PRIMARY KEY,
    budget_id TEXT REFERENCES budgets(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    lane TEXT NOT NULL CHECK (lane IN ('interactive', 'background')),
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    payload_json TEXT NOT NULL DEFAULT '{}',
    result_json TEXT,
    progress_done INTEGER NOT NULL DEFAULT 0,
    progress_total INTEGER NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 0,
    max_attempts INTEGER NOT NULL DEFAULT 2,
    run_after TEXT NOT NULL,
    last_error TEXT,
    cancel_requested INTEGER NOT NULL DEFAULT 0 CHECK (cancel_requested IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_jobs_poll ON jobs(status, lane, created_at);
CREATE INDEX idx_jobs_budget_status ON jobs(budget_id, status);
