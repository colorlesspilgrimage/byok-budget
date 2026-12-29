//! Budget summary, category spending and savings goal tool handlers.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::ai::AiError;
use crate::budget::engine::get_budget_month;

use super::cards::{
    BudgetCardCategory, BudgetSummaryCardData, CategorySpendSeriesItem, CategorySpendingCardData,
    MonthSpendPoint,
};
use super::{resolve_month, ToolContext, ToolOutput, UiCard};

pub(super) async fn tool_budget_summary(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let month = resolve_month(ctx.pool, ctx.budget_id, args.get("month")).await?;
    let s = get_budget_month(ctx.pool, ctx.budget_id, &month).await?;
    let mut overspent: Vec<BudgetCardCategory> = s
        .categories
        .iter()
        .filter(|c| c.available_minor < 0)
        .map(|c| BudgetCardCategory {
            category_id: c.category_id.clone(),
            name: c.name.clone(),
            group_name: c.group_name.clone(),
            budgeted_minor: c.budgeted_minor,
            activity_minor: c.activity_minor,
            available_minor: c.available_minor,
        })
        .collect();
    overspent.sort_by_key(|c| c.available_minor);

    let mut largest: Vec<BudgetCardCategory> = s
        .categories
        .iter()
        .map(|c| BudgetCardCategory {
            category_id: c.category_id.clone(),
            name: c.name.clone(),
            group_name: c.group_name.clone(),
            budgeted_minor: c.budgeted_minor,
            activity_minor: c.activity_minor,
            available_minor: c.available_minor,
        })
        .collect();
    largest.sort_by_key(|c| -c.budgeted_minor);
    largest.truncate(8);
    overspent.truncate(8);

    let data = BudgetSummaryCardData {
        month: month.clone(),
        currency_code: ctx.currency_code.clone(),
        rta_minor: s.rta_minor,
        held_minor: s.held_minor,
        income_minor: s.income_minor,
        budgeted_total_minor: s.budgeted_total_minor,
        activity_total_minor: s.activity_total_minor,
        available_total_minor: s.available_total_minor,
        cash_total_minor: s.cash_total_minor,
        master_identity_ok: s.master_identity_ok,
        overspent: overspent.clone(),
        largest_budgeted: largest.clone(),
    };
    let model_overspent: Vec<Value> = overspent
        .iter()
        .map(|c| json!({"categoryId": c.category_id, "categoryName": c.name, "available": ctx.amount_str(c.available_minor), "budgeted": ctx.amount_str(c.budgeted_minor)}))
        .collect();
    let model_largest: Vec<Value> = largest
        .iter()
        .map(|c| json!({"categoryId": c.category_id, "categoryName": c.name, "budgeted": ctx.amount_str(c.budgeted_minor), "available": ctx.amount_str(c.available_minor)}))
        .collect();
    let model_payload = json!({
        "month": month,
        "currency": ctx.currency_code,
        "readyToAssign": ctx.amount_str(s.rta_minor),
        "heldForNextMonth": ctx.amount_str(s.held_minor),
        "income": ctx.amount_str(s.income_minor),
        "totalBudgeted": ctx.amount_str(s.budgeted_total_minor),
        "totalSpent": ctx.amount_str(s.activity_total_minor),
        "totalAvailable": ctx.amount_str(s.available_total_minor),
        "overspentCategories": model_overspent,
        "largestBudgetedCategories": model_largest,
    });
    Ok(ToolOutput {
        summary: format!(
            "Budget {month}: RTA {}, budgeted {}",
            ctx.amount_str(s.rta_minor),
            ctx.amount_str(s.budgeted_total_minor)
        ),
        model_payload,
        ui_card: Some(UiCard::BudgetSummary { data }),
        created_proposal: None,
    })
}

pub(super) async fn tool_category_spending(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let months_count = args
        .get("months")
        .and_then(Value::as_i64)
        .unwrap_or(3)
        .clamp(1, 12);
    let end_month = resolve_month(ctx.pool, ctx.budget_id, args.get("month")).await?;
    let months_list: Vec<String> = (0..months_count)
        .rev()
        .map(|k| crate::ledger::shift_month(&end_month, -k as i32))
        .collect();
    let first_ym = months_list.first().cloned().unwrap_or(end_month.clone());

    let cats: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT c.id, c.name, g.name FROM categories c JOIN category_groups g ON g.id = c.group_id \
         WHERE c.budget_id = ?1 AND c.is_archived = 0 AND c.is_income = 0 AND c.is_credit_card_payment = 0 ORDER BY g.sort_order, c.sort_order",
    )
    .bind(ctx.budget_id)
    .fetch_all(ctx.pool)
    .await?;

    let want_id = args.get("categoryId").and_then(Value::as_str);
    let want_name = args
        .get("categoryName")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let filtered_cats: Vec<(String, String, String)> = if want_id.is_some() || want_name.is_some() {
        cats.into_iter()
            .filter(|(id, cname, _)| {
                want_id.is_some_and(|wid| wid == id.as_str())
                    || want_name.as_ref().is_some_and(|wn| {
                        cname.to_lowercase().contains(wn.as_str())
                            || wn.contains(&cname.to_lowercase())
                    })
            })
            .collect()
    } else {
        cats
    };

    if filtered_cats.is_empty() {
        return Ok(ToolOutput {
            model_payload: json!({ "found": false, "months": months_list }),
            ui_card: None,
            summary: "No matching expense categories".to_string(),
            created_proposal: None,
        });
    }

    // Net expense-category spend (positive = net outflow) per category per month over on-budget
    // accounts, including split legs and net of refunds (matching budget category activity sign).
    let first_day = crate::ledger::first_day_of_month(&first_ym);
    let next_after_end =
        crate::ledger::first_day_of_month(&crate::ledger::shift_month(&end_month, 1));
    let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT category_id, ym, SUM(-amt) FROM ( \
            SELECT t.category_id AS category_id, t.account_id AS account_id, substr(t.posted_date, 1, 7) AS ym, t.amount_minor AS amt \
            FROM transactions t JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id \
            WHERE t.budget_id = ",
    );
    qb.push_bind(ctx.budget_id.to_string());
    qb.push(
        " AND a.include_in_budget = 1 AND t.source_deleted_at IS NULL AND t.pending = 0 \
            AND t.is_opening_balance = 0 AND t.transfer_pair_id IS NULL \
            AND t.category_id IS NOT NULL \
            AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id) \
            AND t.posted_date >= ",
    );
    qb.push_bind(first_day.clone());
    qb.push(" AND t.posted_date < ");
    qb.push_bind(next_after_end.clone());
    qb.push(
        " UNION ALL \
            SELECT s.category_id, t.account_id, substr(t.posted_date, 1, 7) AS ym, s.amount_minor \
            FROM transaction_splits s JOIN transactions t ON t.id = s.transaction_id \
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id \
            WHERE t.budget_id = ",
    );
    qb.push_bind(ctx.budget_id.to_string());
    qb.push(
        " AND a.include_in_budget = 1 AND t.source_deleted_at IS NULL AND t.pending = 0 \
            AND t.is_opening_balance = 0 AND t.transfer_pair_id IS NULL AND s.category_id IS NOT NULL \
            AND t.posted_date >= ",
    );
    qb.push_bind(first_day);
    qb.push(" AND t.posted_date < ");
    qb.push_bind(next_after_end);
    qb.push(") WHERE 1 = 1");
    if !ctx.excluded_accounts.is_empty() {
        let mut ex: Vec<&String> = ctx.excluded_accounts.iter().collect();
        ex.sort();
        qb.push(" AND account_id NOT IN (");
        for (i, aid) in ex.iter().enumerate() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push_bind((*aid).clone());
        }
        qb.push(")");
    }
    qb.push(" GROUP BY category_id, ym");
    let rows: Vec<(String, String, i64)> = qb.build_query_as().fetch_all(ctx.pool).await?;
    let mut spend: HashMap<(String, String), i64> = HashMap::new();
    for (cid, ym, val) in rows {
        spend.insert((cid, ym), val);
    }

    let mut items: Vec<CategorySpendSeriesItem> = Vec::new();
    for (cid, cname, gname) in filtered_cats {
        let pts: Vec<MonthSpendPoint> = months_list
            .iter()
            .map(|m| MonthSpendPoint {
                month: m.clone(),
                spend_minor: spend.get(&(cid.clone(), m.clone())).copied().unwrap_or(0),
                budgeted_minor: 0,
            })
            .collect();
        let total: i64 = pts.iter().map(|p| p.spend_minor).sum();
        let avg = (total as f64 / pts.len().max(1) as f64).round() as i64;
        items.push(CategorySpendSeriesItem {
            category_id: cid,
            category_name: cname,
            group_name: gname,
            months: pts,
            total_spend_minor: total,
            average_monthly_spend_minor: avg,
        });
    }
    items.sort_by_key(|it| -it.total_spend_minor);
    if want_id.is_none() && want_name.is_none() {
        items.truncate(12);
    }
    items.truncate(30);

    let model_cats: Vec<Value> = items
        .iter()
        .map(|it| {
            let m: Vec<Value> = it
                .months
                .iter()
                .map(|p| json!({ "month": p.month, "spend": ctx.amount_str(p.spend_minor) }))
                .collect();
            json!({ "categoryId": it.category_id, "name": it.category_name, "group": it.group_name, "months": m, "totalSpend": ctx.amount_str(it.total_spend_minor) })
        })
        .collect();
    let summary = if items.len() == 1 {
        format!(
            "{} spending over {} months: {}",
            items[0].category_name,
            months_list.len(),
            ctx.amount_str(items[0].total_spend_minor)
        )
    } else {
        format!(
            "Top {} categories over {} months",
            items.len(),
            months_list.len()
        )
    };
    let model_payload =
        json!({ "monthFrom": first_ym, "monthTo": end_month, "categories": model_cats });
    Ok(ToolOutput {
        model_payload,
        ui_card: Some(UiCard::CategorySpending {
            data: CategorySpendingCardData {
                month_from: first_ym,
                month_to: end_month,
                categories: items,
            },
        }),
        summary,
        created_proposal: None,
    })
}

pub(super) async fn tool_savings_goals(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let month = args
        .get("month")
        .and_then(Value::as_str)
        .map(str::to_string);
    let goals =
        crate::ledger::goals::compute_goal_views(ctx.pool, ctx.budget_id, false, month.as_deref())
            .await
            .map_err(|e| AiError::Config(e.to_string()))?;
    let items: Vec<Value> = goals
        .iter()
        .map(|g| {
            json!({
                "categoryId": g.category_id,
                "name": g.name,
                "target": ctx.amount_str(g.target_minor),
                "funded": ctx.amount_str(g.funded_minor),
                "remaining": ctx.amount_str(g.remaining_minor),
                "percentComplete": g.percent_complete,
                "monthlyNeeded": g.monthly_needed_minor.map(|m| ctx.amount_str(m)),
                "targetDate": g.target_date,
                "overdue": g.overdue,
            })
        })
        .collect();
    Ok(ToolOutput {
        model_payload: json!({ "goals": items }),
        ui_card: None,
        summary: format!("Loaded {} savings goal(s)", goals.len()),
        created_proposal: None,
    })
}
