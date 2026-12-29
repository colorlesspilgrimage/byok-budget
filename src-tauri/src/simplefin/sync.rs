use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use chrono::{DateTime, Utc};
use sqlx::Row;

use crate::connectors::http::sanitize_display_message;
use crate::ledger::categories::find_uncategorized_category_tx;
use crate::ledger::payees::upsert_payee_tx;
use crate::ledger::{decimal_cents_rounded, is_cash_account_type, new_id, now_iso};
use crate::rules::service::ImportCategorizer;
use crate::rules::RuleSubject;

use super::error::SimplefinError;
use super::service::{access_url_key, upsert_accounts_tx, SimplefinService};
use super::types::{AccountSet, SfinAccount, SfinTransaction, SimplefinSyncSummary};

struct SyncLockGuard {
    inflight: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    connection_id: String,
}

impl Drop for SyncLockGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.inflight.lock() {
            set.remove(&self.connection_id);
        }
    }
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
    merged_pending: i64,
    skipped_account: i64,
    skipped_currency: i64,
    possible_manual_duplicates: i64,
}

fn edited_set(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(json).unwrap_or_default()
}

fn today_utc() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

fn epoch_date(ts: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(ts, 0).map(|d| d.format("%Y-%m-%d").to_string())
}

fn transaction_date(t: &SfinTransaction, pending: bool) -> String {
    if t.posted > 0 {
        if let Some(d) = epoch_date(t.posted) {
            return d;
        }
    }
    if pending {
        if let Some(ts) = t.transacted_at {
            if let Some(d) = epoch_date(ts) {
                return d;
            }
        }
    }
    today_utc()
}

fn resolve_rule_category(
    la: &LocalAccountInfo,
    payee_display: &str,
    raw_payee: &str,
    amount_minor: i64,
    cat: &ImportCategorizer,
) -> Option<String> {
    let subj = RuleSubject {
        payee_display: payee_display.to_string(),
        raw_payee: raw_payee.to_string(),
        memo: String::new(),
        amount_minor,
        account_id: la.id.clone(),
        account_type: la.account_type.clone(),
    };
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
                return Some(cid.to_string());
            }
        }
    }
    None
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

impl SimplefinService {
    async fn mark_connection_reauth(
        &self,
        connection_id: &str,
        code: &str,
        msg: &str,
    ) -> Result<(), SimplefinError> {
        let now = now_iso();
        sqlx::query(
            "UPDATE simplefin_connections SET status = 'needs_reauth', last_error_code = ?2, \
             last_error_message = ?3, last_sync_at = ?4, updated_at = ?4 WHERE connection_id = ?1",
        )
        .bind(connection_id)
        .bind(code)
        .bind(msg)
        .bind(&now)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    async fn record_transient_error(
        &self,
        connection_id: &str,
        code: Option<String>,
        msg: &str,
    ) -> Result<(), SimplefinError> {
        let now = now_iso();
        let warn_msg = if msg.trim().is_empty() {
            "SimpleFIN sync failed (transient); will retry on next scheduled sync.".to_string()
        } else {
            msg.to_string()
        };
        sqlx::query(
            "UPDATE simplefin_connections SET consecutive_errors = consecutive_errors + 1, \
             last_error_code = ?2, last_error_message = ?3, last_sync_at = ?4, updated_at = ?4 \
             WHERE connection_id = ?1",
        )
        .bind(connection_id)
        .bind(&code)
        .bind(&warn_msg)
        .bind(&now)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn sync_connection(
        &self,
        connection_id: &str,
    ) -> Result<SimplefinSyncSummary, SimplefinError> {
        let started = Instant::now();
        let inserted = {
            let mut set = self
                .runtime
                .inflight_syncs
                .lock()
                .map_err(|_| SimplefinError::InvalidInput("sync lock poisoned".to_string()))?;
            if set.contains(connection_id) {
                false
            } else {
                set.insert(connection_id.to_string());
                true
            }
        };
        if !inserted {
            return Ok(SimplefinSyncSummary {
                connection_id: connection_id.to_string(),
                status: "ok".to_string(),
                already_in_progress: true,
                duration_ms: started.elapsed().as_millis() as i64,
                ..Default::default()
            });
        }
        let _guard = SyncLockGuard {
            inflight: self.runtime.inflight_syncs.clone(),
            connection_id: connection_id.to_string(),
        };

        let _conn = self.load_connection(connection_id).await?;
        let key = access_url_key(connection_id);
        let access_url = self
            .secrets
            .get_secret(&key)?
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let Some(access_url) = access_url else {
            let msg = "Stored SimpleFIN Access URL is missing; reconnect this connection.";
            self.mark_connection_reauth(connection_id, "missing_access_url", msg)
                .await?;
            return Ok(SimplefinSyncSummary {
                connection_id: connection_id.to_string(),
                status: "needs_reauth".to_string(),
                duration_ms: started.elapsed().as_millis() as i64,
                ..Default::default()
            });
        };

        let cfg = self.get_config().await?;
        let start_date = Utc::now().timestamp() - cfg.history_days.saturating_mul(86_400);
        let set = match self
            .runtime
            .api
            .get_accounts(&access_url, start_date, cfg.include_pending)
            .await
        {
            Ok(set) => set,
            Err(e) if e.is_reauth_required() => {
                let code = e.error_code().unwrap_or_else(|| "HTTP_403".to_string());
                let msg = sanitize_display_message(&e.to_string(), &[access_url.as_str()]);
                self.mark_connection_reauth(connection_id, &code, &msg)
                    .await?;
                return Ok(SimplefinSyncSummary {
                    connection_id: connection_id.to_string(),
                    status: "needs_reauth".to_string(),
                    duration_ms: started.elapsed().as_millis() as i64,
                    ..Default::default()
                });
            }
            Err(e) => {
                let code = e.error_code();
                let msg = sanitize_display_message(&e.to_string(), &[access_url.as_str()]);
                self.record_transient_error(connection_id, code, &msg)
                    .await?;
                return Err(e);
            }
        };

        if let Some(auth_err) = set.auth_error() {
            let code = if auth_err.code.trim().is_empty() {
                "con.auth".to_string()
            } else {
                auth_err.code.clone()
            };
            let raw_msg = if auth_err.msg.trim().is_empty() {
                "SimpleFIN connection requires re-authentication".to_string()
            } else {
                auth_err.msg.clone()
            };
            let msg = sanitize_display_message(&raw_msg, &[access_url.as_str()]);
            self.mark_connection_reauth(connection_id, &code, &msg)
                .await?;
            return Ok(SimplefinSyncSummary {
                connection_id: connection_id.to_string(),
                status: "needs_reauth".to_string(),
                duration_ms: started.elapsed().as_millis() as i64,
                ..Default::default()
            });
        }

        // Apply ALL fetched accounts atomically in one SQLite transaction.
        let mut tx = self.pool().begin().await?;
        let mut stats = SyncApplyStats::default();
        let mut budgets_touched: BTreeSet<String> = BTreeSet::new();
        let mut new_uncat: Vec<(String, String)> = Vec::new();

        upsert_accounts_tx(&mut tx, connection_id, &set).await?;

        let mapping_rows = sqlx::query(
            "SELECT simplefin_account_id, tracking_mode, linked_local_account_id \
             FROM simplefin_accounts WHERE connection_id = ?1",
        )
        .bind(connection_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut mappings: HashMap<String, (String, Option<String>)> = HashMap::new();
        for r in mapping_rows {
            mappings.insert(
                r.try_get("simplefin_account_id")?,
                (
                    r.try_get("tracking_mode")?,
                    r.try_get("linked_local_account_id")?,
                ),
            );
        }

        let mut categorizers: HashMap<String, ImportCategorizer> = HashMap::new();
        let mut uncat_ids: HashMap<String, String> = HashMap::new();
        let mut budget_currency: HashMap<String, String> = HashMap::new();

        apply_account_set_tx(
            &mut tx,
            &set,
            &mappings,
            cfg.include_pending,
            &mut stats,
            &mut budgets_touched,
            &mut new_uncat,
            &mut categorizers,
            &mut uncat_ids,
            &mut budget_currency,
        )
        .await?;

        let now = now_iso();
        sqlx::query(
            "UPDATE simplefin_connections SET last_sync_at = ?2, last_successful_update = ?2, \
             consecutive_errors = 0, last_error_code = NULL, last_error_message = NULL, \
             status = 'active', updated_at = ?2 WHERE connection_id = ?1",
        )
        .bind(connection_id)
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

        if !new_uncat.is_empty() {
            if let Some(jobs) = &self.jobs {
                let mut grouped: HashMap<String, Vec<String>> = HashMap::new();
                for (bid, tid) in &new_uncat {
                    grouped.entry(bid.clone()).or_default().push(tid.clone());
                }
                for (bid, ids) in grouped {
                    let opts = crate::ai::categorize::CategorizeRunOptions {
                        transaction_ids: Some(ids),
                        lane: Some(crate::jobs::LANE_BACKGROUND.to_string()),
                        ..Default::default()
                    };
                    let _ = crate::jobs::enqueue_categorize_job(jobs, &bid, &opts).await;
                }
            }
        }

        let summary = SimplefinSyncSummary {
            connection_id: connection_id.to_string(),
            added_count: stats.added,
            modified_count: stats.modified,
            merged_pending_count: stats.merged_pending,
            skipped_account_count: stats.skipped_account,
            skipped_currency_count: stats.skipped_currency,
            possible_manual_duplicates: stats.possible_manual_duplicates,
            status: "ok".to_string(),
            duration_ms: started.elapsed().as_millis() as i64,
            already_in_progress: false,
        };
        if let Ok(mut m) = self.runtime.last_summaries.lock() {
            m.insert(connection_id.to_string(), summary.clone());
        }
        Ok(summary)
    }

    pub async fn sync_now(
        &self,
        connection_id: Option<&str>,
    ) -> Result<Vec<SimplefinSyncSummary>, SimplefinError> {
        match connection_id {
            Some(id) => Ok(vec![self.sync_connection(id).await?]),
            None => {
                let ids: Vec<String> = sqlx::query_scalar(
                    "SELECT connection_id FROM simplefin_connections WHERE status = 'active' \
                     ORDER BY created_at ASC",
                )
                .fetch_all(self.pool())
                .await?;
                let mut out = Vec::new();
                for id in ids {
                    match self.sync_connection(&id).await {
                        Ok(s) => out.push(s),
                        Err(_) => out.push(SimplefinSyncSummary {
                            connection_id: id,
                            status: "error".to_string(),
                            ..Default::default()
                        }),
                    }
                }
                Ok(out)
            }
        }
    }

    pub async fn run_due_sync_pass(&self) -> Result<Vec<SimplefinSyncSummary>, SimplefinError> {
        let cfg = self.get_config().await?;
        if !cfg.auto_sync_enabled {
            return Ok(Vec::new());
        }
        let rows = sqlx::query_as::<_, super::service::SimplefinConnectionRow>(&format!(
            "SELECT {} FROM simplefin_connections WHERE status = 'active' ORDER BY created_at ASC",
            super::service::CONNECTION_COLS
        ))
        .fetch_all(self.pool())
        .await?;
        let now = Utc::now();
        let interval_secs = cfg.sync_interval_minutes.max(1) * 60;
        let mut due: Vec<String> = Vec::new();
        for r in rows {
            let is_due = match r.last_sync_at.as_deref() {
                None => true,
                Some(s) => match DateTime::parse_from_rfc3339(s) {
                    Ok(dt) => {
                        now.signed_duration_since(dt.with_timezone(&Utc))
                            .num_seconds()
                            >= interval_secs
                    }
                    Err(_) => true,
                },
            };
            if is_due {
                due.push(r.connection_id);
            }
        }
        let mut out = Vec::new();
        let mut synced_any = false;
        for (idx, id) in due.iter().enumerate() {
            if idx > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            if let Ok(s) = self.sync_connection(id).await {
                synced_any = true;
                out.push(s);
            }
        }
        if synced_any {
            sqlx::query(
                "UPDATE simplefin_settings SET last_auto_sync_at = ?1, updated_at = ?1 WHERE id = 1",
            )
            .bind(now_iso())
            .execute(self.pool())
            .await?;
        }
        Ok(out)
    }
}

#[allow(clippy::too_many_arguments)]
async fn apply_account_set_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    set: &AccountSet,
    mappings: &HashMap<String, (String, Option<String>)>,
    include_pending: bool,
    stats: &mut SyncApplyStats,
    budgets_touched: &mut BTreeSet<String>,
    new_uncat: &mut Vec<(String, String)>,
    categorizers: &mut HashMap<String, ImportCategorizer>,
    uncat_ids: &mut HashMap<String, String>,
    budget_currency: &mut HashMap<String, String>,
) -> Result<(), SimplefinError> {
    for acct in &set.accounts {
        let Some((tracking_mode, linked)) = mappings.get(&acct.id) else {
            continue;
        };
        if tracking_mode == "ignored" {
            continue;
        }
        let Some(linked_id) = linked else {
            continue;
        };
        let local_row =
            sqlx::query("SELECT id, budget_id, type, currency_code FROM accounts WHERE id = ?1")
                .bind(linked_id)
                .fetch_optional(&mut **tx)
                .await?;
        let Some(local_row) = local_row else {
            stats.skipped_account += 1;
            continue;
        };
        let la = LocalAccountInfo {
            id: local_row.try_get("id")?,
            budget_id: local_row.try_get("budget_id")?,
            account_type: local_row.try_get("type")?,
            currency_code: local_row.try_get("currency_code")?,
        };
        if !categorizers.contains_key(&la.budget_id) {
            let cat = ImportCategorizer::load_tx(tx, &la.budget_id).await?;
            categorizers.insert(la.budget_id.clone(), cat);
        }
        if !uncat_ids.contains_key(&la.budget_id) {
            let uncat = find_uncategorized_category_tx(
                tx,
                &la.budget_id,
                &mut crate::db::undo::Recorder::new(),
            )
            .await?;
            uncat_ids.insert(la.budget_id.clone(), uncat.id);
        }
        let uncat_id = uncat_ids.get(&la.budget_id).cloned().unwrap_or_default();
        if !budget_currency.contains_key(&la.budget_id) {
            let c: String = sqlx::query_scalar("SELECT currency_code FROM budgets WHERE id = ?1")
                .bind(&la.budget_id)
                .fetch_one(&mut **tx)
                .await?;
            budget_currency.insert(la.budget_id.clone(), c);
        }
        let b_ccy = budget_currency
            .get(&la.budget_id)
            .cloned()
            .unwrap_or_default();

        apply_account_tx(
            tx,
            &la,
            &b_ccy,
            acct,
            include_pending,
            stats,
            budgets_touched,
            new_uncat,
            categorizers.get(&la.budget_id),
            &uncat_id,
        )
        .await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn apply_account_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    la: &LocalAccountInfo,
    budget_ccy: &str,
    acct: &SfinAccount,
    include_pending: bool,
    stats: &mut SyncApplyStats,
    budgets_touched: &mut BTreeSet<String>,
    new_uncat: &mut Vec<(String, String)>,
    categorizer: Option<&ImportCategorizer>,
    uncat_id: &str,
) -> Result<(), SimplefinError> {
    let acct_ccy = acct
        .currency
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("http"));

    for t in &acct.transactions {
        let pending = t.is_pending();
        if pending && !include_pending {
            continue;
        }
        if let Some(ccy) = acct_ccy {
            if !ccy.eq_ignore_ascii_case(&la.currency_code) || !ccy.eq_ignore_ascii_case(budget_ccy)
            {
                stats.skipped_currency += 1;
                continue;
            }
        }
        let amount_minor = decimal_cents_rounded(t.amount).ok_or_else(|| {
            SimplefinError::InvalidInput("invalid SimpleFIN transaction amount".to_string())
        })?;
        let date = transaction_date(t, pending);
        let payee_display = {
            let trimmed = t.description.trim();
            if trimmed.is_empty() {
                "Unknown".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let raw_payee = t.description.clone();
        let resolved_category = categorizer.and_then(|cat| {
            resolve_rule_category(la, &payee_display, &raw_payee, amount_minor, cat)
        });
        let category_id = resolved_category
            .clone()
            .unwrap_or_else(|| uncat_id.to_string());
        let review_status = if resolved_category.is_some() {
            "ok"
        } else {
            "needs_review"
        };

        // 1. Exact external_id dedupe on same account.
        let existing = sqlx::query(
            "SELECT id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee, memo, \
             category_id, pending, is_cleared, is_reconciled, user_edited_fields_json, \
             review_status, plaid_pfc_primary, plaid_pfc_detailed \
             FROM transactions WHERE account_id = ?1 AND external_id = ?2",
        )
        .bind(&la.id)
        .bind(&t.id)
        .fetch_optional(&mut **tx)
        .await?;

        if let Some(ex) = existing {
            let tid: String = ex.try_get("id")?;
            let edited = edited_set(&ex.try_get::<String, _>("user_edited_fields_json")?);
            let edited_has = |f: &str| edited.iter().any(|x| x == f);
            let cur_date: String = ex.try_get("posted_date")?;
            let cur_amount: i64 = ex.try_get("amount_minor")?;
            let cur_payee: Option<String> = ex.try_get("payee_id")?;
            let cur_raw: String = ex.try_get("raw_payee")?;
            let cur_norm: Option<String> = ex.try_get("normalized_payee")?;
            let cur_memo: String = ex.try_get("memo")?;
            let cur_cat: Option<String> = ex.try_get("category_id")?;
            let cur_pending: i64 = ex.try_get("pending")?;
            let cur_cleared: i64 = ex.try_get("is_cleared")?;
            let is_reconciled: i64 = ex.try_get("is_reconciled")?;
            let cur_review: String = ex.try_get("review_status")?;
            let cur_pfc_p: Option<String> = ex.try_get("plaid_pfc_primary")?;
            let cur_pfc_d: Option<String> = ex.try_get("plaid_pfc_detailed")?;
            let split_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM transaction_splits WHERE transaction_id = ?1",
            )
            .bind(&tid)
            .fetch_one(&mut **tx)
            .await?;

            let mut next_date = if edited_has("posted_date") {
                cur_date.clone()
            } else {
                date.clone()
            };
            let mut next_amount = if edited_has("amount_minor") {
                cur_amount
            } else {
                amount_minor
            };
            let next_payee = if edited_has("payee_id") {
                cur_payee.clone()
            } else {
                upsert_payee_tx(
                    tx,
                    &la.budget_id,
                    &payee_display,
                    &mut crate::db::undo::Recorder::new(),
                )
                .await?
            };
            let next_norm = if edited_has("payee_id") {
                cur_norm.clone()
            } else {
                Some(crate::ledger::payees::normalize_payee(&payee_display))
            };
            let next_raw = raw_payee.clone();
            let next_memo = if edited_has("memo") {
                cur_memo.clone()
            } else {
                String::new()
            };
            let category_user_edited = edited_has("category_id");
            let cur_is_mapped = cur_cat
                .as_deref()
                .is_some_and(|c| c != uncat_id || category_user_edited);
            let (next_cat, mut next_review) = if category_user_edited || edited_has("splits") {
                (
                    cur_cat.clone(),
                    if cur_is_mapped {
                        cur_review.clone()
                    } else {
                        "needs_review".to_string()
                    },
                )
            } else if cur_is_mapped {
                (cur_cat.clone(), "ok".to_string())
            } else {
                (
                    Some(category_id.clone()),
                    if resolved_category.is_some() {
                        "ok".to_string()
                    } else {
                        "needs_review".to_string()
                    },
                )
            };
            let next_is_mapped = next_cat
                .as_deref()
                .is_some_and(|c| c != uncat_id || category_user_edited);
            if split_count > 0 && next_amount != cur_amount {
                next_amount = cur_amount;
                next_review = "needs_review".to_string();
            }
            if is_reconciled == 1 && (next_amount != cur_amount || next_date != cur_date) {
                next_amount = cur_amount;
                next_date = cur_date.clone();
                next_review = "needs_review".to_string();
            }
            if !next_is_mapped && is_reconciled == 0 && split_count == 0 {
                next_review = "needs_review".to_string();
            }
            let next_pending: i64 = if pending { 1 } else { 0 };
            let next_cleared: i64 = if pending { cur_cleared } else { 1 };

            let changed = next_date != cur_date
                || next_amount != cur_amount
                || next_payee != cur_payee
                || next_raw != cur_raw
                || next_norm != cur_norm
                || next_memo != cur_memo
                || next_cat != cur_cat
                || next_pending != cur_pending
                || next_cleared != cur_cleared
                || next_review != cur_review
                || cur_pfc_p.is_some()
                || cur_pfc_d.is_some();
            if changed {
                sqlx::query(
                    "UPDATE transactions SET posted_date = ?2, amount_minor = ?3, payee_id = ?4, \
                     raw_payee = ?5, normalized_payee = ?6, memo = ?7, category_id = ?8, \
                     pending = ?9, is_cleared = ?10, review_status = ?11, \
                     plaid_pfc_primary = NULL, plaid_pfc_detailed = NULL, updated_at = ?12 \
                     WHERE id = ?1",
                )
                .bind(&tid)
                .bind(&next_date)
                .bind(next_amount)
                .bind(&next_payee)
                .bind(&next_raw)
                .bind(&next_norm)
                .bind(&next_memo)
                .bind(&next_cat)
                .bind(next_pending)
                .bind(next_cleared)
                .bind(&next_review)
                .bind(now_iso())
                .execute(&mut **tx)
                .await?;
                stats.modified += 1;
                budgets_touched.insert(la.budget_id.clone());
                if cur_pending == 1 && next_pending == 0 {
                    stats.merged_pending += 1;
                }
                if next_review == "needs_review" {
                    new_uncat.push((la.budget_id.clone(), tid));
                }
            }
            continue;
        }

        // 2. Pending -> posted merge (only when pending rows are being tracked).
        if !pending && include_pending {
            let pending_row = sqlx::query(
                "SELECT id, posted_date, amount_minor, payee_id, normalized_payee, memo, \
                 category_id, user_edited_fields_json, review_status \
                 FROM transactions WHERE account_id = ?1 AND source = 'simplefin' AND pending = 1 \
                 AND amount_minor = ?2 AND ABS(julianday(posted_date) - julianday(?3)) <= 3 \
                 ORDER BY created_at ASC LIMIT 1",
            )
            .bind(&la.id)
            .bind(amount_minor)
            .bind(&date)
            .fetch_optional(&mut **tx)
            .await?;
            if let Some(pr) = pending_row {
                let pid: String = pr.try_get("id")?;
                let edited = edited_set(&pr.try_get::<String, _>("user_edited_fields_json")?);
                let edited_has = |f: &str| edited.iter().any(|x| x == f);
                let cur_date: String = pr.try_get("posted_date")?;
                let cur_amount: i64 = pr.try_get("amount_minor")?;
                let cur_payee: Option<String> = pr.try_get("payee_id")?;
                let cur_norm: Option<String> = pr.try_get("normalized_payee")?;
                let cur_memo: String = pr.try_get("memo")?;
                let cur_cat: Option<String> = pr.try_get("category_id")?;
                let split_count: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM transaction_splits WHERE transaction_id = ?1",
                )
                .bind(&pid)
                .fetch_one(&mut **tx)
                .await?;
                let mut next_date = if edited_has("posted_date") {
                    cur_date.clone()
                } else {
                    date.clone()
                };
                let mut next_amount = if edited_has("amount_minor") {
                    cur_amount
                } else {
                    amount_minor
                };
                let next_payee = if edited_has("payee_id") {
                    cur_payee.clone()
                } else {
                    upsert_payee_tx(
                        tx,
                        &la.budget_id,
                        &payee_display,
                        &mut crate::db::undo::Recorder::new(),
                    )
                    .await?
                };
                let next_norm = if edited_has("payee_id") {
                    cur_norm.clone()
                } else {
                    Some(crate::ledger::payees::normalize_payee(&payee_display))
                };
                let next_memo = if edited_has("memo") {
                    cur_memo.clone()
                } else {
                    String::new()
                };
                let category_user_edited = edited_has("category_id");
                let cur_is_mapped = cur_cat
                    .as_deref()
                    .is_some_and(|c| c != uncat_id || category_user_edited);
                let mut next_review = if cur_is_mapped {
                    "ok".to_string()
                } else {
                    "needs_review".to_string()
                };
                let next_cat = if category_user_edited || edited_has("splits") || cur_is_mapped {
                    cur_cat.clone()
                } else {
                    if resolved_category.is_some() {
                        next_review = "ok".to_string();
                    }
                    Some(category_id.clone())
                };
                if split_count > 0 && next_amount != cur_amount {
                    next_amount = cur_amount;
                    next_review = "needs_review".to_string();
                }
                if next_date.is_empty() {
                    next_date = today_utc();
                }
                sqlx::query(
                    "UPDATE transactions SET external_id = ?2, pending = 0, is_cleared = 1, \
                     posted_date = ?3, amount_minor = ?4, payee_id = ?5, raw_payee = ?6, \
                     normalized_payee = ?7, memo = ?8, category_id = ?9, review_status = ?10, \
                     plaid_pfc_primary = NULL, plaid_pfc_detailed = NULL, updated_at = ?11 \
                     WHERE id = ?1",
                )
                .bind(&pid)
                .bind(&t.id)
                .bind(&next_date)
                .bind(next_amount)
                .bind(&next_payee)
                .bind(&raw_payee)
                .bind(&next_norm)
                .bind(&next_memo)
                .bind(&next_cat)
                .bind(&next_review)
                .bind(now_iso())
                .execute(&mut **tx)
                .await?;
                stats.merged_pending += 1;
                budgets_touched.insert(la.budget_id.clone());
                if next_review == "needs_review" {
                    new_uncat.push((la.budget_id.clone(), pid));
                }
                continue;
            }
        }

        // 3. Brand-new insert.
        let payee_id = upsert_payee_tx(
            tx,
            &la.budget_id,
            &payee_display,
            &mut crate::db::undo::Recorder::new(),
        )
        .await?;
        let norm_payee = Some(crate::ledger::payees::normalize_payee(&payee_display));
        let mut final_review = review_status.to_string();
        if !pending && find_manual_duplicate_tx(tx, &la.id, &date, amount_minor).await? {
            final_review = "needs_review".to_string();
            stats.possible_manual_duplicates += 1;
        }
        let id = new_id();
        let now = now_iso();
        sqlx::query(
            "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, \
             payee_id, raw_payee, normalized_payee, memo, is_cleared, pending, source, \
             is_opening_balance, external_id, category_id, user_edited_fields_json, \
             review_status, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'simplefin', 0, ?12, ?13, \
             '[]', ?14, ?15, ?15)",
        )
        .bind(&id)
        .bind(&la.budget_id)
        .bind(&la.id)
        .bind(&date)
        .bind(amount_minor)
        .bind(&payee_id)
        .bind(&raw_payee)
        .bind(&norm_payee)
        .bind("")
        .bind(if pending { 0i64 } else { 1i64 })
        .bind(if pending { 1i64 } else { 0i64 })
        .bind(&t.id)
        .bind(&category_id)
        .bind(&final_review)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        stats.added += 1;
        budgets_touched.insert(la.budget_id.clone());
        if final_review == "needs_review" {
            new_uncat.push((la.budget_id.clone(), id));
        }
    }
    Ok(())
}
