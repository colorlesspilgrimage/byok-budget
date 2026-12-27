//! AI transaction categorization: candidate selection, batching, strict validation,
//! optimistic landing (review vs auto-apply), accept/reject workflows, and usage logging.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, QueryBuilder, SqlitePool};
use tokio_util::sync::CancellationToken;

use crate::db::undo::{fetch_row_by_pk, finish_budget_mutation_tx, Recorder, TableName};
use crate::ledger::categories::get_category_tx;
use crate::ledger::payees::upsert_payee_tx;
use crate::ledger::{is_cash_account_type, new_id, now_iso};
use crate::rules::service::remember_merchant_tx;
use crate::secrets::SecretStore;

use super::privacy::{
    build_categorization_prompt, compute_safe_batch_size, load_category_prompt_entries,
    load_privacy_scope, AccountAliasRow, CandidateBatchRow, CategoryPromptEntry, PrivacyScope,
};
use super::schema::CategorizationBatchOut;
use super::store::{
    build_gateway_for_provider, estimate_batch_cost_micros, get_provider_row, load_settings,
    month_non_local_spend_micros, resolve_route,
};
use super::{AiError, InferenceGateway};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorizeRunOptions {
    #[serde(default)]
    pub transaction_ids: Option<Vec<String>>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub batch_size: Option<i64>,
    #[serde(default)]
    pub lane: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorizeSummary {
    pub candidate_count: i64,
    pub processed_count: i64,
    pub suggested_count: i64,
    pub auto_applied_count: i64,
    pub skipped_count: i64,
    pub invalid_items: i64,
    pub batch_count: i64,
    pub estimated_cost_micros: i64,
    pub cost_cap_reached: bool,
    pub cancelled: bool,
    pub errors: Vec<String>,
}

impl CategorizeSummary {
    pub fn merge(&mut self, other: &CategorizeSummary) {
        self.processed_count += other.processed_count;
        self.suggested_count += other.suggested_count;
        self.auto_applied_count += other.auto_applied_count;
        self.skipped_count += other.skipped_count;
        self.invalid_items += other.invalid_items;
        self.batch_count += other.batch_count;
        self.estimated_cost_micros += other.estimated_cost_micros;
        self.cost_cap_reached |= other.cost_cap_reached;
        self.cancelled |= other.cancelled;
        self.errors.extend(other.errors.iter().cloned());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AiSuggestionItem {
    pub id: String,
    pub budget_id: String,
    pub account_id: String,
    pub account_name: String,
    pub account_type: String,
    pub posted_date: String,
    pub amount_minor: i64,
    pub raw_payee: String,
    pub payee_display: Option<String>,
    pub memo: String,
    pub category_id: Option<String>,
    pub current_category_name: Option<String>,
    pub suggested_category_id: Option<String>,
    pub suggested_category_name: Option<String>,
    pub suggested_payee: Option<String>,
    pub ai_confidence: Option<f64>,
    pub ai_suggested_at: Option<String>,
    pub review_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewCounts {
    pub eligible_count: i64,
    pub suggestion_count: i64,
    pub dismissed_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptSuggestionsInput {
    pub budget_id: String,
    pub transaction_ids: Vec<String>,
    #[serde(default)]
    pub apply_cleaned_payee: Option<bool>,
    #[serde(default)]
    pub category_overrides: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptSuggestionsResult {
    pub accepted_count: i64,
    pub skipped_count: i64,
    pub change_batch_id: Option<String>,
}

pub(crate) fn candidate_filter_sql(
    qb: &mut QueryBuilder<'_, sqlx::Sqlite>,
    budget_id: &str,
    uncat_id: Option<&str>,
    scope: &PrivacyScope,
    transaction_ids: Option<&[String]>,
) -> Result<(), AiError> {
    qb.push(
        " FROM transactions t JOIN accounts a ON a.id = t.account_id \
         WHERE t.budget_id = ",
    );
    qb.push_bind(budget_id.to_string());
    qb.push(
        " AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.transfer_pair_id IS NULL \
         AND t.is_opening_balance = 0 AND a.is_closed = 0 AND a.include_in_budget = 1 \
         AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id) \
         AND (t.category_id IS NULL",
    );
    if let Some(uc) = uncat_id {
        qb.push(" OR t.category_id = ");
        qb.push_bind(uc.to_string());
    }
    qb.push(") AND t.user_edited_fields_json NOT LIKE '%\"category_id\"%'");

    if !scope.excluded_account_ids.is_empty() {
        qb.push(" AND a.id NOT IN (");
        for (i, id) in scope.excluded_account_ids.iter().enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push_bind(id.clone());
        }
        qb.push(")");
    }

    match transaction_ids {
        Some(ids) => {
            if ids.is_empty() {
                qb.push(" AND 1 = 0");
            } else {
                qb.push(" AND t.id IN (");
                for (i, id) in ids.iter().enumerate() {
                    if i > 0 {
                        qb.push(", ");
                    }
                    qb.push_bind(id.clone());
                }
                qb.push(")");
            }
        }
        None => {
            qb.push(" AND t.ai_dismissed = 0");
        }
    }
    Ok(())
}

pub(crate) fn halve_or_skip_batch(
    batch_rows: &[CandidateBatchRow],
    work_queue: &mut std::collections::VecDeque<Vec<CandidateBatchRow>>,
) -> bool {
    if batch_rows.len() <= 1 {
        return false;
    }
    let mid = batch_rows.len() / 2;
    let right = batch_rows[mid..].to_vec();
    let left = batch_rows[..mid].to_vec();
    work_queue.push_front(right);
    work_queue.push_front(left);
    true
}

async fn find_uncat_id(pool: &SqlitePool, budget_id: &str) -> Result<Option<String>, sqlx::Error> {
    crate::ledger::categories::find_uncategorized_category_id(pool, budget_id).await
}

pub async fn count_candidates(
    pool: &SqlitePool,
    budget_id: &str,
    provider_id: &str,
    transaction_ids: Option<&[String]>,
) -> Result<i64, AiError> {
    let scope = load_privacy_scope(pool, provider_id).await?;
    let uncat = find_uncat_id(pool, budget_id).await?;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new("SELECT COUNT(*) ");
    candidate_filter_sql(
        &mut qb,
        budget_id,
        uncat.as_deref(),
        &scope,
        transaction_ids,
    )?;
    Ok(qb.build_query_scalar::<i64>().fetch_one(pool).await?)
}

pub(crate) const CANDIDATE_SELECT: &str =
    "SELECT t.id, t.budget_id, t.account_id, t.posted_date, t.amount_minor, t.payee_id, t.raw_payee, \
     t.normalized_payee, t.memo, t.category_id, t.user_edited_fields_json, t.updated_at, \
     a.type AS account_type, a.is_closed AS account_closed ";

pub async fn fetch_candidates(
    pool: &SqlitePool,
    budget_id: &str,
    provider_id: &str,
    transaction_ids: Option<&[String]>,
    limit: i64,
) -> Result<Vec<CandidateBatchRow>, AiError> {
    let scope = load_privacy_scope(pool, provider_id).await?;
    let uncat = find_uncat_id(pool, budget_id).await?;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(CANDIDATE_SELECT);
    candidate_filter_sql(
        &mut qb,
        budget_id,
        uncat.as_deref(),
        &scope,
        transaction_ids,
    )?;
    qb.push(" ORDER BY t.posted_date ASC, t.id ASC LIMIT ");
    qb.push_bind(limit.clamp(1, 20_000));
    Ok(qb
        .build_query_as::<CandidateBatchRow>()
        .fetch_all(pool)
        .await?)
}

pub struct LandingBatchInput<'a> {
    pub budget_id: String,
    pub rows: &'a [CandidateBatchRow],
    pub categories: &'a HashMap<String, CategoryPromptEntry>,
    pub category_flags: &'a HashMap<String, (i64, i64)>,
    pub uncat_id: Option<&'a str>,
    pub result_items: Vec<super::schema::CategorizationItemOut>,
    pub auto_apply_enabled: bool,
    pub auto_apply_threshold: f64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LandingStats {
    pub suggested: i64,
    pub auto_applied: i64,
    pub skipped: i64,
    pub invalid_items: i64,
}

/// Validate model items and land them in ONE short SQLite transaction (never held across LLM HTTP).
pub async fn land_categorization_batch(
    pool: &SqlitePool,
    input: LandingBatchInput<'_>,
) -> Result<LandingStats, AiError> {
    let mut stats = LandingStats::default();
    let row_map: HashMap<&str, &CandidateBatchRow> =
        input.rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let allowed_cats: HashMap<&str, &CategoryPromptEntry> = input
        .categories
        .keys()
        .map(|k| (k.as_str(), &input.categories[k]))
        .collect();

    struct ValidItem {
        row_idx: usize,
        category_id: String,
        confidence: f64,
        cleaned_payee: Option<String>,
    }

    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut valid: Vec<ValidItem> = Vec::new();

    for item in input.result_items {
        let Some(row) = row_map.get(item.transaction_id.as_str()) else {
            stats.invalid_items += 1;
            continue;
        };
        if seen_ids.contains(&item.transaction_id) {
            stats.invalid_items += 1;
            continue;
        }
        if !item.confidence.is_finite() {
            stats.invalid_items += 1;
            continue;
        }
        let Some(entry) = allowed_cats.get(item.category_id.as_str()) else {
            stats.invalid_items += 1;
            continue;
        };
        let Some((is_income, is_cc_pay)) = input.category_flags.get(entry.id.as_str()).copied()
        else {
            stats.invalid_items += 1;
            continue;
        };
        if is_cc_pay == 1 {
            stats.invalid_items += 1;
            continue;
        }
        if is_income == 1 {
            // Income categories only on cash-like accounts for positive money inflows.
            if !is_cash_account_type(&row.account_type) || row.amount_minor <= 0 {
                stats.invalid_items += 1;
                continue;
            }
        }
        let confidence = item.confidence.clamp(0.0, 1.0);
        let cleaned_payee = item.cleaned_payee.and_then(|s| {
            let trimmed: String = s.trim().chars().take(120).collect();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        });
        let row_idx = input
            .rows
            .iter()
            .position(|r| r.id == item.transaction_id)
            .unwrap_or(0);
        seen_ids.insert(item.transaction_id.clone());
        valid.push(ValidItem {
            row_idx,
            category_id: entry.id.clone(),
            confidence,
            cleaned_payee,
        });
    }

    let mut tx = pool.begin().await?;
    let now = now_iso();
    let mut auto_recorder = Recorder::new();
    let mut changed_auto = false;

    for v in valid {
        let snapshot_row = &input.rows[v.row_idx];
        // Optimistic concurrency check: row must not have been categorized/edited since batch read.
        let current: Option<(Option<String>, String, String, String)> = sqlx::query_as(
            "SELECT category_id, updated_at, user_edited_fields_json, review_status FROM transactions \
             WHERE id = ?1 AND budget_id = ?2 AND source_deleted_at IS NULL",
        )
        .bind(&snapshot_row.id)
        .bind(&input.budget_id)
        .fetch_optional(&mut *tx)
        .await?;

        let Some((cur_cat, cur_updated, cur_edited, _cur_status)) = current else {
            stats.skipped += 1;
            continue;
        };
        let is_still_uncat = cur_cat.is_none() || cur_cat.as_deref() == input.uncat_id;
        if !is_still_uncat
            || cur_updated != snapshot_row.updated_at
            || cur_edited.contains("\"category_id\"")
        {
            stats.skipped += 1;
            continue;
        }

        let do_auto = input.auto_apply_enabled && v.confidence >= input.auto_apply_threshold;
        if do_auto {
            let pk = json!({ "id": snapshot_row.id });
            if let Some(before) = fetch_row_by_pk(&mut tx, TableName::Transactions, &pk).await? {
                sqlx::query(
                    "UPDATE transactions SET category_id = ?1, review_status = 'ok', \
                     suggested_category_id = NULL, ai_confidence = ?2, ai_dismissed = 0, \
                     ai_suggested_at = ?3, updated_at = ?3 WHERE id = ?4 AND budget_id = ?5",
                )
                .bind(&v.category_id)
                .bind(v.confidence)
                .bind(&now)
                .bind(&snapshot_row.id)
                .bind(&input.budget_id)
                .execute(&mut *tx)
                .await?;
                if let Some(after) = fetch_row_by_pk(&mut tx, TableName::Transactions, &pk).await? {
                    auto_recorder.record_update(TableName::Transactions, before, after);
                    changed_auto = true;
                }
            }
            stats.auto_applied += 1;
        } else {
            sqlx::query(
                "UPDATE transactions SET suggested_category_id = ?1, suggested_payee = ?2, \
                 ai_confidence = ?3, ai_dismissed = 0, ai_suggested_at = ?4, review_status = 'ai_suggested', \
                 updated_at = ?4 WHERE id = ?5 AND budget_id = ?6",
            )
            .bind(&v.category_id)
            .bind(&v.cleaned_payee)
            .bind(v.confidence)
            .bind(&now)
            .bind(&snapshot_row.id)
            .bind(&input.budget_id)
            .execute(&mut *tx)
            .await?;
            stats.suggested += 1;
        }
    }

    if changed_auto {
        let desc = format!("AI auto-applied {} categories", stats.auto_applied);
        finish_budget_mutation_tx(
            &mut tx,
            &input.budget_id,
            &desc,
            "ai_proposal",
            auto_recorder,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
pub async fn record_usage_event(
    pool: &SqlitePool,
    provider_id: &str,
    model: &str,
    task: &str,
    prompt_tokens: u32,
    completion_tokens: u32,
    cost_micros: i64,
    item_count: i64,
    duration_ms: i64,
    status: &str,
    is_local: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO ai_usage_events (id, provider_id, model, task, prompt_tokens, completion_tokens, \
         estimated_cost_micros, item_count, duration_ms, status, is_local, created_at) \
         VALUES (?1, (SELECT id FROM ai_providers WHERE id = ?2), ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )
    .bind(new_id())
    .bind(provider_id)
    .bind(model)
    .bind(task)
    .bind(i64::from(prompt_tokens))
    .bind(i64::from(completion_tokens))
    .bind(cost_micros)
    .bind(item_count)
    .bind(duration_ms)
    .bind(status)
    .bind(i64::from(is_local))
    .bind(now_iso())
    .execute(pool)
    .await?;
    Ok(())
}

pub struct GatewayExecContext<'a> {
    pub pool: &'a SqlitePool,
    pub secrets: &'a dyn SecretStore,
    pub gateway_override: Option<Arc<dyn InferenceGateway>>,
    pub provider_id: &'a str,
    pub model: &'a str,
    pub provider_kind: &'a str,
    pub is_local: bool,
}

pub async fn execute_categorization(
    ctx: &GatewayExecContext<'_>,
    budget_id: &str,
    opts: &CategorizeRunOptions,
    cancel: CancellationToken,
    on_progress: &(dyn Fn(i64, i64) -> futures::future::BoxFuture<'static, ()> + Send + Sync),
) -> Result<CategorizeSummary, AiError> {
    let pool = ctx.pool;
    let settings = load_settings(pool).await?;
    if !settings.enabled {
        return Err(AiError::Disabled);
    }

    // Account alias table for prompt: all budget accounts (sorted by id for deterministic A/B aliases).
    let accounts = sqlx::query_as::<_, AccountAliasRow>(
        "SELECT id, is_closed FROM accounts WHERE budget_id = ?1 ORDER BY id ASC",
    )
    .bind(budget_id)
    .fetch_all(pool)
    .await?;
    let categories = load_category_prompt_entries(pool, budget_id).await?;
    let cat_map: HashMap<String, CategoryPromptEntry> = categories
        .iter()
        .cloned()
        .map(|c| (c.id.clone(), c))
        .collect();
    let flags_rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT id, is_income, is_credit_card_payment FROM categories WHERE budget_id = ?1",
    )
    .bind(budget_id)
    .fetch_all(pool)
    .await?;
    let category_flags: HashMap<String, (i64, i64)> = flags_rows
        .into_iter()
        .map(|(id, inc, cc)| (id, (inc, cc)))
        .collect();

    let scope = load_privacy_scope(pool, ctx.provider_id).await?;
    let uncat_id = find_uncat_id(pool, budget_id).await?;
    let limit = opts.limit.unwrap_or(200).clamp(1, 20_000);

    let candidates = fetch_candidates(
        pool,
        budget_id,
        ctx.provider_id,
        opts.transaction_ids.as_deref(),
        limit,
    )
    .await?;
    let total = candidates.len() as i64;
    let mut summary = CategorizeSummary {
        candidate_count: total,
        ..Default::default()
    };
    if candidates.is_empty() {
        return Ok(summary);
    }

    let sample_item = json!({ "transactionId": "00000000-0000-0000-0000-000000000000", "merchant": "Sample Store", "amount": "-12.34", "flow": "outflow", "account": "Account A" });
    let sample_prompt = build_categorization_prompt(
        &[],
        &accounts,
        &categories,
        &scope,
        settings.allow_amount_rounding,
    );
    let default_batch =
        compute_safe_batch_size(32_768, 1024, &sample_prompt.system_prompt, &sample_item);
    let batch_size = opts
        .batch_size
        .map(|n| n.clamp(1, 25) as usize)
        .unwrap_or(default_batch);

    let filtered_candidates: Vec<CandidateBatchRow> = candidates
        .into_iter()
        .filter(|r| !scope.excluded_account_ids.contains(&r.account_id) && r.account_closed == 0)
        .collect();
    let mut work_queue: std::collections::VecDeque<Vec<CandidateBatchRow>> = filtered_candidates
        .chunks(batch_size)
        .map(|s| s.to_vec())
        .collect();

    while let Some(batch_rows) = work_queue.pop_front() {
        if cancel.is_cancelled() {
            summary.cancelled = true;
            break;
        }
        if batch_rows.is_empty() {
            continue;
        }

        let built = build_categorization_prompt(
            &batch_rows,
            &accounts,
            &categories,
            &scope,
            settings.allow_amount_rounding,
        );
        if built.included_row_ids.is_empty() {
            summary.skipped_count += batch_rows.len() as i64;
            continue;
        }

        // Enforce monthly non-local cost cap BEFORE batch HTTP calls (local endpoints are exempt).
        if !ctx.is_local {
            if let Some(cap) = settings.monthly_cost_cap_micros {
                let spend = month_non_local_spend_micros(pool).await?;
                let est_batch = estimate_batch_cost_micros(
                    pool,
                    ctx.provider_id,
                    ctx.provider_kind,
                    ctx.model,
                    built.estimated_prompt_tokens,
                    (batch_rows.len() as u32).saturating_mul(80),
                    false,
                )
                .await?;
                if spend >= cap || spend.saturating_add(est_batch) > cap {
                    summary.cost_cap_reached = true;
                    summary.errors.push(
                        "ai_cost_cap_exceeded: monthly non-local AI cost cap reached".to_string(),
                    );
                    break;
                }
            }
        }

        let gw: Arc<dyn InferenceGateway> = match &ctx.gateway_override {
            Some(g) => Arc::clone(g),
            None => {
                let prow = get_provider_row(pool, ctx.provider_id)
                    .await?
                    .ok_or_else(|| {
                        AiError::Config(format!("provider {} not found", ctx.provider_id))
                    })?;
                Arc::clone(
                    &build_gateway_for_provider(pool, ctx.secrets, &prow, ctx.model, true)
                        .await?
                        .gateway,
                )
            }
        };

        let max_out = ((batch_rows.len() as u32).saturating_mul(140)).clamp(256, 4096);
        let started = Instant::now();
        let payload = built.untrusted_payload.clone();
        let sys_prompt = built.system_prompt.clone();

        // Retry 429/5xx/network/timeout once with short backoff (respecting cancellation).
        let mut attempt = 0usize;
        let result = loop {
            attempt += 1;
            let call = gw.generate_structured(
                "categorize",
                &sys_prompt,
                &payload,
                max_out,
                cancel.clone(),
            );
            let res = tokio::select! {
                _ = cancel.cancelled() => Err(AiError::Cancelled),
                r = call => r,
            };
            match res {
                Ok(r) => break Ok(r),
                Err(e) if e.is_transient() && attempt < 2 => {
                    let delay = tokio::time::sleep(std::time::Duration::from_millis(250));
                    tokio::select! {
                        _ = cancel.cancelled() => break Err(AiError::Cancelled),
                        _ = delay => continue,
                    }
                }
                Err(e) => break Err(e),
            }
        };
        let duration_ms = started.elapsed().as_millis() as i64;

        match result {
            Ok(sr) => {
                let prompt_t = sr.prompt_tokens.unwrap_or(built.estimated_prompt_tokens);
                let comp_t = sr.completion_tokens.unwrap_or(0);
                let cost = estimate_batch_cost_micros(
                    pool,
                    ctx.provider_id,
                    ctx.provider_kind,
                    ctx.model,
                    prompt_t,
                    comp_t,
                    ctx.is_local,
                )
                .await?;
                record_usage_event(
                    pool,
                    ctx.provider_id,
                    ctx.model,
                    "categorize",
                    prompt_t,
                    comp_t,
                    cost,
                    batch_rows.len() as i64,
                    duration_ms,
                    if sr.truncated { "truncated" } else { "ok" },
                    ctx.is_local,
                )
                .await?;
                summary.estimated_cost_micros += cost;
                summary.batch_count += 1;

                if sr.truncated {
                    // Truncated structured output: zero partial DB writes. Halve the batch and retry.
                    if !halve_or_skip_batch(&batch_rows, &mut work_queue) {
                        summary.skipped_count += 1;
                        summary.processed_count += 1;
                        summary
                            .errors
                            .push("single transaction response truncated at token limit".into());
                        on_progress(summary.processed_count, total).await;
                    }
                    continue;
                }

                // Strict schema validation of gateway result before touching DB.
                let schema = super::schema::schema_for_task("categorize");
                if let Err(detail) =
                    super::schema::validate_json_against_schema(&schema, &sr.value_json)
                {
                    return Err(AiError::StructuredOutputFailed { detail });
                }
                let parsed: CategorizationBatchOut = serde_json::from_value(sr.value_json)
                    .map_err(|e| AiError::StructuredOutputFailed {
                        detail: format!("deserialize categorization batch: {e}"),
                    })?;
                let land = land_categorization_batch(
                    pool,
                    LandingBatchInput {
                        budget_id: budget_id.to_string(),
                        rows: &batch_rows,
                        categories: &cat_map,
                        category_flags: &category_flags,
                        uncat_id: uncat_id.as_deref(),
                        result_items: parsed.items,
                        auto_apply_enabled: settings.auto_apply_enabled,
                        auto_apply_threshold: settings.auto_apply_threshold,
                    },
                )
                .await?;
                summary.suggested_count += land.suggested;
                summary.auto_applied_count += land.auto_applied;
                summary.skipped_count += land.skipped;
                summary.invalid_items += land.invalid_items;
                summary.processed_count += batch_rows.len() as i64;
                on_progress(summary.processed_count, total).await;
            }
            Err(e) => {
                let (prompt_t, comp_t, status) = match &e {
                    AiError::TruncatedOutput {
                        prompt_tokens,
                        completion_tokens,
                    } => (*prompt_tokens, *completion_tokens, "truncated"),
                    _ => (0, 0, "error"),
                };
                let cost = estimate_batch_cost_micros(
                    pool,
                    ctx.provider_id,
                    ctx.provider_kind,
                    ctx.model,
                    prompt_t,
                    comp_t,
                    ctx.is_local,
                )
                .await?;
                record_usage_event(
                    pool,
                    ctx.provider_id,
                    ctx.model,
                    "categorize",
                    prompt_t,
                    comp_t,
                    cost,
                    batch_rows.len() as i64,
                    duration_ms,
                    status,
                    ctx.is_local,
                )
                .await?;
                summary.estimated_cost_micros += cost;
                summary.batch_count += 1;
                if matches!(e, AiError::Cancelled) {
                    summary.cancelled = true;
                    on_progress(summary.processed_count, total).await;
                    break;
                }
                if matches!(e, AiError::TruncatedOutput { .. }) {
                    if !halve_or_skip_batch(&batch_rows, &mut work_queue) {
                        summary
                            .errors
                            .push("single transaction response truncated at token limit".into());
                        summary.skipped_count += 1;
                        summary.processed_count += 1;
                        on_progress(summary.processed_count, total).await;
                    }
                    continue;
                }
                summary
                    .errors
                    .push(e.to_string().chars().take(300).collect());
                summary.skipped_count += batch_rows.len() as i64;
                summary.processed_count += batch_rows.len() as i64;
                on_progress(summary.processed_count, total).await;
            }
        }
    }

    Ok(summary)
}

pub async fn list_suggestions(
    pool: &SqlitePool,
    budget_id: &str,
    limit: i64,
) -> Result<Vec<AiSuggestionItem>, sqlx::Error> {
    sqlx::query_as::<_, AiSuggestionItem>(
        "SELECT t.id, t.budget_id, t.account_id, a.name AS account_name, a.type AS account_type, \
         t.posted_date, t.amount_minor, t.raw_payee, p.display_name AS payee_display, t.memo, t.category_id, \
         cc.name AS current_category_name, t.suggested_category_id, sc.name AS suggested_category_name, \
         t.suggested_payee, t.ai_confidence, t.ai_suggested_at, t.review_status \
         FROM transactions t JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN payees p ON p.id = t.payee_id \
         LEFT JOIN categories cc ON cc.id = t.category_id \
         LEFT JOIN categories sc ON sc.id = t.suggested_category_id \
         WHERE t.budget_id = ?1 AND t.suggested_category_id IS NOT NULL AND t.source_deleted_at IS NULL \
         ORDER BY t.ai_confidence DESC, t.posted_date DESC, t.id ASC LIMIT ?2",
    )
    .bind(budget_id)
    .bind(limit.clamp(1, 2000))
    .fetch_all(pool)
    .await
}

pub async fn review_counts(
    pool: &SqlitePool,
    budget_id: &str,
    provider_id: Option<&str>,
) -> Result<AiReviewCounts, AiError> {
    let suggestion_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE budget_id = ?1 AND suggested_category_id IS NOT NULL AND source_deleted_at IS NULL",
    )
    .bind(budget_id)
    .fetch_one(pool)
    .await?;
    let dismissed_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE budget_id = ?1 AND ai_dismissed = 1 AND source_deleted_at IS NULL",
    )
    .bind(budget_id)
    .fetch_one(pool)
    .await?;
    let eligible_count = if let Some(pid) = provider_id {
        count_candidates(pool, budget_id, pid, None).await?
    } else {
        let uncat = find_uncat_id(pool, budget_id).await?;
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM transactions t JOIN accounts a ON a.id = t.account_id \
             WHERE t.budget_id = ?1 AND t.source_deleted_at IS NULL AND t.pending = 0 \
              AND t.transfer_pair_id IS NULL AND t.is_opening_balance = 0 AND a.is_closed = 0 AND a.include_in_budget = 1 \
             AND t.ai_dismissed = 0 AND t.user_edited_fields_json NOT LIKE '%\"category_id\"%' \
             AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id) \
             AND (t.category_id IS NULL OR t.category_id = ?2)",
        )
        .bind(budget_id)
        .bind(uncat.unwrap_or_default())
        .fetch_one(pool)
        .await?
    };
    Ok(AiReviewCounts {
        eligible_count,
        suggestion_count,
        dismissed_count,
    })
}

fn validate_accept_category(
    cat: &crate::ledger::models::Category,
    account_type: &str,
) -> Result<(), AiError> {
    if cat.is_credit_card_payment == 1 {
        return Err(AiError::Config(
            "credit-card payment categories cannot be assigned directly to transactions".into(),
        ));
    }
    if cat.is_archived != 0 {
        return Err(AiError::Config("category is archived".into()));
    }
    if cat.is_income == 1 && !is_cash_account_type(account_type) {
        return Err(AiError::Config(
            "income categories are only permitted on cash account transactions".into(),
        ));
    }
    Ok(())
}

pub async fn accept_suggestions_tx(
    pool: &SqlitePool,
    input: &AcceptSuggestionsInput,
) -> Result<AcceptSuggestionsResult, AiError> {
    if input.transaction_ids.is_empty() {
        return Ok(AcceptSuggestionsResult {
            accepted_count: 0,
            skipped_count: 0,
            change_batch_id: None,
        });
    }
    let apply_cleaned = input.apply_cleaned_payee.unwrap_or(true);
    let mut tx = pool.begin().await?;
    let mut recorder = Recorder::new();
    let mut accepted = 0i64;
    let mut skipped = 0i64;
    let now = now_iso();

    for tid in &input.transaction_ids {
        let row = sqlx::query_as::<_, (String, Option<String>, Option<String>, String, String, String, String)>(
            "SELECT t.account_id, t.suggested_category_id, t.suggested_payee, t.raw_payee, t.user_edited_fields_json, t.budget_id, a.type \
             FROM transactions t JOIN accounts a ON a.id = t.account_id \
             WHERE t.id = ?1 AND t.budget_id = ?2 AND t.source_deleted_at IS NULL",
        )
        .bind(tid)
        .bind(&input.budget_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((account_id, suggested_cat, suggested_payee, raw_payee, edited, _, account_type)) =
            row
        else {
            skipped += 1;
            continue;
        };
        let override_cat = input
            .category_overrides
            .as_ref()
            .and_then(|m| m.get(tid).cloned())
            .filter(|s| !s.trim().is_empty());
        let target_cat = override_cat.or(suggested_cat);
        let Some(cid) = target_cat else {
            skipped += 1;
            continue;
        };
        let cat = get_category_tx(&mut tx, &cid)
            .await?
            .filter(|c| c.budget_id == input.budget_id);
        let Some(cat) = cat else {
            skipped += 1;
            continue;
        };
        if let Err(_e) = validate_accept_category(&cat, &account_type) {
            skipped += 1;
            continue;
        }

        let pk = json!({ "id": tid });
        let before = fetch_row_by_pk(&mut tx, TableName::Transactions, &pk).await?;

        let mut payee_id: Option<String> =
            sqlx::query_scalar("SELECT payee_id FROM transactions WHERE id = ?1")
                .bind(tid)
                .fetch_one(&mut *tx)
                .await?;
        let mut merchant_label = raw_payee.clone();
        let mut payee_edited = false;
        if apply_cleaned {
            if let Some(clean) = suggested_payee
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                payee_id = upsert_payee_tx(&mut tx, &input.budget_id, clean, &mut recorder).await?;
                merchant_label = clean.to_string();
                payee_edited = true;
            }
        }
        let new_edited = crate::ledger::transactions::merge_edited_fields(
            &edited,
            if payee_edited {
                &["category_id", "payee_id"][..]
            } else {
                &["category_id"][..]
            },
        );
        sqlx::query(
            "UPDATE transactions SET category_id = ?1, payee_id = ?2, review_status = 'ok', \
             suggested_category_id = NULL, suggested_payee = NULL, ai_confidence = NULL, ai_suggested_at = NULL, \
             user_edited_fields_json = ?3, updated_at = ?4 WHERE id = ?5 AND budget_id = ?6",
        )
        .bind(&cid)
        .bind(payee_id)
        .bind(&new_edited)
        .bind(&now)
        .bind(tid)
        .bind(&input.budget_id)
        .execute(&mut *tx)
        .await?;

        if let Some(b) = before {
            let a = fetch_row_by_pk(&mut tx, TableName::Transactions, &pk)
                .await?
                .unwrap_or_else(|| b.clone());
            recorder.record_update(TableName::Transactions, b, a);
        }
        let _ = account_id;
        remember_merchant_tx(
            &mut tx,
            &input.budget_id,
            &merchant_label,
            &cid,
            &mut recorder,
        )
        .await?;
        accepted += 1;
    }

    let batch = finish_budget_mutation_tx(
        &mut tx,
        &input.budget_id,
        &format!("Accept {accepted} AI category suggestion(s)"),
        "ai_proposal",
        recorder,
    )
    .await?;
    tx.commit().await?;
    Ok(AcceptSuggestionsResult {
        accepted_count: accepted,
        skipped_count: skipped,
        change_batch_id: batch.map(|b| b.id),
    })
}

pub async fn reject_suggestions_tx(
    pool: &SqlitePool,
    budget_id: &str,
    transaction_ids: &[String],
) -> Result<i64, AiError> {
    let mut count = 0i64;
    let now = now_iso();
    for tid in transaction_ids {
        let res = sqlx::query(
            "UPDATE transactions SET suggested_category_id = NULL, suggested_payee = NULL, ai_confidence = NULL, \
             ai_suggested_at = NULL, ai_dismissed = 1, \
             review_status = CASE WHEN review_status = 'ai_suggested' THEN 'needs_review' ELSE review_status END, \
             updated_at = ?1 WHERE id = ?2 AND budget_id = ?3 AND source_deleted_at IS NULL",
        )
        .bind(&now)
        .bind(tid)
        .bind(budget_id)
        .execute(pool)
        .await?;
        count += res.rows_affected() as i64;
    }
    Ok(count)
}

pub async fn reset_dismissals_tx(pool: &SqlitePool, budget_id: &str) -> Result<i64, AiError> {
    let res = sqlx::query(
        "UPDATE transactions SET ai_dismissed = 0, updated_at = ?1 WHERE budget_id = ?2 AND ai_dismissed = 1",
    )
    .bind(now_iso())
    .bind(budget_id)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() as i64)
}

pub async fn resolve_categorize_target(
    pool: &SqlitePool,
) -> Result<Option<(String, String, String, bool)>, AiError> {
    let Some(route) = resolve_route(pool, "categorize").await? else {
        return Ok(None);
    };
    let Some(row) = get_provider_row(pool, &route.provider_id).await? else {
        return Ok(None);
    };
    let endpoint = super::ssrf::validate_llm_base_url_with_options(
        &row.base_url,
        row.allow_private_network != 0,
        load_settings(pool).await?.local_only_mode,
    )
    .await?;
    Ok(Some((row.id, route.model, row.kind, endpoint.is_local)))
}
