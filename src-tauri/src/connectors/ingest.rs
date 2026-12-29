//! Shared bank-connector transaction ingestion core.
//!
//! Both Plaid (`plaid/sync.rs`) and SimpleFIN (`simplefin/sync.rs`) normalize their provider
//! payloads into [`IncomingBankTxn`] and call the canonical row upsert/diff helpers here.
//! Provider-only behavior (Plaid delta cursors/PFC/tombstones/pending-transaction links,
//! SimpleFIN pending filter/account snapshot heuristic pending merges) stays in the connector
//! modules and is selected through explicit policy structs.

use std::collections::HashSet;

use chrono::Utc;
use sqlx::Row;

use crate::connectors::sync::{edited_set, find_manual_duplicate_tx, LocalAccountInfo};
use crate::db::undo::Recorder;
use crate::ledger::categories::find_uncategorized_category_tx;
use crate::ledger::payees::{normalize_payee, upsert_payee_tx};
use crate::ledger::{new_id, now_iso, LedgerError};
use crate::rules::service::ImportCategorizer;
use crate::rules::RuleSubject;

/// Error combining SQL and ledger-helper failures while preserving the caller's original
/// `sqlx::Error` vs `LedgerError` classification.
#[derive(Debug)]
pub enum IngestError {
    Sqlx(sqlx::Error),
    Ledger(LedgerError),
}

impl From<sqlx::Error> for IngestError {
    fn from(e: sqlx::Error) -> Self {
        Self::Sqlx(e)
    }
}

impl From<LedgerError> for IngestError {
    fn from(e: LedgerError) -> Self {
        Self::Ledger(e)
    }
}

impl std::fmt::Display for IngestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlx(e) => write!(f, "{e}"),
            Self::Ledger(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for IngestError {}

/// Provider identity for the `transactions.source` column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankSource {
    Plaid,
    SimpleFin,
}

impl BankSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plaid => "plaid",
            Self::SimpleFin => "simplefin",
        }
    }
}

/// Normalized incoming row shared by both bank connectors.
///
/// Field mapping:
/// - Plaid: `external_id = transaction_id`, `posted_date = date`, `amount_minor` from
///   `plaid_amount_to_minor` (sign-flipped, integer minor units), `payee_display =
///   merchant_name || name`, `raw_payee = name`, `memo = original_description` when it differs
///   from `name` else `""`, `pending = pending`, `pending_transaction_id` as-is, PFC from
///   `personal_finance_category`, `resolved_category_id` from rules then user PFC mapping.
/// - SimpleFIN: `external_id = id`, `posted_date = transaction_date` (posted/transacted/today),
///   `amount_minor = decimal_cents_rounded(amount)`, `payee_display = trimmed description ||
///   "Unknown"`, `raw_payee = description`, `memo = ""`, `pending = is_pending()`,
///   `pending_transaction_id = None`, PFC = `None`, `resolved_category_id` from rules.
///
/// `resolved_category_id = None` means "unmapped": callers/inserts fall back to
/// `uncategorized_category_id` and `needs_review`.
#[derive(Debug, Clone)]
pub struct IncomingBankTxn {
    pub external_id: String,
    pub account_id: String,
    pub budget_id: String,
    pub posted_date: String,
    pub amount_minor: i64,
    pub payee_display: String,
    pub raw_payee: String,
    pub memo: String,
    pub pending: bool,
    pub pending_transaction_id: Option<String>,
    pub pfc_primary: Option<String>,
    pub pfc_detailed: Option<String>,
    pub resolved_category_id: Option<String>,
    pub uncategorized_category_id: String,
}

/// Existing `transactions` row columns needed by the shared update/diff/merge logic.
#[derive(Debug, Clone)]
pub struct ExistingBankTxn {
    pub id: String,
    pub posted_date: String,
    pub amount_minor: i64,
    pub payee_id: Option<String>,
    pub raw_payee: String,
    pub normalized_payee: Option<String>,
    pub memo: String,
    pub category_id: Option<String>,
    pub pending: i64,
    pub is_cleared: i64,
    pub is_reconciled: i64,
    pub user_edited_fields_json: String,
    pub review_status: String,
    pub pfc_primary: Option<String>,
    pub pfc_detailed: Option<String>,
    pub pending_transaction_id: Option<String>,
    pub source_deleted_at: Option<String>,
    pub split_count: i64,
}

const EXISTING_COLS: &str = "t.id, t.posted_date, t.amount_minor, t.payee_id, t.raw_payee, \
     t.normalized_payee, t.memo, t.category_id, t.pending, t.is_cleared, t.is_reconciled, \
     t.user_edited_fields_json, t.review_status, t.plaid_pfc_primary, t.plaid_pfc_detailed, \
     t.pending_transaction_id, t.source_deleted_at, \
     (SELECT COUNT(*) FROM transaction_splits s WHERE s.transaction_id = t.id) AS split_count";

fn existing_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<ExistingBankTxn, sqlx::Error> {
    Ok(ExistingBankTxn {
        id: row.try_get("id")?,
        posted_date: row.try_get("posted_date")?,
        amount_minor: row.try_get("amount_minor")?,
        payee_id: row.try_get("payee_id")?,
        raw_payee: row.try_get("raw_payee")?,
        normalized_payee: row.try_get("normalized_payee")?,
        memo: row.try_get("memo")?,
        category_id: row.try_get("category_id")?,
        pending: row.try_get("pending")?,
        is_cleared: row.try_get("is_cleared")?,
        is_reconciled: row.try_get("is_reconciled")?,
        user_edited_fields_json: row.try_get("user_edited_fields_json")?,
        review_status: row.try_get("review_status")?,
        pfc_primary: row.try_get("plaid_pfc_primary")?,
        pfc_detailed: row.try_get("plaid_pfc_detailed")?,
        pending_transaction_id: row.try_get("pending_transaction_id")?,
        source_deleted_at: row.try_get("source_deleted_at")?,
        split_count: row.try_get("split_count")?,
    })
}

/// Look up the row for `(account_id, external_id)` (unique partial index `ux_transactions_account_external`).
pub async fn find_bank_txn_by_external_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    external_id: &str,
) -> Result<Option<ExistingBankTxn>, sqlx::Error> {
    let sql = format!(
        "SELECT {EXISTING_COLS} FROM transactions t WHERE t.account_id = ?1 AND t.external_id = ?2"
    );
    let row = sqlx::query(&sql)
        .bind(account_id)
        .bind(external_id)
        .fetch_optional(&mut **tx)
        .await?;
    row.as_ref().map(existing_from_row).transpose()
}

/// Plaid pending->posted link lookup: match a pending row by the old pending transaction id.
pub async fn find_plaid_pending_txn_for_merge_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    pending_transaction_id: &str,
) -> Result<Option<ExistingBankTxn>, sqlx::Error> {
    let sql = format!(
        "SELECT {EXISTING_COLS} FROM transactions t \
         WHERE t.account_id = ?1 AND (t.external_id = ?2 OR t.pending_transaction_id = ?2) \
         AND t.pending = 1 ORDER BY t.created_at ASC LIMIT 1"
    );
    let row = sqlx::query(&sql)
        .bind(account_id)
        .bind(pending_transaction_id)
        .fetch_optional(&mut **tx)
        .await?;
    row.as_ref().map(existing_from_row).transpose()
}

/// SimpleFIN pending->posted heuristic lookup: same account/amount within ±3 days.
pub async fn find_simplefin_pending_txn_for_merge_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    amount_minor: i64,
    posted_date: &str,
) -> Result<Option<ExistingBankTxn>, sqlx::Error> {
    let sql = format!(
        "SELECT {EXISTING_COLS} FROM transactions t \
         WHERE t.account_id = ?1 AND t.source = 'simplefin' AND t.pending = 1 \
         AND t.amount_minor = ?2 \
         AND ABS(julianday(t.posted_date) - julianday(?3)) <= 3 \
         ORDER BY t.created_at ASC LIMIT 1"
    );
    let row = sqlx::query(&sql)
        .bind(account_id)
        .bind(amount_minor)
        .bind(posted_date)
        .fetch_optional(&mut **tx)
        .await?;
    row.as_ref().map(existing_from_row).transpose()
}

/// Provider policy for updating an existing row (matched by external id).
#[derive(Debug, Clone, Copy)]
pub struct IngestPolicy {
    pub source: BankSource,
    /// Reject incoming date/amount changes on reconciled rows instead of only flagging review.
    pub lock_reconciled_fields: bool,
    /// Compare incoming date (Plaid) vs current stored date (SimpleFIN) on reconciled rows.
    pub reconcile_compare_incoming_date: bool,
    /// Preserve existing `review_status` when category/splits are user-edited and mapped.
    pub preserve_review_for_protected_category: bool,
    /// Mark review `ok` when a previously unmapped row resolves via rules/PFC.
    pub mark_ok_when_newly_resolved: bool,
    /// Rewrite `raw_payee` / `normalized_payee` on updates.
    pub refresh_payee_columns: bool,
    /// Update `is_cleared` (SimpleFIN tracks pending/posting transitions).
    pub update_cleared: bool,
    /// Clear provider PFC columns on update (SimpleFIN owns no PFC) and treat stale PFC as a change.
    pub clear_pfc_on_update: bool,
    /// Skip the UPDATE statement when computed fields match the existing row.
    pub skip_unchanged_update: bool,
    /// Force `review_status = ok` on reconciled rows unless a conflict flagged `needs_review`.
    pub reconciled_forces_ok_review: bool,
}

/// Provider policy for merging a posted arrival into a matched pending row.
#[derive(Debug, Clone, Copy)]
pub struct PendingMergePolicy {
    /// Protect `/ update` category for user-edited category OR splits edits (SimpleFIN).
    pub protect_category_when_edited_or_splits: bool,
    /// Refresh payee/normalized payee on the pending row (SimpleFIN).
    pub refresh_payee_on_merge: bool,
    /// Rewrite memo on the pending row (SimpleFIN).
    pub update_memo_on_merge: bool,
    /// Keep the local amount and flag review when splits exist (SimpleFIN).
    pub revert_amount_on_split_conflict: bool,
    /// Clear provider PFC columns (SimpleFIN).
    pub clear_pfc: bool,
    /// Clear `source_deleted_at` (Plaid revives tombstoned pending rows).
    pub reset_source_deleted: bool,
    /// Write `pending_transaction_id` from the posted arrival (Plaid).
    pub set_pending_transaction_id: bool,
    /// Fall back to today when the computed date is empty (SimpleFIN).
    pub date_fallback_today: bool,
}

/// Plan for updating an existing row, derived purely from existing + incoming state.
#[derive(Debug, Clone)]
pub struct BankTxnPlan {
    pub posted_date: String,
    pub amount_minor: i64,
    pub refresh_payee: bool,
    pub raw_payee: String,
    pub normalized_payee: Option<String>,
    pub memo: String,
    pub category_id: Option<String>,
    pub review_status: String,
    pub pending: i64,
    pub is_cleared: i64,
    pub pfc_primary: Option<String>,
    pub pfc_detailed: Option<String>,
    pub changed_without_payee: bool,
}

/// Pure update/diff/field-mask planning shared by both connectors.
pub fn plan_bank_txn_update(
    existing: &ExistingBankTxn,
    incoming: &IncomingBankTxn,
    policy: &IngestPolicy,
) -> BankTxnPlan {
    let edited = edited_set(&existing.user_edited_fields_json);
    let edited_has = |field: &str| edited.iter().any(|x| x == field);
    let cur_date = existing.posted_date.clone();
    let cur_amount = existing.amount_minor;
    let mut next_date = if edited_has("posted_date") {
        cur_date.clone()
    } else {
        incoming.posted_date.clone()
    };
    let mut next_amount = if edited_has("amount_minor") {
        cur_amount
    } else {
        incoming.amount_minor
    };

    let category_user_edited = edited_has("category_id");
    let splits_edited = edited_has("splits");
    let cur_is_mapped = existing
        .category_id
        .as_deref()
        .is_some_and(|c| c != incoming.uncategorized_category_id.as_str() || category_user_edited);
    let mut review_status = if cur_is_mapped {
        "ok".to_string()
    } else {
        "needs_review".to_string()
    };

    let protected_category =
        category_user_edited || splits_edited || (existing.category_id.is_some() && cur_is_mapped);
    let next_category = if protected_category {
        if policy.preserve_review_for_protected_category
            && (category_user_edited || splits_edited)
            && cur_is_mapped
        {
            review_status = existing.review_status.clone();
        }
        existing.category_id.clone()
    } else {
        if policy.mark_ok_when_newly_resolved && incoming.resolved_category_id.is_some() {
            review_status = "ok".to_string();
        }
        Some(
            incoming
                .resolved_category_id
                .clone()
                .unwrap_or_else(|| incoming.uncategorized_category_id.clone()),
        )
    };
    let next_is_mapped = next_category
        .as_deref()
        .is_some_and(|c| c != incoming.uncategorized_category_id.as_str() || category_user_edited);

    // Splits must keep summing to the transaction amount.
    if existing.split_count > 0 && next_amount != cur_amount {
        next_amount = cur_amount;
        review_status = "needs_review".to_string();
    }

    if existing.is_reconciled == 1 {
        let date_conflict = if policy.reconcile_compare_incoming_date {
            next_date != incoming.posted_date
        } else {
            next_date != cur_date
        };
        if next_amount != cur_amount || date_conflict {
            if policy.lock_reconciled_fields {
                next_amount = cur_amount;
                next_date = cur_date.clone();
            }
            review_status = "needs_review".to_string();
        }
    }
    if !next_is_mapped && existing.is_reconciled == 0 && existing.split_count == 0 {
        review_status = "needs_review".to_string();
    }
    if policy.reconciled_forces_ok_review && existing.is_reconciled == 1 {
        if review_status != "needs_review" {
            review_status = "ok".to_string();
        }
    }

    let refresh_payee = !edited_has("payee_id");
    let raw_payee = if policy.refresh_payee_columns {
        incoming.raw_payee.clone()
    } else {
        existing.raw_payee.clone()
    };
    let normalized_payee = if policy.refresh_payee_columns {
        if edited_has("payee_id") {
            existing.normalized_payee.clone()
        } else {
            Some(normalize_payee(&incoming.payee_display))
        }
    } else {
        existing.normalized_payee.clone()
    };
    let memo = if edited_has("memo") {
        existing.memo.clone()
    } else {
        incoming.memo.clone()
    };
    let pfc_primary = if policy.clear_pfc_on_update {
        None
    } else {
        incoming
            .pfc_primary
            .clone()
            .or_else(|| existing.pfc_primary.clone())
    };
    let pfc_detailed = if policy.clear_pfc_on_update {
        None
    } else {
        incoming
            .pfc_detailed
            .clone()
            .or_else(|| existing.pfc_detailed.clone())
    };
    let pending = if incoming.pending { 1 } else { 0 };
    let is_cleared = if policy.update_cleared {
        if incoming.pending {
            existing.is_cleared
        } else {
            1
        }
    } else {
        existing.is_cleared
    };

    let stale_pfc = policy.clear_pfc_on_update
        && (existing.pfc_primary.is_some() || existing.pfc_detailed.is_some());
    let changed_without_payee = next_date != cur_date
        || next_amount != cur_amount
        || raw_payee != existing.raw_payee
        || normalized_payee != existing.normalized_payee
        || memo != existing.memo
        || next_category != existing.category_id
        || pending != existing.pending
        || is_cleared != existing.is_cleared
        || review_status != existing.review_status
        || stale_pfc;

    BankTxnPlan {
        posted_date: next_date,
        amount_minor: next_amount,
        refresh_payee,
        raw_payee,
        normalized_payee,
        memo,
        category_id: next_category,
        review_status,
        pending,
        is_cleared,
        pfc_primary,
        pfc_detailed,
        changed_without_payee,
    }
}

/// Result of updating an existing row.
#[derive(Debug, Clone)]
pub struct UpdateOutcome {
    pub updated: bool,
    pub review_status: String,
    pub pending_to_posted: bool,
}

/// Result of inserting a new row.
#[derive(Debug, Clone)]
pub struct InsertOutcome {
    pub id: String,
    pub initial_needs_review: bool,
    pub final_review_status: String,
    pub possible_manual_duplicate: bool,
}

/// Update an existing transaction row using the shared diff/field-protection plan.
pub async fn update_bank_txn_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    existing: &ExistingBankTxn,
    incoming: &IncomingBankTxn,
    policy: &IngestPolicy,
) -> Result<UpdateOutcome, IngestError> {
    let plan = plan_bank_txn_update(existing, incoming, policy);
    let next_payee = if plan.refresh_payee {
        upsert_payee_tx(
            tx,
            &incoming.budget_id,
            &incoming.payee_display,
            &mut Recorder::new(),
        )
        .await?
    } else {
        existing.payee_id.clone()
    };
    let changed = plan.changed_without_payee || next_payee != existing.payee_id;
    if policy.skip_unchanged_update && !changed {
        return Ok(UpdateOutcome {
            updated: false,
            review_status: plan.review_status,
            pending_to_posted: false,
        });
    }
    let now = now_iso();
    sqlx::query(
        "UPDATE transactions SET posted_date = ?2, amount_minor = ?3, payee_id = ?4, \
         raw_payee = ?5, normalized_payee = ?6, memo = ?7, category_id = ?8, pending = ?9, \
         is_cleared = ?10, plaid_pfc_primary = ?11, plaid_pfc_detailed = ?12, \
         review_status = ?13, updated_at = ?14 WHERE id = ?1",
    )
    .bind(&existing.id)
    .bind(&plan.posted_date)
    .bind(plan.amount_minor)
    .bind(&next_payee)
    .bind(&plan.raw_payee)
    .bind(&plan.normalized_payee)
    .bind(&plan.memo)
    .bind(&plan.category_id)
    .bind(plan.pending)
    .bind(plan.is_cleared)
    .bind(&plan.pfc_primary)
    .bind(&plan.pfc_detailed)
    .bind(&plan.review_status)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(UpdateOutcome {
        updated: true,
        pending_to_posted: existing.pending == 1 && plan.pending == 0,
        review_status: plan.review_status,
    })
}

/// Merge a posted arrival into a matched pending row in place.
pub async fn merge_pending_bank_txn_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    existing: &ExistingBankTxn,
    incoming: &IncomingBankTxn,
    policy: &PendingMergePolicy,
) -> Result<UpdateOutcome, IngestError> {
    let edited: HashSet<String> = edited_set(&existing.user_edited_fields_json);
    let edited_has = |field: &str| edited.iter().any(|x| x == field);
    let cur_date = existing.posted_date.clone();
    let cur_amount = existing.amount_minor;
    let mut next_date = if edited_has("posted_date") {
        cur_date.clone()
    } else {
        incoming.posted_date.clone()
    };
    if policy.date_fallback_today && next_date.is_empty() {
        next_date = today_utc_date();
    }
    let mut next_amount = if edited_has("amount_minor") {
        cur_amount
    } else {
        incoming.amount_minor
    };

    let category_user_edited = edited_has("category_id");
    let splits_edited = edited_has("splits");
    let cur_is_mapped = existing
        .category_id
        .as_deref()
        .is_some_and(|c| c != incoming.uncategorized_category_id.as_str() || category_user_edited);
    let mut review_status = if cur_is_mapped {
        "ok".to_string()
    } else {
        "needs_review".to_string()
    };
    let protect = cur_is_mapped
        || (policy.protect_category_when_edited_or_splits
            && (category_user_edited || splits_edited));
    let next_category = if protect {
        existing.category_id.clone()
    } else {
        let mapped = incoming.resolved_category_id.is_some();
        review_status = if mapped {
            "ok".to_string()
        } else {
            "needs_review".to_string()
        };
        Some(
            incoming
                .resolved_category_id
                .clone()
                .unwrap_or_else(|| incoming.uncategorized_category_id.clone()),
        )
    };
    if policy.revert_amount_on_split_conflict
        && existing.split_count > 0
        && next_amount != cur_amount
    {
        next_amount = cur_amount;
        review_status = "needs_review".to_string();
    }

    let next_payee = if policy.refresh_payee_on_merge && !edited_has("payee_id") {
        upsert_payee_tx(
            tx,
            &incoming.budget_id,
            &incoming.payee_display,
            &mut Recorder::new(),
        )
        .await?
    } else {
        existing.payee_id.clone()
    };
    let next_norm = if policy.refresh_payee_on_merge {
        if edited_has("payee_id") {
            existing.normalized_payee.clone()
        } else {
            Some(normalize_payee(&incoming.payee_display))
        }
    } else {
        existing.normalized_payee.clone()
    };
    let next_memo = if policy.update_memo_on_merge {
        if edited_has("memo") {
            existing.memo.clone()
        } else {
            incoming.memo.clone()
        }
    } else {
        existing.memo.clone()
    };
    let pfc_primary = if policy.clear_pfc {
        None
    } else {
        incoming.pfc_primary.clone()
    };
    let pfc_detailed = if policy.clear_pfc {
        None
    } else {
        incoming.pfc_detailed.clone()
    };
    let next_pending_tx_id = if policy.set_pending_transaction_id {
        incoming.pending_transaction_id.clone()
    } else {
        existing.pending_transaction_id.clone()
    };
    let next_deleted = if policy.reset_source_deleted {
        None
    } else {
        existing.source_deleted_at.clone()
    };
    let now = now_iso();
    sqlx::query(
        "UPDATE transactions SET external_id = ?2, pending_transaction_id = ?3, pending = 0, \
         is_cleared = 1, posted_date = ?4, amount_minor = ?5, payee_id = ?6, raw_payee = ?7, \
         normalized_payee = ?8, memo = ?9, category_id = ?10, review_status = ?11, \
         plaid_pfc_primary = ?12, plaid_pfc_detailed = ?13, source_deleted_at = ?14, \
         updated_at = ?15 WHERE id = ?1",
    )
    .bind(&existing.id)
    .bind(&incoming.external_id)
    .bind(&next_pending_tx_id)
    .bind(&next_date)
    .bind(next_amount)
    .bind(&next_payee)
    .bind(&incoming.raw_payee)
    .bind(&next_norm)
    .bind(&next_memo)
    .bind(&next_category)
    .bind(&review_status)
    .bind(&pfc_primary)
    .bind(&pfc_detailed)
    .bind(&next_deleted)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(UpdateOutcome {
        updated: true,
        review_status,
        pending_to_posted: existing.pending == 1,
    })
}

/// Insert a brand-new canonical transaction row (plus payee upsert and manual-dup flagging).
pub async fn insert_bank_txn_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    incoming: &IncomingBankTxn,
    policy: &IngestPolicy,
) -> Result<InsertOutcome, IngestError> {
    let payee_id = upsert_payee_tx(
        tx,
        &incoming.budget_id,
        &incoming.payee_display,
        &mut Recorder::new(),
    )
    .await?;
    let norm_payee = normalize_payee(&incoming.payee_display);
    let initial_needs_review = incoming.resolved_category_id.is_none();
    let mut final_review = if initial_needs_review {
        "needs_review".to_string()
    } else {
        "ok".to_string()
    };
    let mut possible_manual_duplicate = false;
    if !incoming.pending
        && find_manual_duplicate_tx(
            tx,
            &incoming.account_id,
            &incoming.posted_date,
            incoming.amount_minor,
        )
        .await?
    {
        final_review = "needs_review".to_string();
        possible_manual_duplicate = true;
    }
    let category_id = incoming
        .resolved_category_id
        .clone()
        .unwrap_or_else(|| incoming.uncategorized_category_id.clone());
    let id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, payee_id, \
         raw_payee, normalized_payee, memo, is_cleared, pending, source, is_opening_balance, \
         external_id, pending_transaction_id, category_id, plaid_pfc_primary, \
         plaid_pfc_detailed, user_edited_fields_json, review_status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, ?13, ?14, ?15, ?16, ?17, \
         '[]', ?18, ?19, ?19)",
    )
    .bind(&id)
    .bind(&incoming.budget_id)
    .bind(&incoming.account_id)
    .bind(&incoming.posted_date)
    .bind(incoming.amount_minor)
    .bind(&payee_id)
    .bind(&incoming.raw_payee)
    .bind(&norm_payee)
    .bind(&incoming.memo)
    .bind(if incoming.pending { 0i64 } else { 1i64 })
    .bind(if incoming.pending { 1i64 } else { 0i64 })
    .bind(policy.source.as_str())
    .bind(&incoming.external_id)
    .bind(&incoming.pending_transaction_id)
    .bind(&category_id)
    .bind(&incoming.pfc_primary)
    .bind(&incoming.pfc_detailed)
    .bind(&final_review)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(InsertOutcome {
        id,
        initial_needs_review,
        final_review_status: final_review,
        possible_manual_duplicate,
    })
}

/// Delete a transaction row and its split rows (explicit split delete mirrors ingest policy).
pub async fn delete_transaction_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    transaction_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM transaction_splits WHERE transaction_id = ?1")
        .bind(transaction_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM transactions WHERE id = ?1")
        .bind(transaction_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Ensure the budget's built-in Uncategorized category exists and return its id.
pub async fn uncategorized_category_id_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<String, IngestError> {
    Ok(
        find_uncategorized_category_tx(tx, budget_id, &mut Recorder::new())
            .await?
            .id,
    )
}

/// True when a category may be applied to an account of `account_type`.
pub fn category_allowed(cat: &ImportCategorizer, account_type: &str, category_id: &str) -> bool {
    match cat.cat_flags.get(category_id) {
        Some((is_inc, is_ccp)) => {
            *is_ccp == 0 && (*is_inc == 0 || crate::ledger::is_cash_account_type(account_type))
        }
        None => false,
    }
}

/// Rule-match fallback shared by both connectors. `memo` is the Plaid normalized original
/// description or `""` for SimpleFIN.
pub fn resolve_rule_category(
    la: &LocalAccountInfo,
    payee_display: &str,
    raw_payee: &str,
    memo: &str,
    amount_minor: i64,
    cat: &ImportCategorizer,
) -> Option<String> {
    let subj = RuleSubject {
        payee_display: payee_display.to_string(),
        raw_payee: raw_payee.to_string(),
        memo: memo.to_string(),
        amount_minor,
        account_id: la.id.clone(),
        account_type: la.account_type.clone(),
    };
    for rule in &cat.rules {
        if !rule.matches(&subj) {
            continue;
        }
        if let Some(cid) = rule.actions.category_id.as_deref() {
            if category_allowed(cat, &la.account_type, cid) {
                return Some(cid.to_string());
            }
        }
    }
    None
}

/// UTC date in `YYYY-MM-DD` used for SimpleFIN date fallbacks and account creation dates.
pub fn today_utc_date() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plaid_policy() -> IngestPolicy {
        IngestPolicy {
            source: BankSource::Plaid,
            lock_reconciled_fields: false,
            reconcile_compare_incoming_date: true,
            preserve_review_for_protected_category: false,
            mark_ok_when_newly_resolved: false,
            refresh_payee_columns: false,
            update_cleared: false,
            clear_pfc_on_update: false,
            skip_unchanged_update: false,
            reconciled_forces_ok_review: true,
        }
    }

    fn simplefin_policy() -> IngestPolicy {
        IngestPolicy {
            source: BankSource::SimpleFin,
            lock_reconciled_fields: true,
            reconcile_compare_incoming_date: false,
            preserve_review_for_protected_category: true,
            mark_ok_when_newly_resolved: true,
            refresh_payee_columns: true,
            update_cleared: true,
            clear_pfc_on_update: true,
            skip_unchanged_update: true,
            reconciled_forces_ok_review: false,
        }
    }

    fn existing() -> ExistingBankTxn {
        ExistingBankTxn {
            id: "tx1".into(),
            posted_date: "2026-01-10".into(),
            amount_minor: -1000,
            payee_id: Some("pay1".into()),
            raw_payee: "Old Raw".into(),
            normalized_payee: Some("old raw".into()),
            memo: "old memo".into(),
            category_id: Some("cat1".into()),
            pending: 0,
            is_cleared: 1,
            is_reconciled: 0,
            user_edited_fields_json: "[]".into(),
            review_status: "ok".into(),
            pfc_primary: Some("OLD_PFC".into()),
            pfc_detailed: None,
            pending_transaction_id: None,
            source_deleted_at: None,
            split_count: 0,
        }
    }

    fn incoming() -> IncomingBankTxn {
        IncomingBankTxn {
            external_id: "ext1".into(),
            account_id: "acct1".into(),
            budget_id: "budget1".into(),
            posted_date: "2026-01-11".into(),
            amount_minor: -2000,
            payee_display: "New Payee".into(),
            raw_payee: "New Raw".into(),
            memo: "new memo".into(),
            pending: false,
            pending_transaction_id: None,
            pfc_primary: Some("NEW_PFC".into()),
            pfc_detailed: Some("NEW_PFC_DETAIL".into()),
            resolved_category_id: Some("cat2".into()),
            uncategorized_category_id: "uncat".into(),
        }
    }

    #[test]
    fn user_edited_amount_and_payee_are_masked_while_untouched_fields_update() {
        let mut ex = existing();
        ex.user_edited_fields_json = r#"["amount_minor","payee_id"]"#.into();
        let plan = plan_bank_txn_update(&ex, &incoming(), &plaid_policy());
        assert_eq!(plan.amount_minor, -1000, "edited amount preserved");
        assert!(!plan.refresh_payee, "edited payee preserved");
        assert_eq!(plan.posted_date, "2026-01-11", "untouched date updates");
        assert_eq!(plan.memo, "new memo", "untouched memo updates");
        assert_eq!(plan.category_id.as_deref(), Some("cat1"));
        assert_eq!(plan.review_status, "ok");
        assert!(plan.changed_without_payee);
    }

    #[test]
    fn simplefin_policy_refreshes_payee_columns_and_clears_pfc() {
        let ex = existing();
        let plan = plan_bank_txn_update(&ex, &incoming(), &simplefin_policy());
        assert!(plan.refresh_payee);
        assert_eq!(plan.raw_payee, "New Raw");
        assert_eq!(plan.normalized_payee.as_deref(), Some("new payee"));
        assert_eq!(plan.pfc_primary, None);
        assert_eq!(plan.pfc_detailed, None);
        assert!(plan.changed_without_payee, "stale PFC counts as a change");
        // Plaid keeps provider PFC and leaves raw/normalized payee untouched on updates.
        let plaid_plan = plan_bank_txn_update(&ex, &incoming(), &plaid_policy());
        assert_eq!(plaid_plan.raw_payee, "Old Raw");
        assert_eq!(plaid_plan.normalized_payee.as_deref(), Some("old raw"));
        assert_eq!(plaid_plan.pfc_primary.as_deref(), Some("NEW_PFC"));
        assert_eq!(plaid_plan.pfc_detailed.as_deref(), Some("NEW_PFC_DETAIL"));
    }

    #[test]
    fn splits_and_reconciled_conflicts_follow_provider_policy() {
        let mut ex = existing();
        ex.split_count = 1;
        ex.is_reconciled = 1;
        let plaid_plan = plan_bank_txn_update(&ex, &incoming(), &plaid_policy());
        assert_eq!(
            plaid_plan.amount_minor, -1000,
            "split conflict keeps amount"
        );
        assert_eq!(
            plaid_plan.posted_date, "2026-01-11",
            "Plaid reconciled conflict only flags review"
        );
        assert_eq!(plaid_plan.review_status, "needs_review");

        let sf_plan = plan_bank_txn_update(&ex, &incoming(), &simplefin_policy());
        assert_eq!(sf_plan.amount_minor, -1000);
        assert_eq!(
            sf_plan.posted_date, "2026-01-10",
            "SimpleFIN reconciled lock keeps stored date"
        );
        assert_eq!(sf_plan.review_status, "needs_review");
    }

    #[test]
    fn mapped_category_is_never_cleared_and_pending_flag_tracks_incoming() {
        let mut ex = existing();
        ex.category_id = Some("cat1".into());
        let mut inc = incoming();
        inc.resolved_category_id = None;
        let plan = plan_bank_txn_update(&ex, &inc, &plaid_policy());
        assert_eq!(plan.category_id.as_deref(), Some("cat1"));
        assert_eq!(plan.review_status, "ok");
        let mut inc_pending = incoming();
        inc_pending.pending = true;
        let pending_plan = plan_bank_txn_update(&ex, &inc_pending, &plaid_policy());
        assert_eq!(pending_plan.pending, 1);
    }
}
