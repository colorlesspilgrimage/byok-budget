-- M1 ledger & envelope budget schema (docs/ACCOUNTING.md, docs/IMPLEMENTATION_PLAN.md §4).

ALTER TABLE budgets ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE budgets ADD COLUMN epoch_month TEXT;

CREATE TABLE accounts (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    type TEXT NOT NULL CHECK (type IN ('checking', 'savings', 'cash', 'credit_card', 'loan', 'other_asset')),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    mask TEXT,
    currency_code TEXT NOT NULL,
    starting_balance_minor INTEGER NOT NULL DEFAULT 0,
    starting_balance_date TEXT NOT NULL,
    is_closed INTEGER NOT NULL DEFAULT 0 CHECK (is_closed IN (0, 1)),
    include_in_budget INTEGER NOT NULL DEFAULT 1 CHECK (include_in_budget IN (0, 1)),
    plaid_account_id TEXT UNIQUE,
    plaid_item_id TEXT,
    plaid_balance_current_minor INTEGER,
    plaid_balance_updated_at TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_accounts_budget ON accounts(budget_id);

CREATE TABLE category_groups (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_archived INTEGER NOT NULL DEFAULT 0 CHECK (is_archived IN (0, 1))
);
CREATE INDEX idx_category_groups_budget ON category_groups(budget_id);

CREATE TABLE categories (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    group_id TEXT NOT NULL REFERENCES category_groups(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    is_income INTEGER NOT NULL DEFAULT 0 CHECK (is_income IN (0, 1)),
    is_credit_card_payment INTEGER NOT NULL DEFAULT 0 CHECK (is_credit_card_payment IN (0, 1)),
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_archived INTEGER NOT NULL DEFAULT 0 CHECK (is_archived IN (0, 1)),
    CHECK (NOT (is_income = 1 AND is_credit_card_payment = 1)),
    CHECK ((is_credit_card_payment = 1 AND account_id IS NOT NULL) OR is_credit_card_payment = 0)
);
CREATE INDEX idx_categories_budget ON categories(budget_id);
CREATE INDEX idx_categories_group ON categories(group_id);
CREATE UNIQUE INDEX one_cc_payment_cat_per_acct ON categories(account_id) WHERE is_credit_card_payment = 1;

CREATE TABLE payees (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    display_name TEXT NOT NULL CHECK (length(trim(display_name)) > 0),
    normalized_name TEXT NOT NULL,
    default_category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
    UNIQUE (budget_id, normalized_name)
);

CREATE TABLE transactions (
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
    source TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'csv', 'plaid')),
    is_opening_balance INTEGER NOT NULL DEFAULT 0 CHECK (is_opening_balance IN (0, 1)),
    external_id TEXT,
    pending_transaction_id TEXT,
    import_hash TEXT,
    transfer_pair_id TEXT,
    category_id TEXT REFERENCES categories(id),
    plaid_pfc_primary TEXT,
    plaid_pfc_detailed TEXT,
    user_edited_fields_json TEXT NOT NULL DEFAULT '[]',
    source_deleted_at TEXT,
    review_status TEXT NOT NULL DEFAULT 'ok' CHECK (review_status IN ('ok', 'needs_review', 'ai_suggested')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (is_reconciled = 0 OR is_cleared = 1)
);
CREATE UNIQUE INDEX ux_transactions_account_external ON transactions(account_id, external_id) WHERE external_id IS NOT NULL;
CREATE INDEX idx_transactions_account_date ON transactions(account_id, posted_date);
CREATE INDEX idx_transactions_budget_date ON transactions(budget_id, posted_date);
CREATE INDEX idx_transactions_import_hash ON transactions(import_hash);
CREATE INDEX idx_transactions_transfer_pair ON transactions(transfer_pair_id);
CREATE INDEX idx_transactions_category ON transactions(category_id);

CREATE TABLE transaction_splits (
    id TEXT PRIMARY KEY,
    transaction_id TEXT NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    category_id TEXT REFERENCES categories(id),
    amount_minor INTEGER NOT NULL,
    memo TEXT NOT NULL DEFAULT '',
    sort_order INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_splits_transaction ON transaction_splits(transaction_id);
CREATE INDEX idx_splits_category ON transaction_splits(category_id);

CREATE TABLE budget_months (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    month TEXT NOT NULL,
    income_held_minor INTEGER DEFAULT NULL CHECK (income_held_minor IS NULL OR income_held_minor >= 0),
    notes TEXT NOT NULL DEFAULT '',
    UNIQUE (budget_id, month)
);

CREATE TABLE budget_allocations (
    budget_month_id TEXT NOT NULL REFERENCES budget_months(id) ON DELETE CASCADE,
    category_id TEXT NOT NULL REFERENCES categories(id) ON DELETE CASCADE,
    budgeted_minor INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (budget_month_id, category_id)
);
CREATE INDEX idx_allocations_category ON budget_allocations(category_id);

CREATE TABLE budget_month_category_cache (
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    month TEXT NOT NULL,
    category_id TEXT NOT NULL,
    carry_in_minor INTEGER NOT NULL,
    budgeted_minor INTEGER NOT NULL,
    activity_minor INTEGER NOT NULL,
    available_minor INTEGER NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (budget_id, month, category_id)
);

CREATE TABLE budget_month_summary_cache (
    budget_id TEXT NOT NULL,
    month TEXT NOT NULL,
    rta_minor INTEGER NOT NULL,
    cash_in_minor INTEGER NOT NULL,
    total_budgeted_minor INTEGER NOT NULL,
    prior_overspend_deduction_minor INTEGER NOT NULL,
    held_minor INTEGER NOT NULL,
    activity_total_minor INTEGER NOT NULL,
    overspent_total_minor INTEGER NOT NULL,
    cash_total_minor INTEGER NOT NULL,
    overspending_policy TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (budget_id, month)
);

CREATE TABLE change_batches (
    id TEXT PRIMARY KEY,
    budget_id TEXT NOT NULL REFERENCES budgets(id) ON DELETE CASCADE,
    description TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('user', 'rule', 'ai_proposal', 'plaid_sync', 'import', 'system')),
    inverse_json TEXT NOT NULL,
    applied_at TEXT NOT NULL,
    undone_at TEXT,
    base_revision INTEGER NOT NULL,
    applied_revision INTEGER NOT NULL
);
CREATE INDEX idx_change_batches_budget ON change_batches(budget_id, applied_at DESC);
