use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, Row, SqlitePool};

use crate::db::undo::{fetch_row_by_pk, finish_budget_mutation_tx, Recorder, TableName};
use crate::ledger::categories::get_category_tx;
use crate::ledger::models::{Category, TransactionRow, UpdateTransactionInput};
use crate::ledger::payees::{normalize_payee, upsert_payee_tx};
use crate::ledger::transactions::update_transaction_tx;
use crate::ledger::{new_id, now_iso, LedgerError};

use super::{
    action_compatible_with_account, compile_rule, validate_actions, validate_conditions,
    value_to_string_lossy, CompiledRule, CreateRuleInput, MerchantMemoryRow, Rule, RuleActions,
    RuleConditions, RuleSubject, UpdateRuleInput, RULE_COLS,
};

const CATEGORY_FLAG_MAP_SQL: &str =
    "SELECT id, is_income, is_credit_card_payment FROM categories WHERE budget_id = ?1";

pub async fn category_flag_map_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<HashMap<String, (i64, i64)>, LedgerError> {
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(CATEGORY_FLAG_MAP_SQL)
        .bind(budget_id)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, inc, ccp)| (id, (inc, ccp)))
        .collect())
}

pub async fn validate_actions_db_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    actions: &RuleActions,
) -> Result<(), LedgerError> {
    validate_actions(actions)?;
    if let Some(cid) = actions.category_id.as_deref().filter(|s| !s.is_empty()) {
        let cat = get_category_tx(tx, cid)
            .await?
            .filter(|c| c.budget_id == budget_id)
            .ok_or_else(|| {
                LedgerError::validation(format!("rule category {cid} not found in budget"))
            })?;
        if cat.is_credit_card_payment == 1 {
            return Err(LedgerError::validation(
                "credit-card payment categories cannot be assigned by rules",
            ));
        }
        if cat.is_archived == 1 {
            return Err(LedgerError::validation(
                "archived categories cannot be assigned by rules",
            ));
        }
    }
    Ok(())
}

pub fn parse_conditions_value(v: &Value) -> Result<RuleConditions, LedgerError> {
    let cond: RuleConditions = serde_json::from_value(v.clone())
        .map_err(|e| LedgerError::validation(format!("invalid rule conditions JSON: {e}")))?;
    validate_conditions(&cond)?;
    Ok(cond)
}

pub fn parse_actions_value(v: &Value) -> Result<RuleActions, LedgerError> {
    let act: RuleActions = serde_json::from_value(v.clone())
        .map_err(|e| LedgerError::validation(format!("invalid rule actions JSON: {e}")))?;
    validate_actions(&act)?;
    Ok(act)
}

pub fn default_rule_name(cond: &RuleConditions) -> String {
    cond.conditions
        .first()
        .map(|c| {
            let val = value_to_string_lossy(&c.value);
            format!("{} {} \"{}\"", c.field, c.op, truncate_chars(&val, 24))
        })
        .unwrap_or_else(|| "Rule".to_string())
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

pub async fn list_rules(pool: &SqlitePool, budget_id: &str) -> Result<Vec<Rule>, LedgerError> {
    Ok(sqlx::query_as::<_, Rule>(&format!(
        "SELECT {RULE_COLS} FROM rules WHERE budget_id = ?1 ORDER BY priority ASC, created_at ASC, id ASC"
    ))
    .bind(budget_id)
    .fetch_all(pool)
    .await?)
}

pub async fn get_rule_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    rule_id: &str,
) -> Result<Option<Rule>, LedgerError> {
    Ok(
        sqlx::query_as::<_, Rule>(&format!("SELECT {RULE_COLS} FROM rules WHERE id = ?1"))
            .bind(rule_id)
            .fetch_optional(&mut **tx)
            .await?,
    )
}

pub async fn create_rule_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    input: &CreateRuleInput,
    recorder: &mut Recorder,
) -> Result<Rule, LedgerError> {
    let exists: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM budgets WHERE id = ?1")
        .bind(&input.budget_id)
        .fetch_one(&mut **tx)
        .await?;
    if exists.0 == 0 {
        return Err(LedgerError::NotFound(format!("budget {}", input.budget_id)));
    }
    let cond = parse_conditions_value(&input.conditions)?;
    let act = parse_actions_value(&input.actions)?;
    validate_actions_db_tx(tx, &input.budget_id, &act).await?;
    let source = input.source.as_deref().unwrap_or("user");
    if source != "user" && source != "ai_suggested" {
        return Err(LedgerError::validation(format!(
            "invalid rule source '{source}'"
        )));
    }
    let priority = match input.priority {
        Some(p) => p,
        None => {
            let max_p: Option<i64> =
                sqlx::query_scalar("SELECT MAX(priority) FROM rules WHERE budget_id = ?1")
                    .bind(&input.budget_id)
                    .fetch_one(&mut **tx)
                    .await?;
            max_p.map_or(10, |m| m + 10)
        }
    };
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_rule_name(&cond));
    if name.chars().count() > 120 {
        return Err(LedgerError::validation(
            "rule name must be <= 120 characters",
        ));
    }
    let id = new_id();
    let now = now_iso();
    let cond_json = serde_json::to_string(&cond)
        .map_err(|e| LedgerError::validation(format!("serialize conditions: {e}")))?;
    let act_json = serde_json::to_string(&act)
        .map_err(|e| LedgerError::validation(format!("serialize actions: {e}")))?;
    sqlx::query(
        "INSERT INTO rules (id, budget_id, priority, name, conditions_json, actions_json, enabled, source, hit_count, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?9)",
    )
    .bind(&id)
    .bind(&input.budget_id)
    .bind(priority)
    .bind(&name)
    .bind(&cond_json)
    .bind(&act_json)
    .bind(i64::from(input.enabled.unwrap_or(true)))
    .bind(source)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    if let Some(row) = fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": id})).await?
    {
        recorder.record_create(TableName::Rules, row);
    }
    get_rule_tx(tx, &id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(id))
}

pub async fn update_rule_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    rule_id: &str,
    input: &UpdateRuleInput,
    recorder: &mut Recorder,
) -> Result<Rule, LedgerError> {
    let existing = get_rule_tx(tx, rule_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("rule {rule_id}")))?;
    let before = fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": rule_id}))
        .await?
        .unwrap();

    let cond = match &input.conditions {
        Some(v) => parse_conditions_value(v)?,
        None => serde_json::from_str::<RuleConditions>(&existing.conditions_json)
            .map_err(|e| LedgerError::validation(format!("stored conditions invalid: {e}")))?,
    };
    let act = match &input.actions {
        Some(v) => parse_actions_value(v)?,
        None => serde_json::from_str::<RuleActions>(&existing.actions_json)
            .map_err(|e| LedgerError::validation(format!("stored actions invalid: {e}")))?,
    };
    validate_actions_db_tx(tx, &existing.budget_id, &act).await?;
    let name = match &input.name {
        Some(n) => {
            if n.trim().is_empty() || n.trim().chars().count() > 120 {
                return Err(LedgerError::validation(
                    "rule name must be between 1 and 120 characters",
                ));
            }
            n.trim().to_string()
        }
        None => existing.name.clone(),
    };
    let priority = input.priority.unwrap_or(existing.priority);
    let enabled = input.enabled.unwrap_or(existing.enabled != 0);
    let cond_json = serde_json::to_string(&cond)
        .map_err(|e| LedgerError::validation(format!("serialize conditions: {e}")))?;
    let act_json = serde_json::to_string(&act)
        .map_err(|e| LedgerError::validation(format!("serialize actions: {e}")))?;
    sqlx::query(
        "UPDATE rules SET name = ?2, priority = ?3, conditions_json = ?4, actions_json = ?5, enabled = ?6, updated_at = ?7 WHERE id = ?1",
    )
    .bind(rule_id)
    .bind(&name)
    .bind(priority)
    .bind(&cond_json)
    .bind(&act_json)
    .bind(i64::from(enabled))
    .bind(now_iso())
    .execute(&mut **tx)
    .await?;
    let after = fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": rule_id})).await?;
    if let Some(a) = after {
        if before != a {
            recorder.record_update(TableName::Rules, before, a);
        }
    }
    get_rule_tx(tx, rule_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(rule_id.into()))
}

pub async fn delete_rule_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    rule_id: &str,
    recorder: &mut Recorder,
) -> Result<String, LedgerError> {
    let existing = get_rule_tx(tx, rule_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("rule {rule_id}")))?;
    let row = fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": rule_id})).await?;
    sqlx::query("DELETE FROM rules WHERE id = ?1")
        .bind(rule_id)
        .execute(&mut **tx)
        .await?;
    if let Some(r) = row {
        recorder.record_delete(TableName::Rules, r);
    }
    Ok(existing.budget_id)
}

pub async fn load_enabled_compiled_rules_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<Vec<CompiledRule>, LedgerError> {
    let rows = sqlx::query_as::<_, Rule>(&format!(
        "SELECT {RULE_COLS} FROM rules WHERE budget_id = ?1 AND enabled = 1 ORDER BY priority ASC, created_at ASC, id ASC"
    ))
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            compile_rule(
                &r.id,
                &r.name,
                r.priority,
                &r.conditions_json,
                &r.actions_json,
            )
            .ok()
        })
        .collect())
}

/// Categorizer applied to incoming CSV rows: rules > merchant memory > payee default category.
pub struct ImportCategorizer {
    pub rules: Vec<CompiledRule>,
    pub cat_flags: HashMap<String, (i64, i64)>,
    pub memory: HashMap<String, String>,
    pub payee_defaults: HashMap<String, String>,
}

impl ImportCategorizer {
    pub async fn load_tx(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        budget_id: &str,
    ) -> Result<Self, LedgerError> {
        let rules = load_enabled_compiled_rules_tx(tx, budget_id).await?;
        let cat_flags = category_flag_map_tx(tx, budget_id).await?;
        let mem_rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT normalized_payee, category_id FROM merchant_memory WHERE budget_id = ?1",
        )
        .bind(budget_id)
        .fetch_all(&mut **tx)
        .await?;
        let payee_defaults: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT normalized_name, default_category_id FROM payees WHERE budget_id = ?1",
        )
        .bind(budget_id)
        .fetch_all(&mut **tx)
        .await?;
        Ok(Self {
            rules,
            cat_flags,
            memory: mem_rows.into_iter().collect(),
            payee_defaults: payee_defaults
                .into_iter()
                .filter_map(|(n, c)| c.map(|cid| (n, cid)))
                .collect(),
        })
    }

    fn category_ok(&self, cid: &str, account_type: &str) -> bool {
        match self.cat_flags.get(cid) {
            Some((is_inc, is_ccp)) => {
                *is_ccp == 0 && (*is_inc == 0 || crate::ledger::is_cash_account_type(account_type))
            }
            None => false,
        }
    }

    /// Returns (category_id, matched_rule_id_opt).
    pub fn resolve(
        &self,
        subj: &RuleSubject,
        normalized_payee: &str,
    ) -> Option<(String, Option<String>)> {
        for rule in &self.rules {
            if !rule.matches(subj) {
                continue;
            }
            if let Some(cid) = rule
                .actions
                .category_id
                .as_deref()
                .filter(|cid| self.category_ok(cid, &subj.account_type))
            {
                return Some((cid.to_string(), Some(rule.id.clone())));
            }
        }
        if let Some(cid) = self.memory.get(normalized_payee) {
            if self.category_ok(cid, &subj.account_type) {
                return Some((cid.clone(), None));
            }
        }
        if let Some(cid) = self.payee_defaults.get(normalized_payee) {
            if self.category_ok(cid, &subj.account_type) {
                return Some((cid.clone(), None));
            }
        }
        None
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleScopeInput {
    pub scope: String,
    pub transaction_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleChangePreview {
    pub transaction_id: String,
    pub posted_date: String,
    pub raw_payee: String,
    pub amount_minor: i64,
    pub account_id: String,
    pub account_name: String,
    pub before_category_id: Option<String>,
    pub before_category_name: Option<String>,
    pub after_category_id: Option<String>,
    pub after_category_name: Option<String>,
    pub after_payee_name: Option<String>,
    pub after_memo: Option<String>,
    pub after_is_cleared: Option<bool>,
    pub rule_id: String,
    pub rule_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleDryRunResult {
    pub matched_count: usize,
    pub proposed_changes: Vec<RuleChangePreview>,
    pub dry_run_hash: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleApplyResult {
    pub updated_count: usize,
    pub rule_hits: BTreeMap<String, i64>,
    pub change_batch_id: Option<String>,
}

struct CandidateTxn {
    row: TransactionRow,
    account_name: String,
    account_type: String,
    payee_display: Option<String>,
}

async fn fetch_candidates(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    scope: &RuleScopeInput,
) -> Result<Vec<CandidateTxn>, LedgerError> {
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT t.*, a.name AS account_name, a.type AS account_type, p.display_name AS payee_display \
         FROM transactions t JOIN accounts a ON a.id = t.account_id LEFT JOIN payees p ON p.id = t.payee_id \
         WHERE t.budget_id = ",
    );
    qb.push_bind(budget_id.to_string());
    qb.push(
        " AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.transfer_pair_id IS NULL \
         AND t.is_opening_balance = 0 AND a.include_in_budget = 1 \
         AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id)",
    );
    match scope.scope.as_str() {
        "all_uncategorized" => {
            qb.push(" AND (t.category_id IS NULL OR t.category_id IN (SELECT id FROM categories WHERE budget_id = ")
                .push_bind(budget_id.to_string())
                .push(" AND name = ")
                .push_bind(crate::ledger::categories::UNCATEGORIZED_NAME)
                .push(" AND is_income = 0 AND is_credit_card_payment = 0))");
        }
        "all" => {}
        "selected_ids" => {
            let ids = scope.transaction_ids.as_ref().ok_or_else(|| {
                LedgerError::validation("selected_ids scope requires transaction_ids")
            })?;
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            if ids.len() > 20_000 {
                return Err(LedgerError::validation(
                    "too many transaction_ids (max 20000)",
                ));
            }
            qb.push(" AND t.id IN (");
            for (i, id) in ids.iter().enumerate() {
                if i > 0 {
                    qb.push(", ");
                }
                qb.push_bind(id.clone());
            }
            qb.push(")");
        }
        other => {
            return Err(LedgerError::validation(format!(
                "invalid rule scope '{other}' (expected all_uncategorized, selected_ids, or all)"
            )));
        }
    }
    qb.push(" ORDER BY t.posted_date ASC, t.id ASC");
    let rows = qb.build().fetch_all(&mut **tx).await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let row = TransactionRow {
            id: r.try_get("id")?,
            budget_id: r.try_get("budget_id")?,
            account_id: r.try_get("account_id")?,
            posted_date: r.try_get("posted_date")?,
            amount_minor: r.try_get("amount_minor")?,
            payee_id: r.try_get("payee_id")?,
            raw_payee: r.try_get("raw_payee")?,
            normalized_payee: r.try_get("normalized_payee")?,
            memo: r.try_get("memo")?,
            is_cleared: r.try_get("is_cleared")?,
            is_reconciled: r.try_get("is_reconciled")?,
            pending: r.try_get("pending")?,
            source: r.try_get("source")?,
            is_opening_balance: r.try_get("is_opening_balance")?,
            external_id: r.try_get("external_id")?,
            pending_transaction_id: r.try_get("pending_transaction_id")?,
            import_hash: r.try_get("import_hash")?,
            import_batch_id: r.try_get("import_batch_id")?,
            transfer_pair_id: r.try_get("transfer_pair_id")?,
            category_id: r.try_get("category_id")?,
            plaid_pfc_primary: r.try_get("plaid_pfc_primary")?,
            plaid_pfc_detailed: r.try_get("plaid_pfc_detailed")?,
            user_edited_fields_json: r.try_get("user_edited_fields_json")?,
            source_deleted_at: r.try_get("source_deleted_at")?,
            review_status: r.try_get("review_status")?,
            suggested_category_id: r.try_get("suggested_category_id")?,
            suggested_payee: r.try_get("suggested_payee")?,
            ai_confidence: r.try_get("ai_confidence")?,
            ai_dismissed: r.try_get("ai_dismissed")?,
            ai_suggested_at: r.try_get("ai_suggested_at")?,
            created_at: r.try_get("created_at")?,
            updated_at: r.try_get("updated_at")?,
        };
        out.push(CandidateTxn {
            row,
            account_name: r.try_get("account_name")?,
            account_type: r.try_get("account_type")?,
            payee_display: r.try_get("payee_display")?,
        });
    }
    Ok(out)
}

struct EvaluatedPlan {
    previews: Vec<RuleChangePreview>,
    dry_run_hash: String,
    /// (txn_id, UpdateTransactionInput, rule_id)
    updates: Vec<(String, UpdateTransactionInput, String)>,
}

async fn plan_rule_application_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    scope: &RuleScopeInput,
) -> Result<EvaluatedPlan, LedgerError> {
    let rules = load_enabled_compiled_rules_tx(tx, budget_id).await?;
    let cat_flags = category_flag_map_tx(tx, budget_id).await?;
    let cats: Vec<Category> = sqlx::query_as(
        "SELECT id, budget_id, group_id, name, is_income, is_credit_card_payment, account_id, sort_order, is_archived FROM categories WHERE budget_id = ?1",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;
    let cat_names: HashMap<String, String> = cats.into_iter().map(|c| (c.id, c.name)).collect();

    let candidates = fetch_candidates(tx, budget_id, scope).await?;
    let mut previews = Vec::new();
    let mut updates = Vec::new();

    for cand in candidates {
        let t = &cand.row;
        let subj = RuleSubject {
            payee_display: cand.payee_display.clone().unwrap_or_default(),
            raw_payee: t.raw_payee.clone(),
            memo: t.memo.clone(),
            amount_minor: t.amount_minor,
            account_id: t.account_id.clone(),
            account_type: cand.account_type.clone(),
        };
        for rule in &rules {
            if !rule.matches(&subj) {
                continue;
            }
            let cat_flag = rule
                .actions
                .category_id
                .as_deref()
                .and_then(|cid| cat_flags.get(cid).copied());
            if !action_compatible_with_account(&rule.actions, &cand.account_type, cat_flag) {
                continue;
            }
            let next_cat = rule.actions.category_id.clone().or(t.category_id.clone());
            let next_payee = rule
                .actions
                .payee_name
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty() && *p != cand.payee_display.as_deref().unwrap_or(""))
                .map(str::to_string);
            let next_memo = rule.actions.memo.as_deref().and_then(|m| {
                if m != t.memo {
                    Some(m.to_string())
                } else {
                    None
                }
            });
            let next_cleared = rule
                .actions
                .mark_cleared
                .filter(|c| i64::from(*c) != t.is_cleared);

            if next_cat.as_ref() == t.category_id.as_ref()
                && next_payee.is_none()
                && next_memo.is_none()
                && next_cleared.is_none()
            {
                break; // Rule matched but produced no change; first-match-wins stops here.
            }

            let input = UpdateTransactionInput {
                posted_date: None,
                amount_minor: None,
                payee_name: next_payee.clone(),
                payee_id: None,
                memo: next_memo.clone(),
                category_id: next_cat.clone(),
                clear_category: Some(false),
                is_cleared: next_cleared,
                review_status: Some("ok".to_string()),
                splits: None,
                clear_splits: None,
            };
            previews.push(RuleChangePreview {
                transaction_id: t.id.clone(),
                posted_date: t.posted_date.clone(),
                raw_payee: t.raw_payee.clone(),
                amount_minor: t.amount_minor,
                account_id: t.account_id.clone(),
                account_name: cand.account_name.clone(),
                before_category_id: t.category_id.clone(),
                before_category_name: t
                    .category_id
                    .as_ref()
                    .and_then(|c| cat_names.get(c).cloned()),
                after_category_id: next_cat.clone(),
                after_category_name: next_cat.as_ref().and_then(|c| cat_names.get(c).cloned()),
                after_payee_name: next_payee,
                after_memo: next_memo,
                after_is_cleared: next_cleared,
                rule_id: rule.id.clone(),
                rule_name: rule.name.clone(),
            });
            updates.push((t.id.clone(), input, rule.id.clone()));
            break; // first-match-wins
        }
    }

    let hash_bytes = serde_json::to_vec(&previews)
        .map_err(|e| LedgerError::validation(format!("serialize rule preview: {e}")))?;
    let dry_run_hash: String = Sha256::digest(hash_bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(EvaluatedPlan {
        previews,
        dry_run_hash,
        updates,
    })
}

pub async fn apply_rules_dry_run_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    scope: &RuleScopeInput,
) -> Result<RuleDryRunResult, LedgerError> {
    let plan = plan_rule_application_tx(tx, budget_id, scope).await?;
    Ok(RuleDryRunResult {
        matched_count: plan.previews.len(),
        proposed_changes: plan.previews.into_iter().take(200).collect(),
        dry_run_hash: plan.dry_run_hash,
    })
}

pub async fn apply_rules_commit_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    scope: &RuleScopeInput,
    dry_run_hash: Option<&str>,
    recorder: &mut Recorder,
) -> Result<RuleApplyResult, LedgerError> {
    let plan = plan_rule_application_tx(tx, budget_id, scope).await?;
    if let Some(expected) = dry_run_hash {
        if !expected.is_empty() && expected != plan.dry_run_hash {
            return Err(LedgerError::validation(
                "transactions changed since rules dry run; run dry run again before applying",
            ));
        }
    }

    let mut rule_hits: BTreeMap<String, i64> = BTreeMap::new();
    let mut updated_count = 0usize;
    for (txn_id, input, rule_id) in &plan.updates {
        update_transaction_tx(tx, txn_id, input, false, recorder).await?;
        *rule_hits.entry(rule_id.clone()).or_insert(0) += 1;
        updated_count += 1;
    }

    for (rule_id, hits) in &rule_hits {
        let before =
            fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": rule_id})).await?;
        sqlx::query("UPDATE rules SET hit_count = hit_count + ?2, updated_at = ?3 WHERE id = ?1")
            .bind(rule_id)
            .bind(*hits)
            .bind(now_iso())
            .execute(&mut **tx)
            .await?;
        let after =
            fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": rule_id})).await?;
        if let (Some(b), Some(a)) = (before, after) {
            recorder.record_update(TableName::Rules, b, a);
        }
    }

    Ok(RuleApplyResult {
        updated_count,
        rule_hits,
        change_batch_id: None,
    })
}

pub async fn remember_merchant_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    raw_payee: &str,
    category_id: &str,
    recorder: &mut Recorder,
) -> Result<MerchantMemoryRow, LedgerError> {
    let normalized = normalize_payee(raw_payee);
    if normalized.trim().is_empty() {
        return Err(LedgerError::validation("payee name must not be empty"));
    }
    let cat = get_category_tx(tx, category_id)
        .await?
        .filter(|c| c.budget_id == budget_id)
        .ok_or_else(|| LedgerError::validation("category not found in budget"))?;
    if cat.is_credit_card_payment == 1 {
        return Err(LedgerError::validation(
            "credit-card payment categories cannot be merchant defaults",
        ));
    }

    let existing: Option<MerchantMemoryRow> = sqlx::query_as(
        "SELECT id, budget_id, normalized_payee, category_id, confirmed_count, last_used_at, created_at \
         FROM merchant_memory WHERE budget_id = ?1 AND normalized_payee = ?2",
    )
    .bind(budget_id)
    .bind(&normalized)
    .fetch_optional(&mut **tx)
    .await?;

    let now = now_iso();
    if let Some(ex) = existing {
        let before = fetch_row_by_pk(
            tx,
            TableName::MerchantMemory,
            &serde_json::json!({"id": ex.id}),
        )
        .await?;
        sqlx::query(
            "UPDATE merchant_memory SET category_id = ?2, confirmed_count = confirmed_count + 1, last_used_at = ?3 WHERE id = ?1",
        )
        .bind(&ex.id)
        .bind(category_id)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        if let Some(b) = before {
            if let Some(a) = fetch_row_by_pk(
                tx,
                TableName::MerchantMemory,
                &serde_json::json!({"id": ex.id}),
            )
            .await?
            {
                recorder.record_update(TableName::MerchantMemory, b, a);
            }
        }
    } else {
        let id = new_id();
        sqlx::query(
            "INSERT INTO merchant_memory (id, budget_id, normalized_payee, category_id, confirmed_count, last_used_at, created_at) \
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5)",
        )
        .bind(&id)
        .bind(budget_id)
        .bind(&normalized)
        .bind(category_id)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        if let Some(row) = fetch_row_by_pk(
            tx,
            TableName::MerchantMemory,
            &serde_json::json!({"id": id}),
        )
        .await?
        {
            recorder.record_create(TableName::MerchantMemory, row);
        }
    }

    // Also mirror onto payees.default_category_id so existing payee lists reflect the preference.
    let payee_id = upsert_payee_tx(tx, budget_id, raw_payee, recorder).await?;
    if let Some(pid) = payee_id {
        let pbefore =
            fetch_row_by_pk(tx, TableName::Payees, &serde_json::json!({"id": pid})).await?;
        sqlx::query("UPDATE payees SET default_category_id = ?2 WHERE id = ?1")
            .bind(&pid)
            .bind(category_id)
            .execute(&mut **tx)
            .await?;
        if let Some(pb) = pbefore {
            if let Some(pa) =
                fetch_row_by_pk(tx, TableName::Payees, &serde_json::json!({"id": pid})).await?
            {
                if pb != pa {
                    recorder.record_update(TableName::Payees, pb, pa);
                }
            }
        }
    }

    sqlx::query_as(
        "SELECT id, budget_id, normalized_payee, category_id, confirmed_count, last_used_at, created_at \
         FROM merchant_memory WHERE budget_id = ?1 AND normalized_payee = ?2",
    )
    .bind(budget_id)
    .bind(&normalized)
    .fetch_one(&mut **tx)
    .await
    .map_err(LedgerError::from)
}

pub async fn list_merchant_memory(
    pool: &SqlitePool,
    budget_id: &str,
) -> Result<Vec<MerchantMemoryRow>, LedgerError> {
    Ok(sqlx::query_as(
        "SELECT id, budget_id, normalized_payee, category_id, confirmed_count, last_used_at, created_at \
         FROM merchant_memory WHERE budget_id = ?1 ORDER BY last_used_at DESC",
    )
    .bind(budget_id)
    .fetch_all(pool)
    .await?)
}

pub async fn finish_rule_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    description: &str,
    source: &str,
    rec: Recorder,
) -> Result<Option<String>, LedgerError> {
    Ok(
        finish_budget_mutation_tx(tx, budget_id, description, source, rec)
            .await?
            .map(|b| b.id),
    )
}
