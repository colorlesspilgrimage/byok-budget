use serde::Serialize;
use sqlx::SqlitePool;

use crate::ledger::{last_day_of_month, shift_month, validate_ym, LedgerError};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CashFlowMonthPoint {
    pub month: String,
    /// Income-category inflows on on-budget cash accounts (`CashIn` from income categories, positive part).
    pub income_minor: i64,
    /// Net expense-category activity on on-budget cash accounts, expressed as a positive spending figure
    /// (`-Σ cash expense attributions`; negative net refunds surface as negative spending).
    pub spending_minor: i64,
    /// `income_minor - spending_minor` (net cash flow into budget envelopes excluding on-budget transfers).
    pub net_minor: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CategorySpendingRow {
    pub category_id: String,
    pub category_name: String,
    pub group_name: String,
    /// Net expense spend (`-activity_minor`), may be negative when refunds exceed gross spend.
    pub spent_minor: i64,
    pub activity_minor: i64,
    pub budgeted_minor: i64,
}

/// Deterministic cash-flow summary from real transaction rows via SQL for the last `months` months
/// ending at `end_month` (inclusive). Credit-card payments and on-budget transfers have NULL category
/// and are excluded; off-budget categorized cash legs count in their expense/income categories.
pub async fn get_cash_flow_report(
    pool: &SqlitePool,
    budget_id: &str,
    end_month: &str,
    months: u32,
) -> Result<Vec<CashFlowMonthPoint>, LedgerError> {
    validate_ym(end_month)?;
    let count = months.clamp(1, 60);
    let start_ym = shift_month(end_month, -(count as i32) + 1);

    let income_rows: Vec<(String, i64)> = sqlx::query_as(
        r#"
        SELECT ym, SUM(amount) FROM (
            SELECT substr(t.posted_date, 1, 7) AS ym, t.amount_minor AS amount
            FROM transactions t
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            JOIN categories c ON c.id = t.category_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND a.type IN ('checking', 'savings', 'cash', 'other_asset')
              AND c.is_income = 1 AND c.is_credit_card_payment = 0
              AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.is_opening_balance = 0
              AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id)
              AND t.posted_date >= (?2 || '-01') AND t.posted_date < date(?3 || '-01', '+1 month')
            UNION ALL
            SELECT substr(t.posted_date, 1, 7) AS ym, s.amount_minor AS amount
            FROM transaction_splits s
            JOIN transactions t ON t.id = s.transaction_id
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            JOIN categories c ON c.id = s.category_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND a.type IN ('checking', 'savings', 'cash', 'other_asset')
              AND c.is_income = 1 AND c.is_credit_card_payment = 0
              AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.is_opening_balance = 0
              AND t.posted_date >= (?2 || '-01') AND t.posted_date < date(?3 || '-01', '+1 month')
        ) GROUP BY ym
        "#,
    )
    .bind(budget_id)
    .bind(&start_ym)
    .bind(end_month)
    .fetch_all(pool)
    .await?;

    let expense_rows: Vec<(String, i64)> = sqlx::query_as(
        r#"
        SELECT ym, SUM(amount) FROM (
            SELECT substr(t.posted_date, 1, 7) AS ym, t.amount_minor AS amount
            FROM transactions t
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            JOIN categories c ON c.id = t.category_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND a.type IN ('checking', 'savings', 'cash', 'other_asset')
              AND c.is_income = 0 AND c.is_credit_card_payment = 0
              AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.is_opening_balance = 0
              AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id)
              AND t.posted_date >= (?2 || '-01') AND t.posted_date < date(?3 || '-01', '+1 month')
            UNION ALL
            SELECT substr(t.posted_date, 1, 7) AS ym, s.amount_minor AS amount
            FROM transaction_splits s
            JOIN transactions t ON t.id = s.transaction_id
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            JOIN categories c ON c.id = s.category_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND a.type IN ('checking', 'savings', 'cash', 'other_asset')
              AND c.is_income = 0 AND c.is_credit_card_payment = 0
              AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.is_opening_balance = 0
              AND t.posted_date >= (?2 || '-01') AND t.posted_date < date(?3 || '-01', '+1 month')
        ) GROUP BY ym
        "#,
    )
    .bind(budget_id)
    .bind(&start_ym)
    .bind(end_month)
    .fetch_all(pool)
    .await?;

    let im: std::collections::HashMap<String, i64> = income_rows.into_iter().collect();
    let em: std::collections::HashMap<String, i64> = expense_rows.into_iter().collect();
    let mut out = Vec::new();
    for i in 0..count {
        let ym = shift_month(&start_ym, i as i32);
        let income = im.get(&ym).copied().unwrap_or(0);
        let spending = -em.get(&ym).copied().unwrap_or(0);
        out.push(CashFlowMonthPoint {
            month: ym,
            income_minor: income,
            spending_minor: spending,
            net_minor: income - spending,
        });
    }
    Ok(out)
}

pub async fn get_spending_by_category(
    pool: &SqlitePool,
    budget_id: &str,
    month: &str,
) -> Result<Vec<CategorySpendingRow>, LedgerError> {
    validate_ym(month)?;
    let first = format!("{month}-01");
    let last = last_day_of_month(month);
    let rows: Vec<(String, String, String, i64, i64)> = sqlx::query_as(
        r#"
        SELECT c.id, c.name, g.name, COALESCE(act.total, 0), COALESCE(bud.amount, 0)
        FROM categories c
        JOIN category_groups g ON g.id = c.group_id
        LEFT JOIN (
            SELECT category_id, SUM(amount_minor) AS total FROM (
                SELECT t.category_id AS category_id, t.amount_minor AS amount_minor
                FROM transactions t JOIN accounts a ON a.id = t.account_id
                WHERE t.budget_id = ?1 AND a.include_in_budget = 1
                  AND t.posted_date >= ?2 AND t.posted_date <= ?3
                  AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.is_opening_balance = 0
                  AND t.category_id IS NOT NULL
                  AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id)
                UNION ALL
                SELECT s.category_id, s.amount_minor
                FROM transaction_splits s
                JOIN transactions t ON t.id = s.transaction_id
                JOIN accounts a ON a.id = t.account_id
                WHERE t.budget_id = ?1 AND a.include_in_budget = 1
                  AND t.posted_date >= ?2 AND t.posted_date <= ?3
                  AND t.source_deleted_at IS NULL AND t.pending = 0 AND t.is_opening_balance = 0
                  AND s.category_id IS NOT NULL
            ) GROUP BY category_id
        ) act ON act.category_id = c.id
        LEFT JOIN (
            SELECT ba.category_id, SUM(ba.budgeted_minor) AS amount
            FROM budget_allocations ba JOIN budget_months bm ON bm.id = ba.budget_month_id
            WHERE bm.budget_id = ?1 AND bm.month = ?4
            GROUP BY ba.category_id
        ) bud ON bud.category_id = c.id
        WHERE c.budget_id = ?1 AND c.is_income = 0 AND c.is_credit_card_payment = 0
        ORDER BY g.sort_order ASC, c.sort_order ASC, c.name ASC
        "#,
    )
    .bind(budget_id)
    .bind(&first)
    .bind(&last)
    .bind(format!("{month}-01"))
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(
            |(category_id, category_name, group_name, act, bud)| CategorySpendingRow {
                category_id,
                category_name,
                group_name,
                spent_minor: -act,
                activity_minor: act,
                budgeted_minor: bud,
            },
        )
        .collect())
}
