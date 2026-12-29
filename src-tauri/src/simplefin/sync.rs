use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use chrono::{DateTime, Utc};
use sqlx::Row;

use crate::connectors::http::sanitize_display_message;
use crate::connectors::ingest::{
    find_bank_txn_by_external_tx, find_simplefin_pending_txn_for_merge_tx, insert_bank_txn_tx,
    merge_pending_bank_txn_tx, resolve_rule_category, today_utc_date, uncategorized_category_id_tx,
    update_bank_txn_tx, BankSource, IncomingBankTxn, IngestPolicy, PendingMergePolicy,
};
use crate::connectors::sync::{run_due_pass, sync_due, ConnectionTable, InFlightGuard};
use crate::ledger::decimal_cents_rounded;
use crate::ledger::now_iso;
use crate::rules::service::ImportCategorizer;

use super::error::SimplefinError;
use super::service::{access_url_key, upsert_accounts_tx, SimplefinService};
use super::types::{AccountSet, SfinAccount, SfinTransaction, SimplefinSyncSummary};

pub type LocalAccountInfo = crate::connectors::sync::LocalAccountInfo;

#[derive(Default)]
struct SyncApplyStats {
    added: i64,
    modified: i64,
    merged_pending: i64,
    skipped_account: i64,
    skipped_currency: i64,
    possible_manual_duplicates: i64,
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
    today_utc_date()
}

impl SimplefinService {
    async fn mark_connection_reauth(
        &self,
        connection_id: &str,
        code: &str,
        msg: &str,
    ) -> Result<(), SimplefinError> {
        crate::connectors::sync::mark_connection_reauth(
            self.pool(),
            ConnectionTable::SimplefinConnections,
            connection_id,
            Some(code),
            msg,
        )
        .await?;
        Ok(())
    }

    async fn record_transient_error(
        &self,
        connection_id: &str,
        code: Option<String>,
        msg: &str,
    ) -> Result<(), SimplefinError> {
        let warn_msg = if msg.trim().is_empty() {
            "SimpleFIN sync failed (transient); will retry on next scheduled sync.".to_string()
        } else {
            msg.to_string()
        };
        crate::connectors::sync::record_transient_error(
            self.pool(),
            ConnectionTable::SimplefinConnections,
            connection_id,
            code.as_deref(),
            &warn_msg,
            false,
        )
        .await?;
        Ok(())
    }

    pub async fn sync_connection(
        &self,
        connection_id: &str,
    ) -> Result<SimplefinSyncSummary, SimplefinError> {
        let started = Instant::now();
        let Some(_guard) = InFlightGuard::try_acquire(&self.runtime.inflight_syncs, connection_id)
        else {
            return Ok(SimplefinSyncSummary {
                connection_id: connection_id.to_string(),
                status: "ok".to_string(),
                already_in_progress: true,
                duration_ms: started.elapsed().as_millis() as i64,
                ..Default::default()
            });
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
            if sync_due(r.last_sync_at.as_deref(), now, interval_secs) {
                due.push(r.connection_id);
            }
        }
        let svc = self.clone();
        let out = run_due_pass(due, std::time::Duration::from_millis(500), move |id| {
            let svc = svc.clone();
            async move { svc.sync_connection(&id).await.ok() }
        })
        .await;
        if !out.is_empty() {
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
            let uncat_id = uncategorized_category_id_tx(tx, &la.budget_id).await?;
            uncat_ids.insert(la.budget_id.clone(), uncat_id);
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

fn simplefin_ingest_policy() -> IngestPolicy {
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

fn simplefin_pending_merge_policy() -> PendingMergePolicy {
    PendingMergePolicy {
        protect_category_when_edited_or_splits: true,
        refresh_payee_on_merge: true,
        update_memo_on_merge: true,
        revert_amount_on_split_conflict: true,
        clear_pfc: true,
        reset_source_deleted: false,
        set_pending_transaction_id: false,
        date_fallback_today: true,
    }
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
            resolve_rule_category(la, &payee_display, &raw_payee, "", amount_minor, cat)
        });
        let incoming = IncomingBankTxn {
            external_id: t.id.clone(),
            account_id: la.id.clone(),
            budget_id: la.budget_id.clone(),
            posted_date: date.clone(),
            amount_minor,
            payee_display: payee_display.clone(),
            raw_payee,
            memo: String::new(),
            pending,
            pending_transaction_id: None,
            pfc_primary: None,
            pfc_detailed: None,
            resolved_category_id: resolved_category,
            uncategorized_category_id: uncat_id.to_string(),
        };

        // 1. Exact external_id dedupe on same account.
        if let Some(existing) = find_bank_txn_by_external_tx(tx, &la.id, &t.id).await? {
            let outcome =
                update_bank_txn_tx(tx, &existing, &incoming, &simplefin_ingest_policy()).await?;
            if outcome.updated {
                stats.modified += 1;
                budgets_touched.insert(la.budget_id.clone());
                if outcome.pending_to_posted {
                    stats.merged_pending += 1;
                }
                if outcome.review_status == "needs_review" {
                    new_uncat.push((la.budget_id.clone(), existing.id));
                }
            }
            continue;
        }

        // 2. Pending -> posted merge (only when pending rows are being tracked).
        if !pending && include_pending {
            if let Some(pr) =
                find_simplefin_pending_txn_for_merge_tx(tx, &la.id, amount_minor, &date).await?
            {
                let outcome = merge_pending_bank_txn_tx(
                    tx,
                    &pr,
                    &incoming,
                    &simplefin_pending_merge_policy(),
                )
                .await?;
                stats.merged_pending += 1;
                budgets_touched.insert(la.budget_id.clone());
                if outcome.review_status == "needs_review" {
                    new_uncat.push((la.budget_id.clone(), pr.id));
                }
                continue;
            }
        }

        // 3. Brand-new insert.
        let outcome = insert_bank_txn_tx(tx, &incoming, &simplefin_ingest_policy()).await?;
        stats.added += 1;
        budgets_touched.insert(la.budget_id.clone());
        if outcome.possible_manual_duplicate {
            stats.possible_manual_duplicates += 1;
        }
        if outcome.final_review_status == "needs_review" {
            new_uncat.push((la.budget_id.clone(), outcome.id));
        }
    }
    Ok(())
}
