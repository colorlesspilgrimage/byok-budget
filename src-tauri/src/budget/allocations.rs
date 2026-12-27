use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::budget::engine::{
    compute_series_range_tx, get_budget_month_tx, policy_for_month, BudgetMonthSummary,
};
use crate::db::undo::{fetch_row_by_pk, Recorder, TableName};
use crate::ledger::categories::get_category_tx;
use crate::ledger::{first_day_of_month, new_id, shift_month, validate_ym, LedgerError};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationAmountInput {
    pub category_id: String,
    pub amount_minor: i64,
}

fn check_allocation_floor(
    before: &BudgetMonthSummary,
    after_budgeted: &HashMap<String, i64>,
    context: &str,
) -> Result<(), LedgerError> {
    let mut total_budgeted_after: i64 = 0;
    let mut after_avail_map: HashMap<String, i64> = HashMap::new();
    for c in &before.categories {
        let b = after_budgeted
            .get(&c.category_id)
            .copied()
            .unwrap_or(c.budgeted_minor);
        total_budgeted_after += b;
        after_avail_map.insert(
            c.category_id.clone(),
            c.available_minor + (b - c.budgeted_minor),
        );
    }
    for c in &before.categories {
        let a_av = after_avail_map.get(&c.category_id).copied().unwrap_or(0);
        let min_allowed = 0i64.min(c.available_minor);
        if a_av < min_allowed {
            return Err(LedgerError::validation(format!(
                "{context}: category '{}' Available would drop to {} (minimum allowed {})",
                c.name, a_av, min_allowed
            )));
        }
    }
    let total_budgeted_delta = total_budgeted_after - before.budgeted_total_minor;
    let rta_after = before.rta_minor - total_budgeted_delta;
    let min_rta = 0i64.min(before.rta_minor);
    if rta_after < min_rta {
        return Err(LedgerError::validation(format!(
            "{context}: Ready to Assign would become {rta_after} (minimum allowed {min_rta}; available RTA is {})",
            before.rta_minor
        )));
    }
    Ok(())
}

async fn materialize_budget_month_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    ym: &str,
    recorder: &mut Recorder,
) -> Result<String, LedgerError> {
    validate_ym(ym)?;
    let month_first = first_day_of_month(ym);
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM budget_months WHERE budget_id = ?1 AND month = ?2")
            .bind(budget_id)
            .bind(&month_first)
            .fetch_optional(&mut **tx)
            .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    // Per ACCOUNTING.md §4.3, Held rolls forward unchanged unless the user explicitly takes a
    // hold/release action in that month. NULL income_held_minor means "inherit Held(M-1)" dynamically
    // so later edits to earlier months' holds propagate to months that only had allocations.
    let id = new_id();
    sqlx::query("INSERT INTO budget_months (id, budget_id, month, income_held_minor, notes) VALUES (?1, ?2, ?3, NULL, '')")
        .bind(&id)
        .bind(budget_id)
        .bind(&month_first)
        .execute(&mut **tx)
        .await?;
    if let Some(row) =
        fetch_row_by_pk(tx, TableName::BudgetMonths, &serde_json::json!({"id": id})).await?
    {
        recorder.record_create(TableName::BudgetMonths, row);
    }
    Ok(id)
}

async fn upsert_allocation_row_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_month_id: &str,
    category_id: &str,
    budgeted_minor: i64,
    recorder: &mut Recorder,
) -> Result<(), LedgerError> {
    let pk = serde_json::json!({"budget_month_id": budget_month_id, "category_id": category_id});
    let existing = fetch_row_by_pk(tx, TableName::BudgetAllocations, &pk).await?;
    if let Some(before) = existing {
        let old_val = before
            .get("budgeted_minor")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if old_val != budgeted_minor {
            sqlx::query(
                "UPDATE budget_allocations SET budgeted_minor = ?3 WHERE budget_month_id = ?1 AND category_id = ?2",
            )
            .bind(budget_month_id)
            .bind(category_id)
            .bind(budgeted_minor)
            .execute(&mut **tx)
            .await?;
            let after = fetch_row_by_pk(tx, TableName::BudgetAllocations, &pk)
                .await?
                .unwrap();
            recorder.record_update(TableName::BudgetAllocations, before, after);
        }
    } else if budgeted_minor != 0 {
        sqlx::query(
            "INSERT INTO budget_allocations (budget_month_id, category_id, budgeted_minor) VALUES (?1, ?2, ?3)",
        )
        .bind(budget_month_id)
        .bind(category_id)
        .bind(budgeted_minor)
        .execute(&mut **tx)
        .await?;
        if let Some(row) = fetch_row_by_pk(tx, TableName::BudgetAllocations, &pk).await? {
            recorder.record_create(TableName::BudgetAllocations, row);
        }
    }
    Ok(())
}

pub async fn set_allocation_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    category_id: &str,
    budgeted_minor: i64,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    let cat = get_category_tx(tx, category_id)
        .await?
        .filter(|c| c.budget_id == budget_id)
        .ok_or_else(|| {
            LedgerError::validation(format!("category {category_id} not found in budget"))
        })?;
    if cat.is_income == 1 {
        return Err(LedgerError::validation(
            "income categories cannot receive budget allocations",
        ));
    }
    let before = get_budget_month_tx(tx, budget_id, month).await?;
    let mut after_budgeted: HashMap<String, i64> = before
        .categories
        .iter()
        .map(|c| (c.category_id.clone(), c.budgeted_minor))
        .collect();
    after_budgeted.insert(category_id.to_string(), budgeted_minor);
    check_allocation_floor(&before, &after_budgeted, "Set allocation")?;

    let bm_id = materialize_budget_month_tx(tx, budget_id, month, recorder).await?;
    upsert_allocation_row_tx(tx, &bm_id, category_id, budgeted_minor, recorder).await?;
    get_budget_month_tx(tx, budget_id, month).await
}

pub async fn apply_absolute_budgeted_map_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    desired: &HashMap<String, i64>,
    context: &str,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    let before = get_budget_month_tx(tx, budget_id, month).await?;
    let mut after_budgeted: HashMap<String, i64> = before
        .categories
        .iter()
        .map(|c| (c.category_id.clone(), c.budgeted_minor))
        .collect();
    if !desired.is_empty() {
        let cats: Vec<(String, i64)> =
            sqlx::query_as("SELECT id, is_income FROM categories WHERE budget_id = ?1")
                .bind(budget_id)
                .fetch_all(&mut **tx)
                .await?;
        let cat_income: HashMap<String, i64> = cats.into_iter().collect();
        for (cid, val) in desired {
            let Some(&is_income) = cat_income.get(cid) else {
                return Err(LedgerError::validation(format!(
                    "category {cid} not found in budget"
                )));
            };
            if is_income == 1 {
                return Err(LedgerError::validation(
                    "cannot allocate to income category",
                ));
            }
            after_budgeted.insert(cid.clone(), *val);
        }
    }
    check_allocation_floor(&before, &after_budgeted, context)?;

    let mut pairs: Vec<(String, i64)> = desired.iter().map(|(k, v)| (k.clone(), *v)).collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    let bm_id = materialize_budget_month_tx(tx, budget_id, month, recorder).await?;
    for (cid, val) in pairs {
        upsert_allocation_row_tx(tx, &bm_id, &cid, val, recorder).await?;
    }
    get_budget_month_tx(tx, budget_id, month).await
}

pub async fn move_budget_money_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    from_category_id: Option<String>,
    to_category_id: Option<String>,
    amount_minor: i64,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    if amount_minor <= 0 {
        return Err(LedgerError::validation(
            "move money amount must be positive cents",
        ));
    }
    if from_category_id.is_none() && to_category_id.is_none() {
        return Err(LedgerError::validation(
            "either source or destination must be a category",
        ));
    }
    if from_category_id.is_some() && from_category_id == to_category_id {
        return Err(LedgerError::validation(
            "source and target categories are the same",
        ));
    }
    let before = get_budget_month_tx(tx, budget_id, month).await?;
    let mut desired: HashMap<String, i64> = HashMap::new();
    if let Some(fid) = &from_category_id {
        let src = before
            .categories
            .iter()
            .find(|c| &c.category_id == fid)
            .ok_or_else(|| {
                LedgerError::validation("source category not found or not a non-income category")
            })?;
        desired.insert(fid.clone(), src.budgeted_minor - amount_minor);
    }
    if let Some(tid) = &to_category_id {
        let dst = before
            .categories
            .iter()
            .find(|c| &c.category_id == tid)
            .ok_or_else(|| {
                LedgerError::validation("target category not found or not a non-income category")
            })?;
        let cur = desired.get(tid).copied().unwrap_or(dst.budgeted_minor);
        desired.insert(tid.clone(), cur + amount_minor);
    }
    apply_absolute_budgeted_map_tx(tx, budget_id, month, &desired, "Move money", recorder).await
}

pub async fn assign_ready_to_assign_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    strategy: &str,
    category_ids: Option<Vec<String>>,
    amounts: Option<Vec<AllocationAmountInput>>,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    let before = get_budget_month_tx(tx, budget_id, month).await?;
    let mut desired: HashMap<String, i64> = HashMap::new();

    match strategy {
        "underfunded" => {
            let mut targets: Vec<_> = before
                .categories
                .iter()
                .filter(|c| c.available_minor < 0 && !c.is_credit_card_payment)
                .filter(|c| {
                    category_ids
                        .as_ref()
                        .map(|ids| ids.contains(&c.category_id))
                        .unwrap_or(true)
                })
                .cloned()
                .collect();
            targets.sort_by(|a, b| {
                a.available_minor
                    .cmp(&b.available_minor)
                    .then_with(|| a.category_id.cmp(&b.category_id))
            });
            let mut rta_left = before.rta_minor.max(0);
            for t in targets {
                if rta_left == 0 {
                    break;
                }
                let need = -t.available_minor;
                let give = need.min(rta_left);
                if give > 0 {
                    desired.insert(t.category_id.clone(), t.budgeted_minor + give);
                    rta_left -= give;
                }
            }
        }
        "equal_split" => {
            if before.rta_minor <= 0 {
                return Err(LedgerError::validation(
                    "no positive Ready to Assign to distribute",
                ));
            }
            let mut targets: Vec<_> = before
                .categories
                .iter()
                .filter(|c| !c.is_archived && !c.is_credit_card_payment)
                .filter(|c| {
                    category_ids
                        .as_ref()
                        .map(|ids| ids.contains(&c.category_id))
                        .unwrap_or(true)
                })
                .cloned()
                .collect();
            targets.sort_by(|a, b| a.category_id.cmp(&b.category_id));
            if targets.is_empty() {
                return Err(LedgerError::validation(
                    "no eligible expense categories to assign to",
                ));
            }
            let n = targets.len() as i64;
            let base = before.rta_minor / n;
            let rem = before.rta_minor % n;
            for (i, t) in targets.iter().enumerate() {
                let extra = if (i as i64) < rem { 1 } else { 0 };
                desired.insert(t.category_id.clone(), t.budgeted_minor + base + extra);
            }
        }
        "explicit" => {
            let items = amounts
                .ok_or_else(|| LedgerError::validation("explicit strategy requires amounts"))?;
            for item in items {
                if item.amount_minor < 0 {
                    return Err(LedgerError::validation(
                        "assign amounts must be non-negative",
                    ));
                }
                let cur = before
                    .categories
                    .iter()
                    .find(|c| c.category_id == item.category_id)
                    .map(|c| c.budgeted_minor)
                    .ok_or_else(|| {
                        LedgerError::validation(format!(
                            "category {} is not a budget envelope",
                            item.category_id
                        ))
                    })?;
                let e = desired.entry(item.category_id.clone()).or_insert(cur);
                *e += item.amount_minor;
            }
        }
        _ => {
            return Err(LedgerError::validation(format!(
                "unknown auto-assign strategy '{strategy}' (expected underfunded, equal_split, or explicit)"
            )));
        }
    }

    apply_absolute_budgeted_map_tx(tx, budget_id, month, &desired, "Auto-assign", recorder).await
}

pub async fn hold_for_next_month_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    delta_minor: i64,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    let before = get_budget_month_tx(tx, budget_id, month).await?;
    let new_held = before.held_minor + delta_minor;
    if new_held < 0 {
        return Err(LedgerError::validation(format!(
            "hold reserve cannot go below 0 (current held {}, requested delta {delta_minor})",
            before.held_minor
        )));
    }
    set_held_absolute_tx(
        tx,
        budget_id,
        month,
        before.rta_minor,
        before.held_minor,
        new_held,
        recorder,
    )
    .await
}

pub async fn set_hold_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    held_minor: i64,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    if held_minor < 0 {
        return Err(LedgerError::validation("held amount cannot be negative"));
    }
    let before = get_budget_month_tx(tx, budget_id, month).await?;
    set_held_absolute_tx(
        tx,
        budget_id,
        month,
        before.rta_minor,
        before.held_minor,
        held_minor,
        recorder,
    )
    .await
}

async fn set_held_absolute_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    rta_before: i64,
    old_held: i64,
    new_held: i64,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    let rta_after = rta_before + (old_held - new_held);
    if rta_after < 0 {
        return Err(LedgerError::validation(format!(
            "hold/release would drive Ready to Assign negative ({rta_after}); unassign budgeted funds first"
        )));
    }
    let bm_id = materialize_budget_month_tx(tx, budget_id, month, recorder).await?;
    let pk = serde_json::json!({"id": bm_id});
    let before_row = fetch_row_by_pk(tx, TableName::BudgetMonths, &pk)
        .await?
        .unwrap();
    sqlx::query("UPDATE budget_months SET income_held_minor = ?2 WHERE id = ?1")
        .bind(&bm_id)
        .bind(new_held)
        .execute(&mut **tx)
        .await?;
    let after_row = fetch_row_by_pk(tx, TableName::BudgetMonths, &pk)
        .await?
        .unwrap();
    if before_row != after_row {
        recorder.record_update(TableName::BudgetMonths, before_row, after_row);
    }
    get_budget_month_tx(tx, budget_id, month).await
}

pub async fn copy_last_month_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    let prior_ym = shift_month(month, -1);
    let prior = get_budget_month_tx(tx, budget_id, &prior_ym).await?;
    let desired: HashMap<String, i64> = prior
        .categories
        .iter()
        .filter(|c| !c.is_credit_card_payment)
        .map(|c| (c.category_id.clone(), c.budgeted_minor))
        .collect();
    apply_absolute_budgeted_map_tx(tx, budget_id, month, &desired, "Copy last month", recorder)
        .await
}

pub async fn quick_fill_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
    mode: &str,
    category_ids: Option<Vec<String>>,
    recorder: &mut Recorder,
) -> Result<BudgetMonthSummary, LedgerError> {
    match mode {
        "prior_month_budgeted" => copy_last_month_tx(tx, budget_id, month, recorder).await,
        "underfunded" => {
            assign_ready_to_assign_tx(
                tx,
                budget_id,
                month,
                "underfunded",
                category_ids,
                None,
                recorder,
            )
            .await
        }
        "trailing_3_month_average" => {
            validate_ym(month)?;
            let prev1 = shift_month(month, -1);
            let prev3 = shift_month(month, -3);
            let series = compute_series_range_tx(tx, budget_id, &prev3, &prev1).await?;
            let before = get_budget_month_tx(tx, budget_id, month).await?;
            let mut desired: HashMap<String, i64> = HashMap::new();
            for c in &before.categories {
                if c.is_credit_card_payment || c.is_archived {
                    continue;
                }
                if category_ids
                    .as_ref()
                    .map(|ids| !ids.contains(&c.category_id))
                    .unwrap_or(false)
                {
                    continue;
                }
                let mut spend_sum = 0i64;
                for i in 1..=3 {
                    let ym = shift_month(month, -i);
                    if let Some(s) = series.get(&ym) {
                        if let Some(cs) =
                            s.categories.iter().find(|x| x.category_id == c.category_id)
                        {
                            spend_sum += (-cs.activity_minor).max(0);
                        }
                    }
                }
                let avg = (spend_sum + 1) / 3;
                desired.insert(c.category_id.clone(), avg);
            }
            apply_absolute_budgeted_map_tx(
                tx,
                budget_id,
                month,
                &desired,
                "Trailing 3-month average fill",
                recorder,
            )
            .await
        }
        _ => Err(LedgerError::validation(format!(
            "unknown quick-fill mode '{mode}'"
        ))),
    }
}

pub async fn set_overspending_policy_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    policy: &str,
    current_month: Option<&str>,
    recorder: &mut Recorder,
) -> Result<(), LedgerError> {
    crate::budget::engine::OverspendingPolicy::from_str_opt(policy)?;
    let cur = match current_month {
        Some(m) => {
            validate_ym(m)?;
            m.to_string()
        }
        None => chrono::Local::now().format("%Y-%m").to_string(),
    };
    let effective_month = shift_month(&cur, 1);

    let pk = serde_json::json!({"id": budget_id});
    let before_row = fetch_row_by_pk(tx, TableName::Budgets, &pk)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("budget {budget_id}")))?;
    let settings_str = before_row
        .get("settings_json")
        .and_then(|v| v.as_str())
        .unwrap_or("{}");
    let mut val: serde_json::Value =
        serde_json::from_str(settings_str).unwrap_or_else(|_| serde_json::json!({}));
    let mut changes =
        crate::budget::engine::parse_overspending_policy_info(settings_str).policy_changes;
    changes.retain(|c| c.month != effective_month);
    changes.push(crate::budget::engine::PolicyChange {
        month: effective_month.clone(),
        policy: policy.to_string(),
    });
    changes.sort_by(|a, b| a.month.cmp(&b.month));
    if val.get("overspendingPolicy").is_none() {
        val["overspendingPolicy"] = serde_json::json!("subtract-from-next-month-to-budget");
    }
    val["policyChanges"] = serde_json::to_value(&changes).unwrap();
    val["pendingOverspendingPolicy"] = serde_json::json!(policy);
    val["pendingOverspendingPolicyEffectiveMonth"] = serde_json::json!(effective_month);

    sqlx::query("UPDATE budgets SET settings_json = ?2 WHERE id = ?1")
        .bind(budget_id)
        .bind(val.to_string())
        .execute(&mut **tx)
        .await?;
    let after_row = fetch_row_by_pk(tx, TableName::Budgets, &pk).await?.unwrap();
    recorder.record_update(TableName::Budgets, before_row, after_row);
    Ok(())
}

pub async fn get_current_policy_for_month_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
) -> Result<String, LedgerError> {
    let s: String = sqlx::query_scalar("SELECT settings_json FROM budgets WHERE id = ?1")
        .bind(budget_id)
        .fetch_one(&mut **tx)
        .await?;
    Ok(policy_for_month(&s, month).as_str().to_string())
}
