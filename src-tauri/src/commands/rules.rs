use sqlx::SqlitePool;

use crate::db::undo::{finish_budget_mutation_tx, Recorder};
use crate::ledger::transactions::get_transaction_tx;
use crate::ledger::LedgerError;
use crate::rules::service::{
    apply_rules_commit_tx, apply_rules_dry_run_tx, create_rule_tx, delete_rule_tx,
    list_merchant_memory as list_merchant_memory_pool, list_rules as list_rules_pool,
    remember_merchant_tx, update_rule_tx, RuleApplyResult, RuleDryRunResult, RuleScopeInput,
};
use crate::rules::{CreateRuleInput, MerchantMemoryRow, Rule, UpdateRuleInput, RULE_COLS};
use crate::state::AppState;

use super::core::CommandError;

pub async fn list_rules_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<Vec<Rule>, CommandError> {
    Ok(list_rules_pool(state.db.pool(), budget_id).await?)
}

pub async fn create_rule_inner(
    state: &AppState,
    input: &CreateRuleInput,
) -> Result<Rule, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let rule = create_rule_tx(&mut tx, input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &input.budget_id,
        &format!("Create rule {}", rule.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(rule)
}

async fn find_rule_budget(pool: &SqlitePool, rule_id: &str) -> Result<String, LedgerError> {
    sqlx::query_scalar::<_, String>("SELECT budget_id FROM rules WHERE id = ?1")
        .bind(rule_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("rule {rule_id}")))
}

pub async fn update_rule_inner(
    state: &AppState,
    rule_id: &str,
    input: &UpdateRuleInput,
) -> Result<Rule, CommandError> {
    let bid = find_rule_budget(state.db.pool(), rule_id).await?;
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let rule = update_rule_tx(&mut tx, rule_id, input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &bid,
        &format!("Update rule {}", rule.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(rule)
}

pub async fn delete_rule_inner(state: &AppState, rule_id: &str) -> Result<(), CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let bid = delete_rule_tx(&mut tx, rule_id, &mut rec).await?;
    finish_budget_mutation_tx(&mut tx, &bid, "Delete rule", "user", rec).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn toggle_rule_inner(
    state: &AppState,
    rule_id: &str,
    enabled: bool,
) -> Result<Rule, CommandError> {
    update_rule_inner(
        state,
        rule_id,
        &UpdateRuleInput {
            enabled: Some(enabled),
            ..Default::default()
        },
    )
    .await
}

pub async fn reorder_rules_inner(
    state: &AppState,
    budget_id: &str,
    ordered_ids: Vec<String>,
) -> Result<Vec<Rule>, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let existing = sqlx::query_as::<_, Rule>(&format!(
        "SELECT {RULE_COLS} FROM rules WHERE budget_id = ?1 ORDER BY priority ASC, created_at ASC, id ASC"
    ))
    .bind(budget_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut effective: Vec<String> = Vec::new();
    for id in ordered_ids {
        if existing.iter().any(|r| r.id == id) && !effective.contains(&id) {
            effective.push(id);
        }
    }
    for r in &existing {
        if !effective.contains(&r.id) {
            effective.push(r.id.clone());
        }
    }
    for (idx, id) in effective.iter().enumerate() {
        sqlx::query("UPDATE rules SET priority = ?2, updated_at = ?3 WHERE id = ?1")
            .bind(id)
            .bind((idx as i64 + 1) * 10)
            .bind(crate::ledger::now_iso())
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE budgets SET revision = revision + 1 WHERE id = ?1")
        .bind(budget_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(list_rules_pool(state.db.pool(), budget_id).await?)
}

pub async fn apply_rules_dry_run_inner(
    state: &AppState,
    budget_id: &str,
    scope: &RuleScopeInput,
) -> Result<RuleDryRunResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let res = apply_rules_dry_run_tx(&mut tx, budget_id, scope).await?;
    tx.commit().await?;
    Ok(res)
}

pub async fn apply_rules_inner(
    state: &AppState,
    budget_id: &str,
    scope: &RuleScopeInput,
    dry_run_hash: Option<&str>,
) -> Result<RuleApplyResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let mut res = apply_rules_commit_tx(&mut tx, budget_id, scope, dry_run_hash, &mut rec).await?;
    let batch = finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Apply rules to {} transactions", res.updated_count),
        "rule",
        rec,
    )
    .await?;
    res.change_batch_id = batch.map(|b| b.id);
    tx.commit().await?;
    Ok(res)
}

pub async fn remember_merchant_inner(
    state: &AppState,
    budget_id: &str,
    raw_payee: &str,
    category_id: &str,
) -> Result<MerchantMemoryRow, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let mem = remember_merchant_tx(&mut tx, budget_id, raw_payee, category_id, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Remember merchant {} category", mem.normalized_payee),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(mem)
}

pub async fn list_merchant_memory_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<Vec<MerchantMemoryRow>, CommandError> {
    Ok(list_merchant_memory_pool(state.db.pool(), budget_id).await?)
}

pub async fn create_rule_from_transaction_inner(
    state: &AppState,
    transaction_id: &str,
    category_id: Option<String>,
) -> Result<Rule, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let t = get_transaction_tx(&mut tx, transaction_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction {transaction_id}")))?;
    if t.transfer_pair_id.is_some() || t.is_opening_balance == 1 {
        return Err(LedgerError::validation(
            "cannot create a category rule from a transfer or opening-balance transaction",
        )
        .into());
    }
    let cid = category_id.or(t.category_id.clone()).ok_or_else(|| {
        LedgerError::validation("choose a category before creating a rule from this transaction")
    })?;
    let raw = t.raw_payee.trim();
    if raw.is_empty() {
        return Err(LedgerError::validation(
            "transaction has no payee description to build a rule from",
        )
        .into());
    }
    let pattern: String = raw.chars().take(60).collect();
    let conditions = serde_json::json!({
        "match": "all",
        "conditions": [{ "field": "raw_payee", "op": "contains", "value": pattern }]
    });
    let actions = serde_json::json!({ "category_id": cid });
    let input = CreateRuleInput {
        budget_id: t.budget_id.clone(),
        name: None,
        priority: None,
        conditions,
        actions,
        enabled: Some(true),
        source: Some("user".to_string()),
    };
    let rule = create_rule_tx(&mut tx, &input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &t.budget_id,
        &format!("Create rule from transaction {}", rule.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(rule)
}

// ---------------------------------------------------------------------------
// Thin Tauri command handlers.
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_rules(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<Rule>, CommandError> {
    list_rules_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn create_rule(
    input: CreateRuleInput,
    state: tauri::State<'_, AppState>,
) -> Result<Rule, CommandError> {
    create_rule_inner(&state, &input).await
}

#[tauri::command]
pub async fn update_rule(
    rule_id: String,
    input: UpdateRuleInput,
    state: tauri::State<'_, AppState>,
) -> Result<Rule, CommandError> {
    update_rule_inner(&state, &rule_id, &input).await
}

#[tauri::command]
pub async fn delete_rule(
    rule_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    delete_rule_inner(&state, &rule_id).await
}

#[tauri::command]
pub async fn toggle_rule(
    rule_id: String,
    enabled: bool,
    state: tauri::State<'_, AppState>,
) -> Result<Rule, CommandError> {
    toggle_rule_inner(&state, &rule_id, enabled).await
}

#[tauri::command]
pub async fn reorder_rules(
    budget_id: String,
    ordered_ids: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<Rule>, CommandError> {
    reorder_rules_inner(&state, &budget_id, ordered_ids).await
}

#[tauri::command]
pub async fn apply_rules_dry_run(
    budget_id: String,
    scope: RuleScopeInput,
    state: tauri::State<'_, AppState>,
) -> Result<RuleDryRunResult, CommandError> {
    apply_rules_dry_run_inner(&state, &budget_id, &scope).await
}

#[tauri::command]
pub async fn apply_rules(
    budget_id: String,
    scope: RuleScopeInput,
    dry_run_hash: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<RuleApplyResult, CommandError> {
    apply_rules_inner(&state, &budget_id, &scope, dry_run_hash.as_deref()).await
}

#[tauri::command]
pub async fn remember_merchant(
    budget_id: String,
    raw_payee: String,
    category_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<MerchantMemoryRow, CommandError> {
    remember_merchant_inner(&state, &budget_id, &raw_payee, &category_id).await
}

#[tauri::command]
pub async fn list_merchant_memory(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<MerchantMemoryRow>, CommandError> {
    list_merchant_memory_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn create_rule_from_transaction(
    transaction_id: String,
    category_id: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Rule, CommandError> {
    create_rule_from_transaction_inner(&state, &transaction_id, category_id).await
}
