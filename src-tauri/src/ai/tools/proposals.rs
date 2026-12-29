//! Proposal-creating tool handlers (recategorization and budget allocation).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};

use crate::ai::budget_plan::{
    build_budget_history_stats, build_budget_plan_payload, build_preview_from_allocations,
    current_pool_for_month, fit_budget_plan_to_pool,
};
use crate::ai::privacy::load_category_prompt_entries;
use crate::ai::proposals::{create_proposal_inner, get_ai_proposal_inner};
use crate::ai::AiError;

use super::{ToolContext, ToolOutput, UiCard};

pub(super) async fn tool_propose_recategorization(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let empty_arr = Vec::new();
    let arr = args
        .get("items")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr);
    if arr.is_empty() {
        return Err(AiError::Config(
            "propose_recategorization requires a non-empty items array".into(),
        ));
    }
    if arr.len() > 100 {
        return Err(AiError::Config(
            "too_many_items: propose_recategorization accepts at most 100 items per call".into(),
        ));
    }

    let allowed_cats = load_category_prompt_entries(ctx.pool, ctx.budget_id).await?;
    let cat_by_id: HashMap<String, (String, String)> = allowed_cats
        .into_iter()
        .map(|c| (c.id, (c.name, c.direction)))
        .collect();

    let mut recats: Vec<Value> = Vec::new();
    let mut prev_map = serde_json::Map::new();
    let mut preview_items: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    let mut skipped = 0usize;

    for item in arr {
        let (Some(tid), Some(cid)) = (
            item.get("transactionId").and_then(Value::as_str),
            item.get("categoryId").and_then(Value::as_str),
        ) else {
            skipped += 1;
            continue;
        };
        if !seen.insert(tid.to_string()) {
            skipped += 1;
            continue;
        }
        let Some((to_name, direction)) = cat_by_id.get(cid) else {
            skipped += 1;
            continue;
        };
        type ToolRecatRow = (
            Option<String>,
            Option<String>,
            i64,
            String,
            i64,
            i64,
            String,
            Option<String>,
        );
        let row: Option<ToolRecatRow> =
            sqlx::query_as(
                "SELECT t.category_id, t.transfer_pair_id, t.is_opening_balance, t.posted_date, t.amount_minor, \
                 t.is_reconciled, COALESCE(t.normalized_payee, t.raw_payee), t.source_deleted_at \
                 FROM transactions t WHERE t.id = ?1 AND t.budget_id = ?2",
            )
            .bind(tid)
            .bind(ctx.budget_id)
            .fetch_optional(ctx.pool)
            .await?;
        let Some((cur_cat, pair_id, opening, posted, amount, is_reconciled, payee, deleted)) = row
        else {
            skipped += 1;
            continue;
        };
        if pair_id.is_some() || opening != 0 || is_reconciled != 0 || deleted.is_some() {
            skipped += 1;
            continue;
        }
        let has_splits: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM transaction_splits WHERE transaction_id = ?1")
                .bind(tid)
                .fetch_one(ctx.pool)
                .await?;
        if has_splits > 0 || cur_cat.as_deref() == Some(cid) {
            skipped += 1;
            continue;
        }
        if direction == "income" && amount <= 0 {
            skipped += 1;
            continue;
        }
        if direction != "income" && amount > 0 {
            // Allow positive refunds into expense envelopes, which M1 supports.
        }
        let from_name: Option<String> = match &cur_cat {
            Some(fc) => {
                sqlx::query_scalar("SELECT name FROM categories WHERE id = ?1 AND budget_id = ?2")
                    .bind(fc)
                    .bind(ctx.budget_id)
                    .fetch_optional(ctx.pool)
                    .await?
            }
            None => None,
        };
        prev_map.insert(tid.to_string(), json!(cur_cat.clone()));
        recats.push(json!({ "transactionId": tid, "categoryId": cid }));
        preview_items.push(json!({
            "transactionId": tid,
            "date": posted,
            "payee": payee,
            "amountMinor": amount,
            "fromCategoryId": cur_cat.clone(),
            "fromCategoryName": from_name.unwrap_or_else(|| "Uncategorized".to_string()),
            "toCategoryId": cid,
            "toCategoryName": to_name,
        }));
    }

    if recats.is_empty() {
        return Err(AiError::Config(
            "no eligible transactions remained for recategorization (transfers, opening balances, reconciled, splits, or already-categorized rows are skipped)".into(),
        ));
    }

    let title = args
        .get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Recategorize transactions");
    let rationale = args
        .get("rationale")
        .and_then(Value::as_str)
        .unwrap_or("Proposed by AI assistant from transaction context");
    let payload = json!({
        "recategorizations": recats,
        "previousCategoryById": prev_map,
    });
    let diff = json!({
        "kind": "recategorize",
        "count": preview_items.len(),
        "skippedCount": skipped,
        "items": preview_items,
    });
    let proposal = create_proposal_inner(
        ctx.pool,
        ctx.budget_id,
        "recategorize",
        title,
        rationale,
        &payload,
        &diff,
        "ai_proposal",
    )
    .await?;
    let count = preview_items.len();
    Ok(ToolOutput {
        model_payload: json!({
            "proposalId": proposal.id,
            "status": "pending_user_approval",
            "kind": "recategorize",
            "itemCount": count,
            "note": "Proposal saved as pending. Tell the user to review and click Apply on the card; never claim it is already applied.",
        }),
        ui_card: Some(UiCard::Proposal {
            proposal: Box::new(proposal.clone()),
        }),
        summary: format!("Created pending recategorization proposal ({count} transactions)"),
        created_proposal: Some(proposal),
    })
}

pub(super) async fn tool_propose_allocation(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let Some(month) = args.get("month").and_then(Value::as_str) else {
        return Err(AiError::Config(
            "propose_budget_allocation requires month".into(),
        ));
    };
    crate::ledger::validate_ym(month)?;
    let reserve = args
        .get("reserveMinor")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);

    let (pool_minor, current) = current_pool_for_month(ctx.pool, ctx.budget_id, month).await?;
    let eligible_ids: Vec<String> = current
        .categories
        .iter()
        .map(|c| c.category_id.clone())
        .collect();
    let eligible_set: HashSet<String> = eligible_ids.iter().cloned().collect();

    let mut weights: BTreeMap<String, i64> = current
        .categories
        .iter()
        .map(|c| (c.category_id.clone(), c.budgeted_minor.max(0)))
        .collect();
    if let Some(arr) = args.get("allocations").and_then(Value::as_array) {
        for it in arr {
            if let (Some(cid), Some(amt)) = (
                it.get("categoryId").and_then(Value::as_str),
                it.get("budgetedMinor").and_then(Value::as_i64),
            ) {
                if eligible_set.contains(cid) {
                    weights.insert(cid.to_string(), amt.max(0));
                }
            }
        }
    }

    let stats = build_budget_history_stats(ctx.pool, ctx.budget_id, month, None).await?;
    let fitted = fit_budget_plan_to_pool(pool_minor, reserve, &eligible_ids, &weights);
    let proposed_map: BTreeMap<String, i64> = fitted.into_iter().collect();
    let reasons: BTreeMap<String, String> = BTreeMap::new();
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Budget allocation plan for {month}"));
    let rationale = args
        .get("rationale")
        .and_then(Value::as_str)
        .unwrap_or("Proposed allocation fitted to the budgetable pool");

    let preview = build_preview_from_allocations(
        "pending",
        &stats,
        &title,
        rationale,
        "chat",
        reserve,
        &proposed_map,
        &reasons,
        0,
    );
    // Patch proposal_id after creation so persisted preview has the real proposal id.
    let proposal = create_proposal_inner(
        ctx.pool,
        ctx.budget_id,
        "allocation",
        &title,
        rationale,
        &build_budget_plan_payload(&preview),
        &json!({ "placeholder": true }),
        "ai_proposal",
    )
    .await?;
    let mut preview_fixed = preview;
    preview_fixed.proposal_id = proposal.id.clone();
    let diff_json = serde_json::to_value(&preview_fixed).unwrap_or_else(|_| json!({}));
    sqlx::query("UPDATE ai_proposals SET preview_diff_json = ?2 WHERE id = ?1")
        .bind(&proposal.id)
        .bind(diff_json.to_string())
        .execute(ctx.pool)
        .await?;
    let proposal = get_ai_proposal_inner(ctx.pool, &proposal.id).await?;

    Ok(ToolOutput {
        model_payload: json!({
            "proposalId": proposal.id,
            "status": "pending_user_approval",
            "kind": "allocation",
            "month": month,
            "proposedTotal": ctx.amount_str(preview_fixed.proposed_total),
            "pool": ctx.amount_str(pool_minor),
            "resultingRta": ctx.amount_str(preview_fixed.resulting_rta_minor),
            "note": "Proposal saved as pending. Tell the user to review and click Apply on the card; never claim it is already applied.",
        }),
        ui_card: Some(UiCard::Proposal {
            proposal: Box::new(proposal.clone()),
        }),
        summary: format!("Created pending budget allocation proposal for {month}"),
        created_proposal: Some(proposal),
    })
}
