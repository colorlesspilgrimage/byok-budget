use std::collections::{BTreeSet, HashMap};
use std::str::FromStr;
use std::time::Instant;

use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::Number;
use sqlx::Row;

use crate::budget::engine::refresh_budget_cache_tx;
use crate::ledger::payees::upsert_payee_tx;
use crate::ledger::{is_cash_account_type, new_id, now_iso};
use crate::rules::service::ImportCategorizer;
use crate::rules::RuleSubject;

use super::error::{sanitize_display_message, PlaidError};
use super::service::PlaidService;
use super::types::{PlaidSyncSummary, PlaidTransaction, TransactionsSyncResponse};

const MAX_PAGES_PER_SYNC: usize = 200;

struct SyncLockGuard {
    inflight: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    item_id: String,
}

impl Drop for SyncLockGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.inflight.lock() {
            set.remove(&self.item_id);
        }
    }
}

pub fn plaid_amount_to_minor(num: &Number) -> Option<i64> {
    let dec = Decimal::from_str(&num.to_string()).ok()?;
    let signed = (dec * Decimal::from(100))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    signed.to_i64().map(|v| -v)
}

#[derive(Clone)]
struct LocalAccountInfo {
    id: String,
    budget_id: String,
    account_type: String,
    currency_code: String,
}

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
        let inserted = {
            let mut set = self
                .runtime
                .inflight_syncs
                .lock()
                .map_err(|_| PlaidError::InvalidInput("sync lock poisoned".into()))?;
            if set.contains(item_id) {
                false
            } else {
                set.insert(item_id.to_string());
                true
            }
        };
        if !inserted {
            return Ok(PlaidSyncSummary {
                item_id: item_id.to_string(),
                already_in_progress: true,
                ..Default::default()
            });
        }
        let _guard = SyncLockGuard {
            inflight: self.runtime.inflight_syncs.clone(),
            item_id: item_id.to_string(),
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
            refresh_budget_cache_tx(&mut tx, bid).await?;
            sqlx::query("UPDATE budgets SET revision = revision + 1 WHERE id = ?1")
                .bind(bid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;

        // Optional explicit opt-in: enqueue AI categorization on synced uncategorized rows.
        let auto_ai: i64 =
            sqlx::query_scalar("SELECT auto_ai_on_sync FROM plaid_settings WHERE id = 1")
                .fetch_one(self.pool())
                .await
                .unwrap_or(0);
        if auto_ai == 1 && !new_uncategorized_ids.is_empty() {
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
        sqlx::query(
            "UPDATE plaid_items SET status = 'needs_reauth', last_error_code = ?2, last_error_message = ?3, \
             last_sync_at = ?4, updated_at = ?4 WHERE item_id = ?1",
        )
        .bind(item_id)
        .bind(code)
        .bind(msg)
        .bind(now_iso())
        .execute(self.pool())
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
        sqlx::query(
            "UPDATE plaid_items SET consecutive_errors = consecutive_errors + 1, \
             last_error_code = ?2, last_error_message = ?3, last_sync_at = ?4, updated_at = ?4 \
             WHERE item_id = ?1 AND status != 'needs_reauth'",
        )
        .bind(item_id)
        .bind(&code)
        .bind(&warn_msg)
        .bind(now_iso())
        .execute(self.pool())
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

fn edited_set(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(json).unwrap_or_default()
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

async fn resolve_mapped_or_uncat_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    la: &LocalAccountInfo,
    t: &PlaidTransaction,
    payee_name: &str,
    cat: &ImportCategorizer,
    uncat_id: &str,
) -> Result<(Option<String>, bool), sqlx::Error> {
    Ok(
        match resolve_category_tx(tx, la, t, payee_name, cat).await? {
            Some(cid) => (Some(cid), true),
            None => (Some(uncat_id.to_string()), false),
        },
    )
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
    let subj = RuleSubject {
        payee_display: payee_name.to_string(),
        raw_payee: raw_payee.clone(),
        memo: memo.to_string(),
        amount_minor,
        account_id: la.id.clone(),
        account_type: la.account_type.clone(),
    };

    // 1. User rules (explicit priority order; not merchant memory defaults).
    for rule in &cat.rules {
        if !rule.matches(&subj) {
            continue;
        }
        if let Some(cid) = rule.actions.category_id.as_deref() {
            let ok = match cat.cat_flags.get(cid) {
                Some((is_inc, is_ccp)) => {
                    *is_ccp == 0 && (*is_inc == 0 || is_cash_account_type(&la.account_type))
                }
                None => false,
            };
            if ok {
                return Ok(Some(cid.to_string()));
            }
        }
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
            let ok = match cat.cat_flags.get(&cid) {
                Some((is_inc, is_ccp)) => {
                    *is_ccp == 0 && (*is_inc == 0 || is_cash_account_type(&la.account_type))
                }
                None => false,
            };
            if ok {
                return Ok(Some(cid));
            }
        }
    }

    // 3. Unmapped -> None (callers assign built-in Uncategorized category and mark needs_review).
    Ok(None)
}

async fn find_manual_duplicate_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    posted_date: &str,
    amount_minor: i64,
) -> Result<bool, sqlx::Error> {
    let found: Option<String> = sqlx::query_scalar(
        "SELECT id FROM transactions WHERE account_id = ?1 AND source = 'manual' AND is_opening_balance = 0 \
         AND pending = 0 AND amount_minor = ?2 AND ABS(julianday(posted_date) - julianday(?3)) <= 3 \
         AND source_deleted_at IS NULL LIMIT 1",
    )
    .bind(account_id)
    .bind(amount_minor)
    .bind(posted_date)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(found.is_some())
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
    let now = now_iso();
    let amount_minor = plaid_amount_to_minor(&t.amount)
        .ok_or_else(|| PlaidError::InvalidInput("invalid Plaid amount value".into()))?;
    let pending_flag: i64 = if t.pending { 1 } else { 0 };
    let payee_name = payee_display_for(t);

    // 1. Exact external_id dedupe on same account.
    let existing_by_ext = sqlx::query(
        "SELECT id, pending, source_deleted_at, review_status, category_id FROM transactions WHERE account_id = ?1 AND external_id = ?2",
    )
    .bind(&la.id)
    .bind(&t.transaction_id)
    .fetch_optional(&mut **tx)
    .await?;

    // 2. Pending -> posted in-place merge candidates.
    let pending_row = if !t.pending {
        if let Some(ref ptid) = t.pending_transaction_id {
            sqlx::query(
                "SELECT id, external_id, user_edited_fields_json, category_id, review_status, amount_minor FROM transactions WHERE account_id = ?1 AND (external_id = ?2 OR pending_transaction_id = ?2) AND pending = 1 ORDER BY created_at ASC LIMIT 1",
            )
            .bind(&la.id)
            .bind(ptid)
            .fetch_optional(&mut **tx)
            .await?
        } else {
            None
        }
    } else {
        None
    };

    if let Some(ex) = existing_by_ext {
        let tid: String = ex.try_get("id")?;
        // If this is a posted arrival and we also have a separate pending row, merge them.
        if !t.pending {
            if let Some(pr) = &pending_row {
                let pid: String = pr.try_get("id")?;
                if pid != tid {
                    // Remove duplicate pending row cleanly and keep canonical posted row.
                    sqlx::query("DELETE FROM transaction_splits WHERE transaction_id = ?1")
                        .bind(&pid)
                        .execute(&mut **tx)
                        .await?;
                    sqlx::query("DELETE FROM transactions WHERE id = ?1")
                        .bind(&pid)
                        .execute(&mut **tx)
                        .await?;
                    stats.merged_pending += 1;
                } else {
                    sqlx::query(
                        "UPDATE transactions SET pending = 0, pending_transaction_id = ?2, posted_date = ?3, amount_minor = ?4, plaid_pfc_primary = ?5, plaid_pfc_detailed = ?6, source_deleted_at = NULL, updated_at = ?7 WHERE id = ?1",
                    )
                    .bind(&tid)
                    .bind(&t.pending_transaction_id)
                    .bind(&t.date)
                    .bind(amount_minor)
                    .bind(&pfc_parts(t).0)
                    .bind(&pfc_parts(t).1)
                    .bind(&now)
                    .execute(&mut **tx)
                    .await?;
                    stats.merged_pending += 1;
                    stats.modified += 0;
                }
            }
        }
        return Ok(false);
    }

    if let Some(pr) = pending_row {
        let pid: String = pr.try_get("id")?;
        let edited = edited_set(&pr.try_get::<String, _>("user_edited_fields_json")?);
        let post_date = if edited.iter().any(|f| f == "posted_date") {
            sqlx::query_scalar::<_, String>("SELECT posted_date FROM transactions WHERE id = ?1")
                .bind(&pid)
                .fetch_one(&mut **tx)
                .await?
        } else {
            t.date.clone()
        };
        let final_amount = if edited.iter().any(|f| f == "amount_minor") {
            pr.try_get::<i64, _>("amount_minor")?
        } else {
            amount_minor
        };
        let uncat_id = crate::ledger::categories::find_uncategorized_category_tx(
            tx,
            &la.budget_id,
            &mut crate::db::undo::Recorder::new(),
        )
        .await?
        .id;
        let existing_cat: Option<String> = pr.try_get("category_id")?;
        let (resolved_cat, is_mapped) = if let Some(c) = existing_cat {
            if c != uncat_id || edited.iter().any(|f| f == "category_id") {
                (Some(c), true)
            } else {
                resolve_mapped_or_uncat_tx(tx, la, t, &payee_name, cat, &uncat_id).await?
            }
        } else {
            resolve_mapped_or_uncat_tx(tx, la, t, &payee_name, cat, &uncat_id).await?
        };
        let review_status = if is_mapped { "ok" } else { "needs_review" };
        let raw_payee = t.name.clone();
        sqlx::query(
            "UPDATE transactions SET external_id = ?2, pending_transaction_id = ?3, pending = 0, posted_date = ?4, amount_minor = ?5, raw_payee = ?6, plaid_pfc_primary = ?7, plaid_pfc_detailed = ?8, category_id = ?9, review_status = ?10, source_deleted_at = NULL, is_cleared = 1, updated_at = ?11 WHERE id = ?1",
        )
        .bind(&pid)
        .bind(&t.transaction_id)
        .bind(&t.pending_transaction_id)
        .bind(&post_date)
        .bind(final_amount)
        .bind(&raw_payee)
        .bind(&pfc_parts(t).0)
        .bind(&pfc_parts(t).1)
        .bind(&resolved_cat)
        .bind(review_status)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        stats.merged_pending += 1;
        if review_status == "needs_review" {
            new_uncat_ids.push(pid);
        }
        return Ok(false);
    }

    // Brand-new insert. Handle tombstoned row with same external_id (revived by Plaid re-add).
    // Unmapped rows land in the built-in Uncategorized envelope (not NULL category_id) so category
    // activity sums to cash deltas (master accounting identity); they stay `needs_review`.
    let uncat_id = crate::ledger::categories::find_uncategorized_category_tx(
        tx,
        &la.budget_id,
        &mut crate::db::undo::Recorder::new(),
    )
    .await?
    .id;
    let (category_id, is_mapped) =
        resolve_mapped_or_uncat_tx(tx, la, t, &payee_name, cat, &uncat_id).await?;
    let review_status = if is_mapped { "ok" } else { "needs_review" };
    let payee_id = upsert_payee_tx(
        tx,
        &la.budget_id,
        &payee_name,
        &mut crate::db::undo::Recorder::new(),
    )
    .await?;
    let norm_payee = crate::ledger::payees::normalize_payee(&payee_name);
    let id = new_id();
    let (pfc_p, pfc_d) = pfc_parts(t);
    let memo = t
        .original_description
        .as_deref()
        .filter(|od| **od != t.name)
        .unwrap_or("");

    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee, memo, is_cleared, pending, source, is_opening_balance, external_id, pending_transaction_id, category_id, plaid_pfc_primary, plaid_pfc_detailed, user_edited_fields_json, review_status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'plaid', 0, ?12, ?13, ?14, ?15, ?16, '[]', ?17, ?18, ?18)",
    )
    .bind(&id)
    .bind(&la.budget_id)
    .bind(&la.id)
    .bind(&t.date)
    .bind(amount_minor)
    .bind(&payee_id)
    .bind(&t.name)
    .bind(&norm_payee)
    .bind(memo)
    .bind(if t.pending { 0 } else { 1 })
    .bind(pending_flag)
    .bind(&t.transaction_id)
    .bind(&t.pending_transaction_id)
    .bind(&category_id)
    .bind(&pfc_p)
    .bind(&pfc_d)
    .bind(review_status)
    .bind(&now)
    .execute(&mut **tx)
    .await?;

    if !t.pending {
        let needs_manual_dup_review =
            find_manual_duplicate_tx(tx, &la.id, &t.date, amount_minor).await?;
        if needs_manual_dup_review {
            sqlx::query("UPDATE transactions SET review_status = 'needs_review' WHERE id = ?1")
                .bind(&id)
                .execute(&mut **tx)
                .await?;
            stats.possible_manual_duplicates += 1;
        }
    }
    if review_status == "needs_review" {
        new_uncat_ids.push(id);
    }
    Ok(true)
}

async fn apply_modified_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    la: &LocalAccountInfo,
    t: &PlaidTransaction,
    cat: &ImportCategorizer,
) -> Result<(), PlaidError> {
    let existing = sqlx::query(
        "SELECT id, posted_date, amount_minor, payee_id, category_id, review_status, is_reconciled, user_edited_fields_json, plaid_pfc_primary, plaid_pfc_detailed \
         FROM transactions WHERE account_id = ?1 AND external_id = ?2",
    )
    .bind(&la.id)
    .bind(&t.transaction_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(ex) = existing else {
        let mut stats = SyncApplyStats::default();
        let mut new_ids = Vec::new();
        apply_added_tx(tx, la, t, cat, &mut stats, &mut new_ids).await?;
        return Ok(());
    };

    let tid: String = ex.try_get("id")?;
    let edited = edited_set(&ex.try_get::<String, _>("user_edited_fields_json")?);
    let cur_date: String = ex.try_get("posted_date")?;
    let cur_amount: i64 = ex.try_get("amount_minor")?;
    let cur_cat: Option<String> = ex.try_get("category_id")?;
    let cur_payee: Option<String> = ex.try_get("payee_id")?;
    let is_reconciled: i64 = ex.try_get("is_reconciled")?;
    let split_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transaction_splits WHERE transaction_id = ?1")
            .bind(&tid)
            .fetch_one(&mut **tx)
            .await?;

    let new_amount = plaid_amount_to_minor(&t.amount).unwrap_or(cur_amount);
    let next_date = if edited.iter().any(|f| f == "posted_date") {
        cur_date
    } else {
        t.date.clone()
    };
    let mut next_amount = if edited.iter().any(|f| f == "amount_minor") {
        cur_amount
    } else {
        new_amount
    };
    let uncat_id = crate::ledger::categories::find_uncategorized_category_tx(
        tx,
        &la.budget_id,
        &mut crate::db::undo::Recorder::new(),
    )
    .await?
    .id;
    let category_user_edited = edited.iter().any(|f| f == "category_id");
    let cur_is_mapped = cur_cat
        .as_deref()
        .is_some_and(|c| c != uncat_id || category_user_edited);
    let mut review_status: String = if cur_is_mapped {
        "ok".to_string()
    } else {
        "needs_review".to_string()
    };

    // Splits/reconciled conflict protection.
    let splits_conflict = split_count > 0 && next_amount != cur_amount;
    if splits_conflict {
        next_amount = cur_amount; // never break split sum invariant
        review_status = "needs_review".into();
    }
    if is_reconciled == 1 && (next_amount != cur_amount || next_date != t.date) {
        review_status = "needs_review".into();
    }

    let payee_name = payee_display_for(t);
    let next_payee_id = if edited.iter().any(|f| f == "payee_id") {
        cur_payee
    } else {
        upsert_payee_tx(
            tx,
            &la.budget_id,
            &payee_name,
            &mut crate::db::undo::Recorder::new(),
        )
        .await?
    };

    // Never clear a non-null mapped category_id; re-resolve only when NULL or still Uncategorized
    // (not user-edited) so a newly added rule/PFC mapping can categorize a previously unmapped row.
    let mut next_is_mapped = cur_is_mapped;
    let next_cat = if category_user_edited
        || edited.iter().any(|f| f == "splits")
        || (cur_cat.is_some() && next_is_mapped)
    {
        cur_cat.clone()
    } else {
        let (cid, mapped) =
            resolve_mapped_or_uncat_tx(tx, la, t, &payee_name, cat, &uncat_id).await?;
        next_is_mapped = mapped;
        cid
    };
    if !next_is_mapped && is_reconciled == 0 && split_count == 0 {
        review_status = "needs_review".to_string();
    }
    if is_reconciled == 1 && review_status != "needs_review" {
        review_status = "ok".to_string();
    }

    let memo = if !edited.iter().any(|f| f == "memo") {
        t.original_description
            .as_deref()
            .filter(|od| **od != t.name)
            .unwrap_or("")
            .to_string()
    } else {
        sqlx::query_scalar::<_, String>("SELECT memo FROM transactions WHERE id = ?1")
            .bind(&tid)
            .fetch_one(&mut **tx)
            .await?
    };

    let (pfc_p, pfc_d) = pfc_parts(t);
    let next_pfc_p = pfc_p.or(ex.try_get::<Option<String>, _>("plaid_pfc_primary")?);
    let next_pfc_d = pfc_d.or(ex.try_get::<Option<String>, _>("plaid_pfc_detailed")?);
    let pending_flag: i64 = if t.pending { 1 } else { 0 };

    sqlx::query(
        "UPDATE transactions SET posted_date = ?2, amount_minor = ?3, payee_id = ?4, memo = ?5, category_id = ?6, \
         pending = ?7, plaid_pfc_primary = ?8, plaid_pfc_detailed = ?9, review_status = ?10, updated_at = ?11 \
         WHERE id = ?1",
    )
    .bind(&tid)
    .bind(&next_date)
    .bind(next_amount)
    .bind(&next_payee_id)
    .bind(&memo)
    .bind(&next_cat)
    .bind(pending_flag)
    .bind(&next_pfc_p)
    .bind(&next_pfc_d)
    .bind(&review_status)
    .bind(now_iso())
    .execute(&mut **tx)
    .await?;

    Ok(())
}
