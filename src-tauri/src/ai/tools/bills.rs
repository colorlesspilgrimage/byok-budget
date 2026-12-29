//! Upcoming recurring bills and budget change simulation tool handlers.

use serde_json::{json, Value};

use crate::ai::privacy::{merchant_pseudonym, strip_sensitive_text};
use crate::ai::recurring::detect_recurring_bills;
use crate::ai::AiError;
use crate::budget::engine::get_budget_month;

use super::cards::{BillCardItem, SimDeltaItem, SimulationCardData, UpcomingBillsCardData};
use super::{resolve_month, ToolContext, ToolOutput, UiCard};

pub(super) async fn tool_upcoming_bills(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let days_ahead = args
        .get("daysAhead")
        .and_then(Value::as_i64)
        .unwrap_or(30)
        .clamp(1, 365);
    let bills = detect_recurring_bills(
        ctx.pool,
        ctx.budget_id,
        days_ahead as u32,
        &ctx.excluded_accounts,
    )
    .await?;
    let model_bills: Vec<Value> = bills
        .iter()
        .map(|b| {
            json!({
                "merchant": if ctx.scope.include_real_merchants { strip_sensitive_text(&b.payee) } else { merchant_pseudonym("", &b.payee) },
                "typicalAmount": ctx.amount_str(b.typical_amount_minor),
                "cadence": b.cadence,
                "lastSeenDate": b.last_seen_date,
                "expectedNextDate": b.expected_next_date,
                "occurrences": b.occurrences,
            })
        })
        .collect();
    let ui_bills: Vec<BillCardItem> = bills
        .iter()
        .map(|b| BillCardItem {
            payee: b.payee.clone(),
            typical_amount_minor: b.typical_amount_minor,
            cadence: b.cadence.clone(),
            last_seen_date: b.last_seen_date.clone(),
            expected_next_date: b.expected_next_date.clone(),
            occurrences: b.occurrences,
        })
        .collect();
    let summary = format!(
        "{} upcoming recurring bills in next {days_ahead} days",
        ui_bills.len()
    );
    Ok(ToolOutput {
        model_payload: json!({ "daysAhead": days_ahead, "bills": model_bills }),
        ui_card: Some(UiCard::UpcomingBills {
            data: UpcomingBillsCardData {
                days_ahead,
                bills: ui_bills,
            },
        }),
        summary,
        created_proposal: None,
    })
}

pub(super) async fn tool_simulate(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let month = resolve_month(ctx.pool, ctx.budget_id, args.get("month")).await?;
    let s = get_budget_month(ctx.pool, ctx.budget_id, &month).await?;
    let mut deltas: Vec<SimDeltaItem> = Vec::new();
    let mut sum_delta: i64 = 0;
    let mut sum_new: i64 = 0;
    if let Some(arr) = args.get("changes").and_then(Value::as_array) {
        for ch in arr.iter().take(200) {
            let Some(cid) = ch.get("categoryId").and_then(Value::as_str) else {
                continue;
            };
            let delta = ch.get("deltaMinor").and_then(Value::as_i64).unwrap_or(0);
            let Some(cat) = s.categories.iter().find(|c| c.category_id == cid) else {
                continue;
            };
            sum_delta = sum_delta.saturating_add(delta);
            let proposed = (cat.budgeted_minor + delta).max(0);
            sum_new = sum_new.saturating_add(proposed);
            deltas.push(SimDeltaItem {
                category_id: cid.to_string(),
                category_name: cat.name.clone(),
                current_budgeted_minor: cat.budgeted_minor,
                proposed_budgeted_minor: proposed,
                delta_minor: proposed - cat.budgeted_minor,
            });
        }
    }
    let resulting_rta = s.rta_minor - sum_delta;
    let data = SimulationCardData {
        month: month.clone(),
        current_rta_minor: s.rta_minor,
        resulting_rta_minor: resulting_rta,
        current_budgeted_total_minor: s.budgeted_total_minor,
        resulting_budgeted_total_minor: sum_new,
        deltas: deltas.clone(),
    };
    let model_deltas: Vec<Value> = deltas
        .iter()
        .map(|d| {
            json!({
                "categoryId": d.category_id,
                "categoryName": d.category_name,
                "currentBudgeted": ctx.amount_str(d.current_budgeted_minor),
                "proposedBudgeted": ctx.amount_str(d.proposed_budgeted_minor),
                "delta": ctx.amount_str(d.delta_minor),
            })
        })
        .collect();
    let model_payload = json!({
        "month": month,
        "currentReadyToAssign": ctx.amount_str(s.rta_minor),
        "resultingReadyToAssign": ctx.amount_str(resulting_rta),
        "persistedToDatabase": false,
        "changes": model_deltas,
    });
    Ok(ToolOutput {
        summary: format!(
            "Simulated: RTA {} -> {}",
            ctx.amount_str(s.rta_minor),
            ctx.amount_str(resulting_rta)
        ),
        model_payload,
        ui_card: Some(UiCard::Simulation { data }),
        created_proposal: None,
    })
}
