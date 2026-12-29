use std::collections::{BTreeSet, HashMap};
use std::str::FromStr;
use std::time::Instant;

use rust_decimal::Decimal;
use serde_json::Number;
use sqlx::Row;

use crate::connectors::http::sanitize_display_message;
use crate::connectors::ingest::{
    category_allowed, delete_transaction_tx, find_bank_txn_by_external_tx,
    find_plaid_pending_txn_for_merge_tx, insert_bank_txn_tx, merge_pending_bank_txn_tx,
    resolve_rule_category, uncategorized_category_id_tx, update_bank_txn_tx, BankSource,
    IncomingBankTxn, IngestPolicy, PendingMergePolicy,
};
use crate::connectors::sync::{ConnectionTable, InFlightGuard};
use crate::ledger::now_iso;
use crate::rules::service::ImportCategorizer;

use super::error::PlaidError;
use super::service::PlaidService;
use super::types::{PlaidSyncSummary, PlaidTransaction, TransactionsSyncResponse};

const MAX_PAGES_PER_SYNC: usize = 200;

pub fn plaid_amount_to_minor(num: &Number) -> Option<i64> {
    let dec = Decimal::from_str(&num.to_string()).ok()?;
    crate::ledger::decimal_cents_rounded(dec).map(|v| -v)
}

pub type LocalAccountInfo = crate::connectors::sync::LocalAccountInfo;

#[derive(Default)]
struct SyncApplyStats {
    added: i64,
    modified: i64,
    removed: i64,
    merged_pending: i64,
    tombstoned: i64,
    skipped_account: i64,
    skipped_currency: i64,
    possible_manual_duplicates: i64,
}

impl PlaidService {
    pub async fn sync_item(&self, item_id: &str) -> Result<PlaidSyncSummary, PlaidError> {
        let started = Instant::now();
        // Per-item concurrency lock (re-entrancy returns already_in_progress without blocking).
        let Some(_guard) = InFlightGuard::try_acquire(&self.runtime.inflight_syncs, item_id) else {
            return Ok(PlaidSyncSummary {
                item_id: item_id.to_string(),
                already_in_progress: true,
                error_code: None,
                error_message: None,
                ..Default::default()
            });
        };

        let item = self.load_item(item_id).await?;
        let api = self.client_for_env_str(&item.environment)?;
        let access_token = self
            .secrets
            .get_secret(&super::access_token_key(
                super::PlaidEnvironment::parse(&item.environment)?,
                item_id,
            ))?
            .ok_or_else(|| PlaidError::NotConfigured(format!("access token for item {item_id}")))?;

        // 1. Item health check via /item/get on every sync session.
        let mut force_reauth = false;
        let mut item_status_error: Option<(Option<String>, String)> = None;
        match api.get_item(&access_token).await {
            Ok(item_resp) => {
                let pdata = item_resp.item;
                if let Some(ie) = &pdata.error {
                    let msg = sanitize_display_message(&ie.display(), &[access_token.as_str()]);
                    let code = ie.error_code.clone();
                    if code.as_deref() == Some("ITEM_LOGIN_REQUIRED") {
                        force_reauth = true;
                    }
                    item_status_error = Some((code, msg));
                }
                let last_upd = pdata
                    .status
                    .and_then(|s| s.transactions)
                    .and_then(|t| t.last_successful_update);
                let mut inst_name = item.institution_name.clone();
                if let Some(ref iid) = pdata.institution_id {
                    if inst_name.is_none() {
                        inst_name = Some(self.institution_name(api.as_ref(), iid).await);
                    }
                }
                let _ = sqlx::query(
                    "UPDATE plaid_items SET institution_id = COALESCE(?2, institution_id), \
                     institution_name = COALESCE(?3, institution_name), \
                     consent_expiration_time = COALESCE(?4, consent_expiration_time), \
                     last_successful_update = COALESCE(?5, last_successful_update), updated_at = ?6 \
                     WHERE item_id = ?1",
                )
                .bind(item_id)
                .bind(&pdata.institution_id)
                .bind(&inst_name)
                .bind(&pdata.consent_expiration_time)
                .bind(&last_upd)
                .bind(now_iso())
                .execute(self.pool())
                .await;
            }
            Err(e) => {
                if e.is_reauth_required() {
                    force_reauth = true;
                    item_status_error = Some((
                        Some("ITEM_LOGIN_REQUIRED".into()),
                        sanitize_display_message(&e.to_string(), &[access_token.as_str()]),
                    ));
                }
            }
        }

        if force_reauth {
            let (code, msg) = item_status_error.unwrap_or((
                Some("ITEM_LOGIN_REQUIRED".to_string()),
                "Bank login expired or revoked".to_string(),
            ));
            self.mark_item_reauth(item_id, &code, &msg).await?;
            return Ok(PlaidSyncSummary {
                item_id: item_id.to_string(),
                transactions_update_status: "NEEDS_REAUTH".into(),
                duration_ms: started.elapsed().as_millis() as i64,
                error_code: None,
                error_message: None,
                ..Default::default()
            });
        }

        // Refresh cached account balances and ensure plaid_accounts rows exist before applying txns.
        if let Ok(accts) = api.get_accounts(&access_token).await {
            self.upsert_plaid_accounts(item_id, &accts.accounts).await?;
        }

        // 2. Fetch ALL pages into memory before touching SQLite (never hold a tx across HTTP).
        let starting_cursor = item.transactions_cursor.clone();
        let mut cursor = starting_cursor.clone();
        let mut pages: Vec<TransactionsSyncResponse> = Vec::new();
        let mut restarts: u32 = 0;
        let max_restarts = self.runtime.retry_policy.max_mutation_restarts.max(1);

        loop {
            let page_res = api
                .transactions_sync(&access_token, cursor.as_deref(), 250)
                .await;
            let page = match page_res {
                Ok(p) => p,
                Err(e) => {
                    if e.is_reauth_required() {
                        let code = Some("ITEM_LOGIN_REQUIRED".to_string());
                        let msg =
                            sanitize_display_message(&e.to_string(), &[access_token.as_str()]);
                        self.mark_item_reauth(item_id, &code, &msg).await?;
                        return Ok(PlaidSyncSummary {
                            item_id: item_id.to_string(),
                            transactions_update_status: "NEEDS_REAUTH".into(),
                            duration_ms: started.elapsed().as_millis() as i64,
                            error_code: None,
                            error_message: None,
                            ..Default::default()
                        });
                    }
                    let restartable = e.is_mutation_during_pagination()
                        || matches!(&e, PlaidError::Network(_))
                        || matches!(
                            e.api_error_code(),
                            Some("INTERNAL_SERVER_ERROR" | "BANK_ERROR")
                        );
                    if restartable && restarts < max_restarts {
                        restarts += 1;
                        cursor = starting_cursor.clone();
                        pages.clear();
                        self.runtime.retry_policy.sleep(restarts).await;
                        continue;
                    }
                    // Transient/other errors: bump consecutive_errors, keep status active.
                    self.record_transient_sync_error(item_id, &e, &access_token)
                        .await?;
                    return Err(e);
                }
            };
            cursor = Some(page.next_cursor.clone());
            pages.push(page);
            if pages.len() > MAX_PAGES_PER_SYNC {
                self.record_transient_sync_error_message(
                    item_id,
                    "SYNC_PAGE_LIMIT",
                    "Sync exceeded 200 pages of changes; cursor not advanced (try again).",
                )
                .await?;
                return Err(PlaidError::InvalidInput(
                    "sync exceeded 200 pages; cursor not advanced".into(),
                ));
            }
            let has_more = pages.last().map(|p| p.has_more).unwrap_or(false);
            if !has_more {
                break;
            }
            self.runtime.retry_policy.sleep(0).await;
        }

        let final_cursor = cursor.unwrap_or_default();
        let last_update_status = pages
            .last()
            .and_then(|p| p.transactions_update_status.clone())
            .unwrap_or_else(|| "UPDATED".to_string());

        // 3. Apply all pages + cursor atomically in ONE SQLite transaction.
        let mut tx = self.pool().begin().await?;
        let mut stats = SyncApplyStats::default();
        let mut budgets_touched: BTreeSet<String> = BTreeSet::new();
        let mut new_uncategorized_ids: Vec<String> = Vec::new();
        let mut update_status_per_page = String::new();

        for page in &pages {
            if let Some(st) = &page.transactions_update_status {
                update_status_per_page = st.clone();
            }
            apply_page_tx(
                &mut tx,
                &item,
                page,
                &mut stats,
                &mut budgets_touched,
                &mut new_uncategorized_ids,
            )
            .await?;
        }

        let now = now_iso();
        sqlx::query(
            "UPDATE plaid_items SET transactions_cursor = ?2, transactions_update_status = ?3, \
             last_sync_at = ?4, consecutive_errors = 0, last_error_code = NULL, last_error_message = NULL, \
             updated_at = ?4 WHERE item_id = ?1",
        )
        .bind(item_id)
        .bind(&final_cursor)
        .bind(if update_status_per_page.is_empty() { last_update_status.clone() } else { update_status_per_page })
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        for bid in &budgets_touched {
            sqlx::query("UPDATE budgets SET revision = revision + 1 WHERE id = ?1")
                .bind(bid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;

        // Core AI: always enqueue AI categorization on newly synced uncategorized rows.
        if !new_uncategorized_ids.is_empty() {
            if let Some(jobs) = &self.jobs {
                let mut by_budget: BTreeSet<String> = BTreeSet::new();
                for bid in &budgets_touched {
                    by_budget.insert(bid.clone());
                }
                for bid in by_budget {
                    let opts = crate::ai::categorize::CategorizeRunOptions {
                        transaction_ids: Some(new_uncategorized_ids.clone()),
                        lane: Some(crate::jobs::LANE_BACKGROUND.to_string()),
                        ..Default::default()
                    };
                    let _ = crate::jobs::enqueue_categorize_job(jobs, &bid, &opts).await;
                }
            }
        }

        let summary = PlaidSyncSummary {
            item_id: item_id.to_string(),
            added_count: stats.added,
            modified_count: stats.modified,
            removed_count: stats.removed,
            merged_pending_count: stats.merged_pending,
            tombstoned_count: stats.tombstoned,
            skipped_account_count: stats.skipped_account,
            skipped_currency_count: stats.skipped_currency,
            possible_manual_duplicates: stats.possible_manual_duplicates,
            transactions_update_status: last_update_status,
            duration_ms: started.elapsed().as_millis() as i64,
            already_in_progress: false,
            error_code: None,
            error_message: None,
        };
        if let Ok(mut m) = self.runtime.last_summaries.lock() {
            m.insert(item_id.to_string(), summary.clone());
        }
        Ok(summary)
    }

    async fn mark_item_reauth(
        &self,
        item_id: &str,
        code: &Option<String>,
        msg: &str,
    ) -> Result<(), PlaidError> {
        crate::connectors::sync::mark_connection_reauth(
            self.pool(),
            ConnectionTable::PlaidItems,
            item_id,
            code.as_deref(),
            msg,
        )
        .await?;
        Ok(())
    }

    async fn record_transient_sync_error(
        &self,
        item_id: &str,
        e: &PlaidError,
        access_token: &str,
    ) -> Result<(), PlaidError> {
        let code = e.api_error_code().map(str::to_string);
        let msg = sanitize_display_message(&e.to_string(), &[access_token]);
        self.record_transient_sync_error_full(item_id, code, msg)
            .await
    }

    async fn record_transient_sync_error_message(
        &self,
        item_id: &str,
        code: &str,
        msg: &str,
    ) -> Result<(), PlaidError> {
        self.record_transient_sync_error_full(item_id, Some(code.to_string()), msg.to_string())
            .await
    }

    async fn record_transient_sync_error_full(
        &self,
        item_id: &str,
        code: Option<String>,
        msg: String,
    ) -> Result<(), PlaidError> {
        // Requirement: transient errors bump consecutive_errors, warning at >=3, status stays active.
        let warn_msg = if msg.is_empty() {
            "Bank sync failed (transient); will retry on next scheduled sync.".to_string()
        } else {
            msg
        };
        crate::connectors::sync::record_transient_error(
            self.pool(),
            ConnectionTable::PlaidItems,
            item_id,
            code.as_deref(),
            &warn_msg,
            true,
        )
        .await?;
        Ok(())
    }
}

async fn apply_page_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    item: &super::service::PlaidItemRow,
    page: &TransactionsSyncResponse,
    stats: &mut SyncApplyStats,
    budgets_touched: &mut BTreeSet<String>,
    new_uncat_ids: &mut Vec<String>,
) -> Result<(), PlaidError> {
    // Preload Plaid account rows for this item.
    let pa_rows = sqlx::query(
        "SELECT plaid_account_id, tracking_mode, linked_local_account_id FROM plaid_accounts WHERE item_id = ?1",
    )
    .bind(&item.item_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut pa_map: HashMap<String, (String, Option<String>)> = HashMap::new();
    for r in pa_rows {
        pa_map.insert(
            r.try_get("plaid_account_id")?,
            (
                r.try_get("tracking_mode")?,
                r.try_get("linked_local_account_id")?,
            ),
        );
    }

    let local_rows = sqlx::query(
        "SELECT id, budget_id, type, currency_code, plaid_account_id FROM accounts WHERE plaid_item_id = ?1 OR plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?2)",
    )
    .bind(&item.item_id)
    .bind(&item.item_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut by_plaid_id: HashMap<String, LocalAccountInfo> = HashMap::new();
    let mut by_local_id: HashMap<String, LocalAccountInfo> = HashMap::new();
    for r in local_rows {
        let info = LocalAccountInfo {
            id: r.try_get("id")?,
            budget_id: r.try_get("budget_id")?,
            account_type: r.try_get("type")?,
            currency_code: r.try_get("currency_code")?,
        };
        by_local_id.insert(info.id.clone(), info.clone());
        if let Ok(Some(pa)) = r.try_get::<Option<String>, _>("plaid_account_id") {
            by_plaid_id.insert(pa, info);
        }
    }

    // Load categorizer per budget lazily (single connection pool — load inside this tx).
    let mut categorizers: HashMap<String, ImportCategorizer> = HashMap::new();
    let mut budget_currency: HashMap<String, String> = HashMap::new();

    let resolve_local = |pa_id: &str| -> Option<(LocalAccountInfo, String)> {
        let (mode, linked_lid) = pa_map.get(pa_id)?;
        if mode == "ignored" {
            return None;
        }
        if let Some(info) = by_plaid_id.get(pa_id) {
            return Some((
                LocalAccountInfo {
                    id: info.id.clone(),
                    budget_id: info.budget_id.clone(),
                    account_type: info.account_type.clone(),
                    currency_code: info.currency_code.clone(),
                },
                mode.clone(),
            ));
        }
        if let Some(lid) = linked_lid {
            if let Some(info) = by_local_id.get(lid) {
                return Some((
                    LocalAccountInfo {
                        id: info.id.clone(),
                        budget_id: info.budget_id.clone(),
                        account_type: info.account_type.clone(),
                        currency_code: info.currency_code.clone(),
                    },
                    mode.clone(),
                ));
            }
        }
        None
    };

    for t in &page.added {
        let Some((la, _mode)) = resolve_local(&t.account_id) else {
            stats.skipped_account += 1;
            continue;
        };
        if let Some(ref ccy) = t.iso_currency_code {
            let b_ccy = match budget_currency.get(&la.budget_id) {
                Some(c) => c.clone(),
                None => {
                    let c: String =
                        sqlx::query_scalar("SELECT currency_code FROM budgets WHERE id = ?1")
                            .bind(&la.budget_id)
                            .fetch_one(&mut **tx)
                            .await?;
                    budget_currency.insert(la.budget_id.clone(), c.clone());
                    c
                }
            };
            if ccy != &b_ccy || ccy != &la.currency_code {
                stats.skipped_currency += 1;
                continue;
            }
        }
        if !categorizers.contains_key(&la.budget_id) {
            let cat = ImportCategorizer::load_tx(tx, &la.budget_id).await?;
            categorizers.insert(la.budget_id.clone(), cat);
        }
        budgets_touched.insert(la.budget_id.clone());
        let cat_ref = categorizers.get(&la.budget_id).unwrap();
        let inserted_or_merged = apply_added_tx(tx, &la, t, cat_ref, stats, new_uncat_ids).await?;
        if inserted_or_merged {
            stats.added += 1;
        }
    }

    for t in &page.modified {
        let Some((la, _mode)) = resolve_local(&t.account_id) else {
            stats.skipped_account += 1;
            continue;
        };
        if let Some(ref ccy) = t.iso_currency_code {
            if ccy != &la.currency_code {
                stats.skipped_currency += 1;
                continue;
            }
        }
        if !categorizers.contains_key(&la.budget_id) {
            let cat = ImportCategorizer::load_tx(tx, &la.budget_id).await?;
            categorizers.insert(la.budget_id.clone(), cat);
        }
        budgets_touched.insert(la.budget_id.clone());
        let cat_ref = categorizers.get(&la.budget_id).unwrap();
        apply_modified_tx(tx, &la, t, cat_ref).await?;
        stats.modified += 1;
    }

    for rem in &page.removed {
        stats.removed += 1;
        // removed only carries transaction_id — find by external_id across this item's Plaid accounts.
        let rows = sqlx::query(
            "SELECT id, account_id, pending, is_reconciled, user_edited_fields_json, category_id FROM transactions \
             WHERE external_id = ?1 AND source = 'plaid'",
        )
        .bind(&rem.transaction_id)
        .fetch_all(&mut **tx)
        .await?;
        for r in rows {
            let tid: String = r.try_get("id")?;
            let account_id: String = r.try_get("account_id")?;
            let Some(la) = by_local_id.get(&account_id) else {
                continue;
            };
            let pending: i64 = r.try_get("pending")?;
            let is_reconciled: i64 = r.try_get("is_reconciled")?;
            let edited: String = r.try_get("user_edited_fields_json")?;
            let edited_empty = serde_json::from_str::<Vec<String>>(&edited)
                .map(|v| v.is_empty())
                .unwrap_or(false);
            let has_posted_successor: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM transactions WHERE pending_transaction_id = ?1 AND pending = 0 AND source_deleted_at IS NULL)",
            )
            .bind(&rem.transaction_id)
            .fetch_one(&mut **tx)
            .await
            .unwrap_or(false);

            if pending == 1 && is_reconciled == 0 && edited_empty && has_posted_successor {
                // Plain unedited pending superseded by a posted row: remove outright.
                sqlx::query("DELETE FROM transaction_splits WHERE transaction_id = ?1")
                    .bind(&tid)
                    .execute(&mut **tx)
                    .await?;
                sqlx::query("DELETE FROM transactions WHERE id = ?1")
                    .bind(&tid)
                    .execute(&mut **tx)
                    .await?;
            } else {
                let now = now_iso();
                sqlx::query(
                    "UPDATE transactions SET source_deleted_at = ?2, review_status = 'needs_review', updated_at = ?2 WHERE id = ?1",
                )
                .bind(&tid)
                .bind(&now)
                .execute(&mut **tx)
                .await?;
                stats.tombstoned += 1;
                budgets_touched.insert(la.budget_id.clone());
            }
        }
    }

    Ok(())
}

fn payee_display_for(t: &PlaidTransaction) -> String {
    t.merchant_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| t.name.trim())
        .to_string()
}

fn pfc_parts(t: &PlaidTransaction) -> (Option<String>, Option<String>) {
    match &t.personal_finance_category {
        Some(p) if !p.primary.trim().is_empty() => (
            Some(p.primary.clone()),
            if p.detailed.is_empty() {
                None
            } else {
                Some(p.detailed.clone())
            },
        ),
        _ => (None, None),
    }
}

fn plaid_ingest_policy() -> IngestPolicy {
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

fn plaid_pending_merge_policy() -> PendingMergePolicy {
    PendingMergePolicy {
        protect_category_when_edited_or_splits: false,
        refresh_payee_on_merge: false,
        update_memo_on_merge: false,
        revert_amount_on_split_conflict: false,
        clear_pfc: false,
        reset_source_deleted: true,
        set_pending_transaction_id: true,
        date_fallback_today: false,
    }
}

async fn resolve_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    la: &LocalAccountInfo,
    t: &PlaidTransaction,
    payee_name: &str,
    cat: &ImportCategorizer,
) -> Result<Option<String>, sqlx::Error> {
    let raw_payee = t.name.clone();
    let memo = t
        .original_description
        .as_deref()
        .map(|od| if od == t.name { "" } else { od })
        .unwrap_or("");
    let amount_minor = plaid_amount_to_minor(&t.amount).unwrap_or(0);

    // 1. User rules (explicit priority order; not merchant memory defaults).
    if let Some(cid) = resolve_rule_category(la, payee_name, &raw_payee, memo, amount_minor, cat) {
        return Ok(Some(cid));
    }

    // 2. Explicit user PFC mapping: exact (primary, detailed) then (primary, '').
    if let (Some(p), d) = pfc_parts(t) {
        let exact_d = d.unwrap_or_default();
        let mapped: Option<String> = sqlx::query_scalar(
            "SELECT category_id FROM plaid_category_mappings WHERE pfc_primary = ?1 AND pfc_detailed IN (?2, '') AND source = 'user' ORDER BY CASE WHEN pfc_detailed = ?2 THEN 0 ELSE 1 END LIMIT 1",
        )
        .bind(&p)
        .bind(&exact_d)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(cid) = mapped {
            if category_allowed(cat, &la.account_type, &cid) {
                return Ok(Some(cid));
            }
        }
    }

    // 3. Unmapped -> None (callers assign built-in Uncategorized category and mark needs_review).
    Ok(None)
}

fn plaid_incoming_txn(
    la: &LocalAccountInfo,
    t: &PlaidTransaction,
    payee_name: &str,
    amount_minor: i64,
    resolved_category_id: Option<String>,
    uncategorized_category_id: String,
) -> IncomingBankTxn {
    let (pfc_primary, pfc_detailed) = pfc_parts(t);
    let memo = t
        .original_description
        .as_deref()
        .filter(|od| **od != t.name)
        .unwrap_or("")
        .to_string();
    IncomingBankTxn {
        external_id: t.transaction_id.clone(),
        account_id: la.id.clone(),
        budget_id: la.budget_id.clone(),
        posted_date: t.date.clone(),
        amount_minor,
        payee_display: payee_name.to_string(),
        raw_payee: t.name.clone(),
        memo,
        pending: t.pending,
        pending_transaction_id: t.pending_transaction_id.clone(),
        pfc_primary,
        pfc_detailed,
        resolved_category_id,
        uncategorized_category_id,
    }
}

/// Returns true if a new row was inserted (false if merged into existing).
async fn apply_added_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    la: &LocalAccountInfo,
    t: &PlaidTransaction,
    cat: &ImportCategorizer,
    stats: &mut SyncApplyStats,
    new_uncat_ids: &mut Vec<String>,
) -> Result<bool, PlaidError> {
    let amount_minor = plaid_amount_to_minor(&t.amount)
        .ok_or_else(|| PlaidError::InvalidInput("invalid Plaid amount value".into()))?;
    let payee_name = payee_display_for(t);

    // 1. Exact external_id dedupe on same account.
    let existing_by_ext = find_bank_txn_by_external_tx(tx, &la.id, &t.transaction_id).await?;

    // 2. Pending -> posted in-place merge candidates.
    let pending_row = if !t.pending {
        if let Some(ref ptid) = t.pending_transaction_id {
            find_plaid_pending_txn_for_merge_tx(tx, &la.id, ptid).await?
        } else {
            None
        }
    } else {
        None
    };

    if let Some(ex) = existing_by_ext {
        // If this is a posted arrival and we also have a separate pending row, merge them.
        if !t.pending {
            if let Some(pr) = &pending_row {
                if pr.id != ex.id {
                    // Remove duplicate pending row cleanly and keep canonical posted row.
                    delete_transaction_tx(tx, &pr.id).await?;
                    stats.merged_pending += 1;
                } else {
                    sqlx::query(
                        "UPDATE transactions SET pending = 0, pending_transaction_id = ?2, posted_date = ?3, amount_minor = ?4, plaid_pfc_primary = ?5, plaid_pfc_detailed = ?6, source_deleted_at = NULL, updated_at = ?7 WHERE id = ?1",
                    )
                    .bind(&ex.id)
                    .bind(&t.pending_transaction_id)
                    .bind(&t.date)
                    .bind(amount_minor)
                    .bind(&pfc_parts(t).0)
                    .bind(&pfc_parts(t).1)
                    .bind(now_iso())
                    .execute(&mut **tx)
                    .await?;
                    stats.merged_pending += 1;
                    stats.modified += 0;
                }
            }
        }
        return Ok(false);
    }

    let uncat_id = uncategorized_category_id_tx(tx, &la.budget_id).await?;
    let resolved = resolve_category_tx(tx, la, t, &payee_name, cat).await?;
    let incoming = plaid_incoming_txn(la, t, &payee_name, amount_minor, resolved, uncat_id);

    if let Some(pr) = pending_row {
        let outcome =
            merge_pending_bank_txn_tx(tx, &pr, &incoming, &plaid_pending_merge_policy()).await?;
        stats.merged_pending += 1;
        if outcome.review_status == "needs_review" {
            new_uncat_ids.push(pr.id);
        }
        return Ok(false);
    }

    // Brand-new insert. Unmapped rows land in the built-in Uncategorized envelope (not NULL
    // category_id) so category activity sums to cash deltas (master accounting identity); they
    // stay `needs_review`.
    let outcome = insert_bank_txn_tx(tx, &incoming, &plaid_ingest_policy()).await?;
    if outcome.possible_manual_duplicate {
        stats.possible_manual_duplicates += 1;
    }
    if outcome.initial_needs_review {
        new_uncat_ids.push(outcome.id);
    }
    Ok(true)
}

async fn apply_modified_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    la: &LocalAccountInfo,
    t: &PlaidTransaction,
    cat: &ImportCategorizer,
) -> Result<(), PlaidError> {
    let Some(ex) = find_bank_txn_by_external_tx(tx, &la.id, &t.transaction_id).await? else {
        let mut stats = SyncApplyStats::default();
        let mut new_ids = Vec::new();
        apply_added_tx(tx, la, t, cat, &mut stats, &mut new_ids).await?;
        return Ok(());
    };

    let payee_name = payee_display_for(t);
    let amount_minor = plaid_amount_to_minor(&t.amount).unwrap_or(ex.amount_minor);
    let uncat_id = uncategorized_category_id_tx(tx, &la.budget_id).await?;
    let resolved = resolve_category_tx(tx, la, t, &payee_name, cat).await?;
    let incoming = plaid_incoming_txn(la, t, &payee_name, amount_minor, resolved, uncat_id);
    update_bank_txn_tx(tx, &ex, &incoming, &plaid_ingest_policy()).await?;
    Ok(())
}
