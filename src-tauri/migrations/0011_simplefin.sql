-- SimpleFIN bank sync schema.
-- SECURITY: SimpleFIN Access URLs are password-equivalent credentials and live ONLY in SecretStore,
-- never in SQLite. Only the non-secret server origin (scheme + host + port) is stored here.

PRAGMA defer_foreign_keys = ON;

CREATE TABLE simplefin_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    history_days INTEGER NOT NULL DEFAULT 90,
    include_pending INTEGER NOT NULL DEFAULT 0 CHECK (include_pending IN (0, 1)),
    auto_sync_enabled INTEGER NOT NULL DEFAULT 1 CHECK (auto_sync_enabled IN (0, 1)),
    sync_interval_minutes INTEGER NOT NULL DEFAULT 1440,
    last_auto_sync_at TEXT,
    updated_at TEXT
);
INSERT INTO simplefin_settings (id) VALUES (1);

CREATE TABLE simplefin_connections (
    connection_id TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    server_origin TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'needs_reauth', 'error')),
    last_sync_at TEXT,
    last_successful_update TEXT,
    last_error_code TEXT,
    last_error_message TEXT,
    consecutive_errors INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE simplefin_accounts (
    connection_id TEXT NOT NULL REFERENCES simplefin_connections(connection_id) ON DELETE CASCADE,
    simplefin_account_id TEXT NOT NULL,
    institution_name TEXT,
    name TEXT,
    currency TEXT,
    balance_minor INTEGER,
    available_balance_minor INTEGER,
    balance_date INTEGER,
    tracking_mode TEXT NOT NULL DEFAULT 'budget' CHECK (tracking_mode IN ('budget', 'off_budget', 'ignored')),
    linked_local_account_id TEXT REFERENCES accounts(id) ON DELETE SET NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (connection_id, simplefin_account_id)
);
CREATE INDEX idx_simplefin_accounts_conn ON simplefin_accounts(connection_id);
CREATE UNIQUE INDEX ux_simplefin_accounts_local ON simplefin_accounts(linked_local_account_id) WHERE linked_local_account_id IS NOT NULL;

-- Rebuild transactions so `source` CHECK also accepts 'simplefin' while preserving every row,
-- column, constraint, foreign key, and index. sqlx wraps migrations in a transaction, so
-- `PRAGMA foreign_keys = OFF` cannot be used; `defer_foreign_keys` defers child FK checks to commit
-- (by which point the recreated `transactions` table and all rows exist again).
CREATE TABLE transactions_new (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    posted_date TEXT NOT NULL,
    amount_minor INTEGER NOT NULL,
    payee_id TEXT REFERENCES payees(id) ON DELETE SET NULL,
    raw_payee TEXT NOT NULL DEFAULT '',
    normalized_payee TEXT,
    memo TEXT NOT NULL DEFAULT '',
    is_cleared INTEGER NOT NULL DEFAULT 0 CHECK (is_cleared IN (0, 1)),
    is_reconciled INTEGER NOT NULL DEFAULT 0 CHECK (is_reconciled IN (0, 1)),
    pending INTEGER NOT NULL DEFAULT 0 CHECK (pending IN (0, 1)),
    source TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'csv', 'plaid', 'simplefin')),
    is_opening_balance INTEGER NOT NULL DEFAULT 0 CHECK (is_opening_balance IN (0, 1)),
    external_id TEXT,
    pending_transaction_id TEXT,
    import_hash TEXT,
    import_batch_id TEXT REFERENCES import_batches(id) ON DELETE SET NULL,
    transfer_pair_id TEXT,
    category_id TEXT REFERENCES categories(id),
    plaid_pfc_primary TEXT,
    plaid_pfc_detailed TEXT,
    user_edited_fields_json TEXT NOT NULL DEFAULT '[]',
    source_deleted_at TEXT,
    review_status TEXT NOT NULL DEFAULT 'ok' CHECK (review_status IN ('ok', 'needs_review', 'ai_suggested')),
    suggested_category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
    suggested_payee TEXT,
    ai_confidence REAL,
    ai_dismissed INTEGER NOT NULL DEFAULT 0 CHECK (ai_dismissed IN (0, 1)),
    ai_suggested_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (is_reconciled = 0 OR is_cleared = 1)
);

INSERT INTO transactions_new (
    id, budget_id, account_id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee,
    memo, is_cleared, is_reconciled, pending, source, is_opening_balance, external_id,
    pending_transaction_id, import_hash, import_batch_id, transfer_pair_id, category_id,
    plaid_pfc_primary, plaid_pfc_detailed, user_edited_fields_json, source_deleted_at,
    review_status, suggested_category_id, suggested_payee, ai_confidence, ai_dismissed,
    ai_suggested_at, created_at, updated_at
)
SELECT
    id, budget_id, account_id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee,
    memo, is_cleared, is_reconciled, pending, source, is_opening_balance, external_id,
    pending_transaction_id, import_hash, import_batch_id, transfer_pair_id, category_id,
    plaid_pfc_primary, plaid_pfc_detailed, user_edited_fields_json, source_deleted_at,
    review_status, suggested_category_id, suggested_payee, ai_confidence, ai_dismissed,
    ai_suggested_at, created_at, updated_at
FROM transactions;

-- transaction_splits has ON DELETE CASCADE referencing transactions; DROP TABLE implicitly deletes
-- parent rows (cascading to splits), so stash split rows and restore them after the swap.
CREATE TABLE _transaction_splits_backup AS
SELECT id, transaction_id, category_id, amount_minor, memo, sort_order FROM transaction_splits;

DROP TABLE transactions;
ALTER TABLE transactions_new RENAME TO transactions;

INSERT INTO transaction_splits (id, transaction_id, category_id, amount_minor, memo, sort_order)
SELECT id, transaction_id, category_id, amount_minor, memo, sort_order FROM _transaction_splits_backup;
DROP TABLE _transaction_splits_backup;

CREATE UNIQUE INDEX ux_transactions_account_external ON transactions(account_id, external_id) WHERE external_id IS NOT NULL;
CREATE INDEX idx_transactions_account_date ON transactions(account_id, posted_date);
CREATE INDEX idx_transactions_budget_date ON transactions(budget_id, posted_date);
CREATE INDEX idx_transactions_import_hash ON transactions(import_hash);
CREATE INDEX idx_transactions_transfer_pair ON transactions(transfer_pair_id);
CREATE INDEX idx_transactions_category ON transactions(category_id);
CREATE INDEX idx_transactions_account_import_hash ON transactions(account_id, import_hash);
CREATE INDEX idx_transactions_import_batch ON transactions(import_batch_id);
CREATE INDEX idx_transactions_budget_review ON transactions(budget_id, review_status);
CREATE INDEX idx_transactions_ai_suggestions ON transactions(budget_id, suggested_category_id) WHERE suggested_category_id IS NOT NULL;
CREATE INDEX ix_txn_ext ON transactions(external_id) WHERE external_id IS NOT NULL;
CREATE INDEX ix_txn_pending_txn ON transactions(pending_transaction_id) WHERE pending_transaction_id IS NOT NULL;
CREATE INDEX ix_txn_manual_amt ON transactions(account_id, amount_minor) WHERE source = 'manual' AND is_opening_balance = 0 AND pending = 0 AND source_deleted_at IS NULL;
CREATE INDEX ix_txn_b_date_id_live ON transactions(budget_id, posted_date DESC, id DESC) WHERE source_deleted_at IS NULL;
CREATE INDEX ix_txn_b_rev_live ON transactions(budget_id, review_status) WHERE source_deleted_at IS NULL;
CREATE INDEX ix_txn_bal_cov ON transactions(account_id, amount_minor) WHERE source_deleted_at IS NULL AND pending = 0;
