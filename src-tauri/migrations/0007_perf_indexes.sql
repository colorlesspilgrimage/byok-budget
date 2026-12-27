-- Audit performance indexes and removal of unused budget cache tables.
CREATE INDEX IF NOT EXISTS ix_txn_ext ON transactions(external_id) WHERE external_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS ix_txn_pending_txn ON transactions(pending_transaction_id) WHERE pending_transaction_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS ix_txn_manual_amt ON transactions(account_id, amount_minor) WHERE source = 'manual' AND is_opening_balance = 0 AND pending = 0 AND source_deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS ix_txn_b_date_id_live ON transactions(budget_id, posted_date DESC, id DESC) WHERE source_deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS ix_txn_b_rev_live ON transactions(budget_id, review_status) WHERE source_deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS ix_txn_bal_cov ON transactions(account_id, amount_minor) WHERE source_deleted_at IS NULL AND pending = 0;
CREATE INDEX IF NOT EXISTS ix_change_batches_budget_rev ON change_batches(budget_id, applied_revision DESC);

DROP TABLE IF EXISTS budget_month_category_cache;
DROP TABLE IF EXISTS budget_month_summary_cache;
