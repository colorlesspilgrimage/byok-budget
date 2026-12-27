-- M5: Plaid bank sync, PFC mappings, and savings goals.
-- SECURITY: Plaid secret and access tokens NEVER live in SQLite — only in OS keychain / SecretStore.

CREATE TABLE plaid_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    environment TEXT NOT NULL DEFAULT 'sandbox' CHECK (environment IN ('sandbox', 'production')),
    client_id TEXT,
    client_name TEXT NOT NULL DEFAULT 'byok-budget',
    country_codes_json TEXT NOT NULL DEFAULT '["US","CA"]',
    days_requested INTEGER NOT NULL DEFAULT 365,
    auto_sync_enabled INTEGER NOT NULL DEFAULT 1,
    sync_interval_minutes INTEGER NOT NULL DEFAULT 60,
    learn_pfc_mappings INTEGER NOT NULL DEFAULT 1,
    use_plaid_recurring INTEGER NOT NULL DEFAULT 0,
    auto_ai_on_sync INTEGER NOT NULL DEFAULT 0,
    last_auto_sync_at TEXT,
    updated_at TEXT
);
INSERT INTO plaid_settings (id) VALUES (1);

CREATE TABLE plaid_items (
    item_id TEXT PRIMARY KEY,
    environment TEXT NOT NULL CHECK (environment IN ('sandbox', 'production')),
    institution_id TEXT,
    institution_name TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'needs_reauth', 'error', 'removed')),
    consent_expiration_time TEXT,
    transactions_cursor TEXT,
    transactions_update_status TEXT,
    last_sync_at TEXT,
    last_successful_update TEXT,
    last_error_code TEXT,
    last_error_message TEXT,
    consecutive_errors INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE plaid_accounts (
    plaid_account_id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL REFERENCES plaid_items(item_id) ON DELETE CASCADE,
    name TEXT,
    official_name TEXT,
    mask TEXT,
    type TEXT,
    subtype TEXT,
    current_balance_minor INTEGER,
    available_balance_minor INTEGER,
    iso_currency_code TEXT,
    linked_local_account_id TEXT,
    tracking_mode TEXT NOT NULL DEFAULT 'budget' CHECK (tracking_mode IN ('budget', 'off_budget', 'ignored')),
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_plaid_accounts_item ON plaid_accounts(item_id);

CREATE TABLE plaid_link_sessions (
    id TEXT PRIMARY KEY,
    link_token TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('new', 'update')),
    environment TEXT NOT NULL CHECK (environment IN ('sandbox', 'production')),
    item_id TEXT,
    item_ids_json TEXT NOT NULL DEFAULT '[]',
    hosted_link_url TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'waiting' CHECK (status IN ('waiting', 'completed', 'exited', 'expired', 'cancelled', 'error')),
    status_message TEXT,
    expires_at TEXT NOT NULL,
    finished_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_plaid_link_sessions_status_expires ON plaid_link_sessions(status, expires_at);

CREATE TABLE plaid_category_mappings (
    pfc_primary TEXT NOT NULL,
    pfc_detailed TEXT NOT NULL DEFAULT '',
    category_id TEXT NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
    source TEXT NOT NULL DEFAULT 'user' CHECK (source IN ('user', 'seed')),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (pfc_primary, pfc_detailed)
);

CREATE TABLE savings_goals (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    category_id TEXT NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    target_minor INTEGER NOT NULL,
    target_date TEXT,
    is_archived INTEGER NOT NULL DEFAULT 0 CHECK (is_archived IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_savings_goals_budget_cat ON savings_goals(budget_id, category_id);
