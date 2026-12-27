-- M2 CSV import batches, deterministic rules, and merchant memory.

CREATE TABLE import_batches (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    source_type TEXT NOT NULL DEFAULT 'csv' CHECK (source_type IN ('csv', 'plaid')),
    label TEXT NOT NULL DEFAULT '',
    row_count INTEGER NOT NULL DEFAULT 0,
    imported_count INTEGER NOT NULL DEFAULT 0,
    skipped_duplicate_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'committed' CHECK (status IN ('committed', 'rolled_back')),
    rollback_json TEXT NOT NULL DEFAULT '[]',
    mapping_json TEXT NOT NULL DEFAULT '{}',
    change_batch_id TEXT,
    created_at TEXT NOT NULL,
    rolled_back_at TEXT
);
CREATE INDEX idx_import_batches_budget ON import_batches(budget_id, created_at DESC);

ALTER TABLE transactions ADD COLUMN import_batch_id TEXT REFERENCES import_batches(id) ON DELETE SET NULL;
CREATE INDEX idx_transactions_account_import_hash ON transactions(account_id, import_hash);
CREATE INDEX idx_transactions_import_batch ON transactions(import_batch_id);

CREATE TABLE rules (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    priority INTEGER NOT NULL DEFAULT 100,
    name TEXT NOT NULL DEFAULT '',
    conditions_json TEXT NOT NULL,
    actions_json TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    source TEXT NOT NULL DEFAULT 'user' CHECK (source IN ('user', 'ai_suggested')),
    hit_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_rules_budget_priority ON rules(budget_id, enabled, priority);

CREATE TABLE merchant_memory (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    normalized_payee TEXT NOT NULL,
    category_id TEXT NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
    confirmed_count INTEGER NOT NULL DEFAULT 1,
    last_used_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (budget_id, normalized_payee)
);
CREATE INDEX idx_merchant_memory_budget ON merchant_memory(budget_id);
