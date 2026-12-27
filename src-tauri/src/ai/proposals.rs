//! AI action proposals: pending-only model writes, click-to-apply atomic execution via M1 domain
//! helpers + `change_batches` inverse recorder, optimistic `base_revision` concurrency, expiry, reject,
//! and semantic rebase (re-preview) that never clobbers concurrent user edits.

use std::collections::{BTreeMap, HashMap};

use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, SqlitePool};

use crate::budget::allocations::apply_absolute_budgeted_map_tx;
use crate::db::undo::{finish_budget_mutation_tx, Recorder};
use crate::ledger::categories::get_category_tx;
use crate::ledger::models::UpdateTransactionInput;
use crate::ledger::transactions::{get_transaction_tx, splits_for_txn_tx, update_transaction_tx};
use crate::ledger::{new_id, validate_ym};

use super::budget_plan::{recompute_budget_plan_for_rebase, BudgetPlanPreview};
use super::privacy::load_category_prompt_entries;
use super::AiError;

pub const PROPOSAL_SOURCE_DEFAULT: &str = "ai_proposal";
const MAX_RECATEGORIZE_ITEMS: usize = 100;

#[derive(Debug, Clone, FromRow)]
pub struct ProposalRow {
    pub id: String,
    pub budget_id: String,
    pub kind: String,
    pub status: String,
    pub title: String,
    pub rationale: String,
    pub payload_json: String,
    pub preview_diff_json: String,
    pub base_revision: i64,
    pub applied_batch_id: Option<String>,
    pub source: String,
    pub expires_at: String,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

const PROPOSAL_COLS: &str =
    "id, budget_id, kind, status, title, rationale, payload_json, preview_diff_json, \
     base_revision, applied_batch_id, source, expires_at, created_at, resolved_at";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProposalView {
    pub id: String,
    pub budget_id: String,
    pub kind: String,
    pub status: String,
    pub title: String,
    pub rationale: String,
    pub payload: Value,
    pub preview_diff: Value,
    pub base_revision: i64,
    pub applied_batch_id: Option<String>,
    pub source: String,
    pub expires_at: String,
    pub created_at: String,
    pub resolved_at: Option<String>,
    pub is_stale: bool,
    pub batch_undone: bool,
}

fn iso_in(hours: i64) -> String {
    (Utc::now() + ChronoDuration::hours(hours)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn current_iso_z() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn validate_kind(kind: &str) -> Result<(), AiError> {
    if matches!(kind, "budget_plan" | "recategorize" | "allocation" | "rule") {
        Ok(())
    } else {
        Err(AiError::Config(format!(
            "unsupported proposal kind '{kind}'"
        )))
    }
}

async fn row_to_view(
    pool: &SqlitePool,
    row: ProposalRow,
    current_rev: i64,
) -> Result<AiProposalView, AiError> {
    let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or_else(|_| json!({}));
    let preview_diff: Value =
        serde_json::from_str(&row.preview_diff_json).unwrap_or_else(|_| json!({}));
    let batch_undone = match &row.applied_batch_id {
        Some(bid) => {
            let undone: Option<Option<String>> =
                sqlx::query_scalar("SELECT undone_at FROM change_batches WHERE id = ?1")
                    .bind(bid)
                    .fetch_optional(pool)
                    .await?;
            undone.flatten().is_some()
        }
        None => false,
    };
    Ok(AiProposalView {
        id: row.id,
        budget_id: row.budget_id,
        kind: row.kind,
        status: row.status.clone(),
        title: row.title,
        rationale: row.rationale,
        payload,
        preview_diff,
        base_revision: row.base_revision,
        applied_batch_id: row.applied_batch_id,
        source: row.source,
        expires_at: row.expires_at,
        created_at: row.created_at,
        resolved_at: row.resolved_at,
        is_stale: row.status == "pending" && current_rev != row.base_revision,
        batch_undone,
    })
}

pub async fn get_proposal_row_by_id(
    pool: &SqlitePool,
    proposal_id: &str,
) -> Result<Option<ProposalRow>, AiError> {
    Ok(sqlx::query_as::<_, ProposalRow>(&format!(
        "SELECT {PROPOSAL_COLS} FROM ai_proposals WHERE id = ?1"
    ))
    .bind(proposal_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn expire_overdue_proposals(
    pool: &SqlitePool,
    budget_id: Option<&str>,
) -> Result<(), AiError> {
    let now = current_iso_z();
    match budget_id {
        Some(bid) => {
            sqlx::query(
                "UPDATE ai_proposals SET status = 'expired', resolved_at = ?1 WHERE status = 'pending' AND expires_at <= ?1 AND budget_id = ?2",
            )
            .bind(&now)
            .bind(bid)
            .execute(pool)
            .await?;
        }
        None => {
            sqlx::query(
                "UPDATE ai_proposals SET status = 'expired', resolved_at = ?1 WHERE status = 'pending' AND expires_at <= ?1",
            )
            .bind(&now)
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn create_proposal_inner(
    pool: &SqlitePool,
    budget_id: &str,
    kind: &str,
    title: &str,
    rationale: &str,
    payload: &Value,
    preview_diff: &Value,
    source: &str,
) -> Result<AiProposalView, AiError> {
    create_proposal_inner_with_id(
        pool,
        None,
        budget_id,
        kind,
        title,
        rationale,
        payload,
        preview_diff,
        source,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn create_proposal_inner_with_id(
    pool: &SqlitePool,
    id: Option<String>,
    budget_id: &str,
    kind: &str,
    title: &str,
    rationale: &str,
    payload: &Value,
    preview_diff: &Value,
    source: &str,
) -> Result<AiProposalView, AiError> {
    validate_kind(kind)?;
    if title.trim().is_empty() {
        return Err(AiError::Config("proposal title must not be empty".into()));
    }
    let id = id.unwrap_or_else(new_id);
    let mut tx = pool.begin().await?;
    let base_revision: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(budget_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AiError::Config(format!("budget {budget_id} not found")))?;
    let now = current_iso_z();
    let expires_at = iso_in(72);
    sqlx::query(
        "INSERT INTO ai_proposals (id, budget_id, kind, status, title, rationale, payload_json, preview_diff_json, \
         base_revision, applied_batch_id, source, expires_at, created_at, resolved_at) \
         VALUES (?1, ?2, ?3, 'pending', ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, ?11, NULL)",
    )
    .bind(&id)
    .bind(budget_id)
    .bind(kind)
    .bind(title.trim().chars().take(200).collect::<String>())
    .bind(rationale.chars().take(4000).collect::<String>())
    .bind(serde_json::to_string(payload).map_err(|e| AiError::Config(format!("payload json: {e}")))?)
    .bind(serde_json::to_string(preview_diff).map_err(|e| AiError::Config(format!("diff json: {e}")))?)
    .bind(base_revision)
    .bind(if source.trim().is_empty() { PROPOSAL_SOURCE_DEFAULT } else { source })
    .bind(&expires_at)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_ai_proposal_inner(pool, &id).await
}

pub async fn get_ai_proposal_inner(
    pool: &SqlitePool,
    proposal_id: &str,
) -> Result<AiProposalView, AiError> {
    expire_overdue_proposals(pool, None).await?;
    let row = get_proposal_row_by_id(pool, proposal_id)
        .await?
        .ok_or_else(|| AiError::Config(format!("proposal {proposal_id} not found")))?;
    let rev: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(&row.budget_id)
        .fetch_one(pool)
        .await?;
    row_to_view(pool, row, rev).await
}

pub async fn list_ai_proposals_inner(
    pool: &SqlitePool,
    budget_id: &str,
    status: Option<&str>,
    limit: Option<i64>,
) -> Result<Vec<AiProposalView>, AiError> {
    expire_overdue_proposals(pool, Some(budget_id)).await?;
    let limit = limit.unwrap_or(100).clamp(1, 500);
    let rows = if let Some(st) = status.filter(|s| !s.trim().is_empty()) {
        sqlx::query_as::<_, ProposalRow>(&format!(
            "SELECT {PROPOSAL_COLS} FROM ai_proposals WHERE budget_id = ?1 AND status = ?2 ORDER BY created_at DESC, rowid DESC LIMIT ?3"
        ))
        .bind(budget_id)
        .bind(st)
        .bind(limit)
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as::<_, ProposalRow>(&format!(
            "SELECT {PROPOSAL_COLS} FROM ai_proposals WHERE budget_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT ?2"
        ))
        .bind(budget_id)
        .bind(limit)
        .fetch_all(pool)
        .await?
    };
    let current_rev: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(budget_id)
        .fetch_optional(pool)
        .await?
        .unwrap_or(0);
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(row_to_view(pool, r, current_rev).await?);
    }
    Ok(out)
}

fn empty_update_input(category_id: String) -> UpdateTransactionInput {
    UpdateTransactionInput {
        posted_date: None,
        amount_minor: None,
        payee_name: None,
        payee_id: None,
        memo: None,
        category_id: Some(category_id),
        clear_category: Some(false),
        is_cleared: None,
        review_status: None,
        splits: None,
        clear_splits: Some(false),
    }
}

pub async fn apply_ai_proposal_inner(
    pool: &SqlitePool,
    proposal_id: &str,
) -> Result<AiProposalView, AiError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query_as::<_, ProposalRow>(&format!(
        "SELECT {PROPOSAL_COLS} FROM ai_proposals WHERE id = ?1"
    ))
    .bind(proposal_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AiError::Config(format!("proposal {proposal_id} not found")))?;

    if row.status == "pending" && row.expires_at.as_str() <= current_iso_z().as_str() {
        sqlx::query("UPDATE ai_proposals SET status = 'expired', resolved_at = ?2 WHERE id = ?1")
            .bind(&row.id)
            .bind(current_iso_z())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(AiError::Config(format!(
            "proposal_expired: proposal {proposal_id} has expired and cannot be applied"
        )));
    }
    if row.status != "pending" {
        return Err(AiError::Config(format!(
            "proposal_not_pending: proposal status is '{}' (only pending proposals can be applied)",
            row.status
        )));
    }

    let budget_id = row.budget_id.clone();
    let current_rev: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(&budget_id)
        .fetch_one(&mut *tx)
        .await?;
    if current_rev != row.base_revision {
        return Err(AiError::Config(format!(
            "proposal_stale: proposal base revision {} differs from current budget revision {}; re-preview against current data before applying",
            row.base_revision, current_rev
        )));
    }

    let payload: Value = serde_json::from_str(&row.payload_json)
        .map_err(|_| AiError::Config("proposal payload_json is malformed".into()))?;
    let mut recorder = Recorder::new();

    match row.kind.as_str() {
        "budget_plan" | "allocation" => {
            let month = payload
                .get("month")
                .and_then(Value::as_str)
                .ok_or_else(|| AiError::Config("budget proposal payload missing month".into()))?;
            validate_ym(month)?;
            let arr = payload
                .get("allocations")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    AiError::Config("budget proposal payload missing allocations".into())
                })?;
            if arr.is_empty() {
                return Err(AiError::Config("budget proposal has no allocations".into()));
            }
            let mut desired: HashMap<String, i64> = HashMap::new();
            for item in arr {
                let cid = item
                    .get("categoryId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AiError::Config("allocation item missing categoryId".into()))?
                    .to_string();
                let amt = item
                    .get("budgetedMinor")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| {
                        AiError::Config("allocation item missing budgetedMinor".into())
                    })?;
                if amt < 0 {
                    return Err(AiError::Config(format!(
                        "allocation amount for {cid} must be non-negative cents"
                    )));
                }
                desired.insert(cid, amt);
            }
            apply_absolute_budgeted_map_tx(
                &mut tx,
                &budget_id,
                month,
                &desired,
                "AI budget proposal",
                &mut recorder,
            )
            .await?;
        }
        "recategorize" => {
            let arr = payload
                .get("recategorizations")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    AiError::Config("recategorize payload missing recategorizations".into())
                })?;
            if arr.is_empty() {
                return Err(AiError::Config("recategorize proposal is empty".into()));
            }
            if arr.len() > 500 {
                return Err(AiError::Config("too many recategorization items".into()));
            }
            let mut seen = std::collections::HashSet::new();
            for item in arr {
                let tid = item
                    .get("transactionId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        AiError::Config("recategorization item missing transactionId".into())
                    })?;
                let cid = item
                    .get("categoryId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        AiError::Config("recategorization item missing categoryId".into())
                    })?;
                if !seen.insert(tid.to_string()) {
                    continue;
                }
                let txn = get_transaction_tx(&mut tx, tid)
                    .await?
                    .filter(|t| {
                        t.budget_id == budget_id
                            && t.source_deleted_at.is_none()
                            && t.transfer_pair_id.is_none()
                            && t.is_opening_balance == 0
                    })
                    .ok_or_else(|| {
                        AiError::Config(format!(
                            "transaction {tid} no longer exists or is not eligible for recategorization"
                        ))
                    })?;
                let splits = splits_for_txn_tx(&mut tx, tid).await?;
                if !splits.is_empty() {
                    return Err(AiError::Config(format!(
                        "transaction {tid} now has splits; cannot apply single-category proposal"
                    )));
                }
                let cat = get_category_tx(&mut tx, cid)
                    .await?
                    .filter(|c| c.budget_id == budget_id && c.is_archived == 0)
                    .ok_or_else(|| {
                        AiError::Config(format!(
                            "category {cid} is not an active category in budget"
                        ))
                    })?;
                let _ = cat;
                let input = empty_update_input(cid.to_string());
                update_transaction_tx(&mut tx, &txn.id, &input, false, &mut recorder).await?;
            }
        }
        other => {
            return Err(AiError::Unsupported(format!(
                "proposal kind '{other}' has no deterministic executor"
            )))
        }
    }

    // One inverse batch, one revision bump, cache refresh — all in this single SQLite transaction.
    let batch = finish_budget_mutation_tx(
        &mut tx,
        &budget_id,
        &row.title,
        PROPOSAL_SOURCE_DEFAULT,
        recorder,
    )
    .await?;
    let batch_id = batch.map(|b| b.id);
    sqlx::query(
        "UPDATE ai_proposals SET status = 'applied', applied_batch_id = ?2, resolved_at = ?3 WHERE id = ?1 AND status = 'pending'",
    )
    .bind(&row.id)
    .bind(&batch_id)
    .bind(current_iso_z())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_ai_proposal_inner(pool, proposal_id).await
}

pub async fn reject_ai_proposal_inner(
    pool: &SqlitePool,
    proposal_id: &str,
) -> Result<AiProposalView, AiError> {
    let row = get_proposal_row_by_id(pool, proposal_id)
        .await?
        .ok_or_else(|| AiError::Config(format!("proposal {proposal_id} not found")))?;
    if row.status == "applied" {
        return Err(AiError::Config(format!(
            "proposal_not_pending: applied proposal {proposal_id} cannot be rejected; use undo instead"
        )));
    }
    if row.status != "rejected" {
        sqlx::query("UPDATE ai_proposals SET status = 'rejected', resolved_at = ?2 WHERE id = ?1")
            .bind(&row.id)
            .bind(current_iso_z())
            .execute(pool)
            .await?;
    }
    get_ai_proposal_inner(pool, proposal_id).await
}

pub async fn rebase_ai_proposal_inner(
    pool: &SqlitePool,
    proposal_id: &str,
) -> Result<AiProposalView, AiError> {
    let row = get_proposal_row_by_id(pool, proposal_id)
        .await?
        .ok_or_else(|| AiError::Config(format!("proposal {proposal_id} not found")))?;
    if row.status == "applied" || row.status == "rejected" {
        return Err(AiError::Config(format!(
            "cannot rebase proposal with status '{}'",
            row.status
        )));
    }

    let old_payload: Value = serde_json::from_str(&row.payload_json).unwrap_or_else(|_| json!({}));
    let old_diff: Value =
        serde_json::from_str(&row.preview_diff_json).unwrap_or_else(|_| json!({}));
    let new_expires = iso_in(72);

    let (new_payload, new_diff) = match row.kind.as_str() {
        "budget_plan" | "allocation" => {
            let existing_preview: BudgetPlanPreview = serde_json::from_value(old_diff.clone())
                .map_err(|e| AiError::Config(format!("stored budget preview malformed: {e}")))?;
            let month =
                payload_month(&old_payload).unwrap_or_else(|| existing_preview.month.clone());
            validate_ym(&month)?;
            let reserve = old_payload
                .get("reserveMinor")
                .and_then(Value::as_i64)
                .unwrap_or(existing_preview.reserve_minor);
            let mut weights: BTreeMap<String, i64> = existing_preview
                .items
                .iter()
                .map(|it| (it.category_id.clone(), it.proposed_budgeted_minor))
                .collect();
            if let Some(arr) = old_payload.get("allocations").and_then(Value::as_array) {
                for item in arr {
                    if let (Some(cid), Some(amt)) = (
                        item.get("categoryId").and_then(Value::as_str),
                        item.get("budgetedMinor").and_then(Value::as_i64),
                    ) {
                        weights.insert(cid.to_string(), amt);
                    }
                }
            }
            recompute_budget_plan_for_rebase(
                pool,
                &row.budget_id,
                &month,
                reserve,
                &weights,
                &existing_preview,
            )
            .await?
        }
        "recategorize" => {
            let prev_map: BTreeMap<String, String> = old_payload
                .get("previousCategoryById")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            let diff_from: BTreeMap<String, String> = old_diff
                .get("items")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|it| {
                            let tid = it.get("transactionId")?.as_str()?.to_string();
                            let fc = it.get("fromCategoryId")?.as_str()?.to_string();
                            Some((tid, fc))
                        })
                        .collect()
                })
                .unwrap_or_default();

            let cats = load_category_prompt_entries(pool, &row.budget_id).await?;
            let cat_dir: HashMap<String, String> =
                cats.into_iter().map(|c| (c.id, c.direction)).collect();
            let all_cat_names: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
                "SELECT id, name FROM categories WHERE budget_id = ?1",
            )
            .bind(&row.budget_id)
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect();

            let mut new_recats: Vec<Value> = Vec::new();
            let mut new_items: Vec<Value> = Vec::new();
            let mut new_prev_map = serde_json::Map::new();
            let mut seen = std::collections::HashSet::new();

            if let Some(arr) = old_payload
                .get("recategorizations")
                .and_then(Value::as_array)
            {
                for item in arr {
                    let Some(tid) = item.get("transactionId").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(cid) = item.get("categoryId").and_then(Value::as_str) else {
                        continue;
                    };
                    if !seen.insert(tid.to_string()) || new_recats.len() >= MAX_RECATEGORIZE_ITEMS {
                        continue;
                    }
                    let Some(cat_dir_val) = cat_dir.get(cid) else {
                        continue;
                    };
                    type RebaseTxnRow = (
                        Option<String>,
                        Option<String>,
                        i64,
                        String,
                        i64,
                        i64,
                        i64,
                        i64,
                        String,
                        i64,
                    );
                    let txn: Option<RebaseTxnRow> =
                        sqlx::query_as(
                            "SELECT t.category_id, t.transfer_pair_id, t.is_opening_balance, t.posted_date, t.amount_minor, \
                             CASE WHEN EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id) THEN 1 ELSE 0 END, \
                             CASE WHEN t.source_deleted_at IS NULL THEN 0 ELSE 1 END, a.type = 'credit_card', t.raw_payee, t.is_reconciled \
                             FROM transactions t JOIN accounts a ON a.id = t.account_id \
                             WHERE t.id = ?1 AND t.budget_id = ?2",
                        )
                        .bind(tid)
                        .bind(&row.budget_id)
                        .fetch_optional(pool)
                        .await?;
                    let Some((
                        cur_cat,
                        pair_id,
                        opening,
                        posted,
                        amount,
                        has_splits,
                        deleted,
                        is_card,
                        payee,
                        is_reconciled,
                    )) = txn
                    else {
                        continue;
                    };
                    // Drop rows user manually edited, deleted, made split/transfer, or reconciled-changed category on.
                    let expected_prev = prev_map
                        .get(tid)
                        .cloned()
                        .or_else(|| diff_from.get(tid).cloned());
                    let cur_cat_str = cur_cat.unwrap_or_default();
                    if pair_id.is_some()
                        || opening != 0
                        || has_splits != 0
                        || deleted != 0
                        || is_reconciled != 0
                        || cur_cat_str == cid
                    {
                        continue;
                    }
                    if let Some(exp_prev) = expected_prev {
                        if cur_cat_str != exp_prev {
                            // User manually edited category since proposal creation -> never clobber.
                            continue;
                        }
                    }
                    if cat_dir_val.as_str() == "income" && (amount <= 0 || is_card != 0) {
                        continue;
                    }
                    let from_name = if cur_cat_str.is_empty() {
                        "Uncategorized".to_string()
                    } else {
                        all_cat_names
                            .get(&cur_cat_str)
                            .cloned()
                            .unwrap_or_else(|| "Uncategorized".into())
                    };
                    let to_name = all_cat_names
                        .get(cid)
                        .cloned()
                        .unwrap_or_else(|| "Category".into());
                    new_prev_map.insert(tid.to_string(), Value::String(cur_cat_str.clone()));
                    new_recats.push(json!({ "transactionId": tid, "categoryId": cid }));
                    new_items.push(json!({
                        "transactionId": tid,
                        "date": posted,
                        "payee": payee,
                        "amountMinor": amount,
                        "fromCategoryId": cur_cat_str,
                        "fromCategoryName": from_name,
                        "toCategoryId": cid,
                        "toCategoryName": to_name,
                    }));
                }
            }
            if new_recats.is_empty() {
                return Err(AiError::Config(
                    "validation_error: no recategorizations remain applicable after re-preview (user edits were left untouched)"
                        .into(),
                ));
            }
            (
                json!({
                    "recategorizations": new_recats,
                    "previousCategoryById": new_prev_map,
                }),
                json!({
                    "kind": "recategorize",
                    "count": new_items.len(),
                    "items": new_items,
                }),
            )
        }
        other => {
            return Err(AiError::Unsupported(format!(
                "proposal kind '{other}' cannot be rebased"
            )))
        }
    };

    let mut tx = pool.begin().await?;
    let base_revision: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(&row.budget_id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE ai_proposals SET status = 'pending', payload_json = ?2, preview_diff_json = ?3, base_revision = ?4, \
         expires_at = ?5, resolved_at = NULL WHERE id = ?1",
    )
    .bind(&row.id)
    .bind(serde_json::to_string(&new_payload).unwrap_or_else(|_| "{}".into()))
    .bind(serde_json::to_string(&new_diff).unwrap_or_else(|_| "{}".into()))
    .bind(base_revision)
    .bind(&new_expires)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_ai_proposal_inner(pool, proposal_id).await
}

fn payload_month(payload: &Value) -> Option<String> {
    payload
        .get("month")
        .and_then(Value::as_str)
        .map(str::to_string)
}
