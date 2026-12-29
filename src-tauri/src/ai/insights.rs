//! Deterministic local proactive insights for the single-page feed and agent panel.
//!
//! Computed entirely from local SQLite state with zero LLM calls, so the agent surface always has
//! fresh, concrete financial signals without spending user API credits on page renders.

use std::collections::HashSet;

use serde::Serialize;
use sqlx::{FromRow, SqlitePool};

use crate::ai::recurring::detect_recurring_bills;
use crate::budget::engine::get_budget_month;
use crate::commands::core::CommandError;
use crate::ledger::goals::compute_goal_views;
use crate::ledger::{now_iso, validate_ym};
use crate::state::AppState;

use super::AiError;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProactiveInsight {
    pub id: String,
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub body: String,
    pub metric_label: Option<String>,
    pub action_kind: String,
    pub prompt: Option<String>,
}

#[derive(Debug, FromRow)]
struct CatSpendRow {
    category_name: String,
    cur_spend: i64,
    prev_total: i64,
}

fn dollars(minor: i64) -> String {
    format!("${:.2}", minor as f64 / 100.0)
}

fn shift_month_minus3(ym: &str) -> String {
    let (y, m): (i32, i32) = (
        ym[0..4].parse().unwrap_or(2026),
        ym[5..7].parse().unwrap_or(1),
    );
    let total = y * 12 + (m - 1) - 3;
    format!(
        "{:04}-{:02}",
        total.div_euclid(12),
        total.rem_euclid(12) + 1
    )
}

pub async fn compute_proactive_insights(
    pool: &SqlitePool,
    budget_id: &str,
    month: Option<&str>,
) -> Result<Vec<ProactiveInsight>, AiError> {
    let month_str = match month {
        Some(m) if !m.trim().is_empty() => {
            validate_ym(m.trim()).map_err(|e| AiError::Config(e.to_string()))?;
            m.trim().to_string()
        }
        _ => now_iso()[0..7].to_string(),
    };
    let today = now_iso()[0..10].to_string();
    let seven_days_later = {
        let base = chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d")
            .unwrap_or_else(|_| chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        (base + chrono::Duration::days(7))
            .format("%Y-%m-%d")
            .to_string()
    };

    let mut out: Vec<ProactiveInsight> = Vec::new();

    // 1. Uncategorized / AI-review backlog (same eligibility filters as AI categorize candidates).
    let uncat_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions t JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         WHERE t.budget_id = ?1 AND t.source_deleted_at IS NULL AND t.pending = 0 \
         AND t.transfer_pair_id IS NULL AND t.is_opening_balance = 0 \
         AND a.is_closed = 0 AND a.include_in_budget = 1 \
         AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id) \
         AND (t.category_id IS NULL OR c.name = 'Uncategorized')",
    )
    .bind(budget_id)
    .fetch_one(pool)
    .await?;

    if uncat_count > 0 {
        out.push(ProactiveInsight {
            id: "uncategorized-backlog".into(),
            kind: "review".into(),
            severity: "warning".into(),
            title: format!("{uncat_count} transaction{} need categorizing", if uncat_count == 1 { "" } else { "s" }),
            body: "I can draft AI category suggestions for your review — nothing is applied without your approval.".into(),
            metric_label: Some(format!("{uncat_count} uncategorized")),
            action_kind: "categorize".into(),
            prompt: None,
        });
    }

    // 2. Budget month health: overspent envelopes or unallocated Ready to Assign.
    if let Ok(summary) = get_budget_month(pool, budget_id, &month_str).await {
        let overspent: Vec<_> = summary
            .categories
            .iter()
            .filter(|c| c.available_minor < 0 && !c.is_archived)
            .collect();
        if !overspent.is_empty() {
            let deficit: i64 = overspent.iter().map(|c| -c.available_minor).sum();
            out.push(ProactiveInsight {
                id: "overspent-envelopes".into(),
                kind: "budget".into(),
                severity: "warning".into(),
                title: format!("{} envelope{} overspent", overspent.len(), if overspent.len() == 1 { "" } else { "s" }),
                body: format!(
                    "{} ({}) are over budget this month. Ask me to rebalance from less-used envelopes.",
                    overspent
                        .iter()
                        .take(3)
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    dollars(deficit)
                ),
                metric_label: Some(format!("-{}", dollars(deficit))),
                action_kind: "ask".into(),
                prompt: Some(
                    "Which envelopes are overspent this month and how should I cover them? Draft a budget allocation proposal."
                        .into(),
                ),
            });
        } else if summary.rta_minor >= 5_000 {
            out.push(ProactiveInsight {
                id: "unallocated-rta".into(),
                kind: "budget".into(),
                severity: "info".into(),
                title: format!("{} Ready to Assign", dollars(summary.rta_minor)),
                body: "Unassigned cash could be working harder toward your savings goals or upcoming bills.".into(),
                metric_label: Some("Unallocated".into()),
                action_kind: "ask".into(),
                prompt: Some(
                    "How should I allocate my remaining Ready to Assign cash across envelopes and goals? Draft a proposal."
                        .into(),
                ),
            });
        }
    }

    // 3. Savings goals progress and pace.
    if let Ok(goals) = compute_goal_views(pool, budget_id, false, Some(&month_str)).await {
        for g in goals.iter().take(2) {
            if g.percent_complete >= 100 {
                out.push(ProactiveInsight {
                    id: format!("goal-{}", g.id),
                    kind: "goal".into(),
                    severity: "positive".into(),
                    title: format!("Goal reached: {}", g.name),
                    body: format!(
                        "You've funded {} of {} ({:.0}%).",
                        dollars(g.funded_minor),
                        dollars(g.target_minor),
                        g.percent_complete
                    ),
                    metric_label: Some(format!("{}%", g.percent_complete)),
                    action_kind: "ask".into(),
                    prompt: Some(format!(
                        "My {} savings goal is fully funded. Should I keep funding it, adjust the target, or reassign its envelope?",
                        g.name
                    )),
                });
            } else {
                let pace_note = match (&g.monthly_needed_minor, &g.target_date) {
                    (Some(needed), Some(date)) => {
                        format!(
                            "About {}/month needed to hit your {date} target.",
                            dollars(*needed)
                        )
                    }
                    _ => format!("{} still to go.", dollars(g.remaining_minor)),
                };
                out.push(ProactiveInsight {
                    id: format!("goal-{}", g.id),
                    kind: "goal".into(),
                    severity: if g.overdue { "warning" } else { "info" }.into(),
                    title: format!("{} goal: {}%", g.name, g.percent_complete),
                    body: format!(
                        "{} funded of {}. {}",
                        dollars(g.funded_minor),
                        dollars(g.target_minor),
                        pace_note
                    ),
                    metric_label: Some(format!("{}%", g.percent_complete)),
                    action_kind: "ask".into(),
                    prompt: Some(format!(
                        "How is my {} goal tracking, and how should I adjust this month's allocation to stay on pace?",
                        g.name
                    )),
                });
            }
        }
    }

    // 4. Upcoming bills due within 7 days.
    if let Ok(bills) = detect_recurring_bills(pool, budget_id, 7, &HashSet::new()).await {
        let due: Vec<_> = bills
            .iter()
            .filter(|b| b.expected_next_date >= today && b.expected_next_date <= seven_days_later)
            .collect();
        if !due.is_empty() {
            let total: i64 = due.iter().map(|b| b.typical_amount_minor.abs()).sum();
            out.push(ProactiveInsight {
                id: "bills-next-7d".into(),
                kind: "bills".into(),
                severity: "info".into(),
                title: format!("{} recurring bill{} due this week", due.len(), if due.len() == 1 { "" } else { "s" }),
                body: due
                    .iter()
                    .take(3)
                    .map(|b| format!("{} ({})", b.payee, dollars(b.typical_amount_minor.abs())))
                    .collect::<Vec<_>>()
                    .join(", "),
                metric_label: Some(format!("{} due", dollars(total))),
                action_kind: "ask".into(),
                prompt: Some(
                    "Which bills are coming up in the next 14 days and is my budget set aside enough to cover them?"
                        .into(),
                ),
            });
        }
    }

    // 5. Spending trend vs trailing 3-month average.
    let start_ym = shift_month_minus3(&month_str);
    let spikes = sqlx::query_as::<_, CatSpendRow>(
        "SELECT c.name AS category_name, \
         COALESCE(SUM(CASE WHEN substr(t.posted_date,1,7) = ?2 THEN -t.amount_minor ELSE 0 END), 0) AS cur_spend, \
         COALESCE(SUM(CASE WHEN substr(t.posted_date,1,7) != ?2 THEN -t.amount_minor ELSE 0 END), 0) AS prev_total \
         FROM categories c \
         JOIN transactions t ON t.category_id = c.id AND t.budget_id = c.budget_id \
         WHERE c.budget_id = ?1 AND c.is_income = 0 AND t.amount_minor < 0 \
         AND t.source_deleted_at IS NULL AND t.transfer_pair_id IS NULL AND t.is_opening_balance = 0 \
         AND substr(t.posted_date,1,7) >= ?3 AND substr(t.posted_date,1,7) <= ?2 \
         GROUP BY c.id, c.name",
    )
    .bind(budget_id)
    .bind(&month_str)
    .bind(&start_ym)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    let mut best_spike: Option<(String, i64, i64)> = None;
    for r in spikes {
        let prev_avg = r.prev_total / 3;
        if prev_avg >= 10_000
            && r.cur_spend - prev_avg >= 5_000
            && r.cur_spend * 100 >= prev_avg * 125
        {
            let gain = r.cur_spend - prev_avg;
            if best_spike
                .as_ref()
                .map(|(_, _, b)| gain > *b)
                .unwrap_or(true)
            {
                best_spike = Some((r.category_name, r.cur_spend, gain));
            }
        }
    }
    if let Some((name, cur, gain)) = best_spike {
        out.push(ProactiveInsight {
            id: "spending-spike".into(),
            kind: "spending".into(),
            severity: "warning".into(),
            title: format!("{name} spending is running hot"),
            body: format!(
                "{} so far this month — {} above your recent 3-month monthly average.",
                dollars(cur),
                dollars(gain)
            ),
            metric_label: Some(format!("+{}", dollars(gain))),
            action_kind: "ask".into(),
            prompt: Some(format!(
                "Why is my {name} spending higher than usual this month? Show the biggest merchants and any trends."
            )),
        });
    }

    if out.is_empty() {
        out.push(ProactiveInsight {
            id: "welcome-snapshot".into(),
            kind: "briefing".into(),
            severity: "info".into(),
            title: "Your AI-managed budget is ready".into(),
            body: "Ask about cash flow, goals, or spending — or have me draft allocation and category updates for your approval.".into(),
            metric_label: None,
            action_kind: "ask".into(),
            prompt: Some("Give me a concise snapshot of my financial health this month, including goals and upcoming bills.".into()),
        });
    }

    // Prioritize warnings, then positive/info; keep panel compact.
    out.sort_by_key(|i| match i.severity.as_str() {
        "warning" => 0,
        "positive" => 1,
        _ => 2,
    });
    out.truncate(5);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Command helper
// ---------------------------------------------------------------------------

pub async fn ai_proactive_insights_inner(
    state: &AppState,
    budget_id: &str,
    month: Option<&str>,
) -> Result<Vec<ProactiveInsight>, CommandError> {
    Ok(compute_proactive_insights(state.db.pool(), budget_id, month).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_shift_handles_year_boundaries() {
        assert_eq!(shift_month_minus3("2026-02"), "2025-11");
        assert_eq!(shift_month_minus3("2026-01"), "2025-10");
        assert_eq!(shift_month_minus3("2026-06"), "2026-03");
    }
}
