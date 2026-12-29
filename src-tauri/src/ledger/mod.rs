pub mod accounts;
pub mod categories;
pub mod goals;
pub mod models;
pub mod payees;
pub mod reconcile;
pub mod service;
pub mod transactions;

pub use models::*;

use chrono::{Datelike, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LedgerError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("{0}")]
    Validation(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("reconciled transactions are locked; unreconcile first: {0}")]
    ReconciledLocked(String),
    #[error("undo conflict: {0}")]
    UndoConflict(String),
}

impl LedgerError {
    pub fn validation(msg: impl Into<String>) -> Self {
        Self::Validation(msg.into())
    }
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

pub fn now_iso_millis_z() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn format_minor(amount_minor: i64) -> String {
    let neg = amount_minor < 0;
    let abs = amount_minor.unsigned_abs();
    format!(
        "{}{}.{:02}",
        if neg { "-" } else { "" },
        abs / 100,
        abs % 100
    )
}

pub fn decimal_cents_rounded(d: Decimal) -> Option<i64> {
    (d * Decimal::from(100))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .to_i64()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn validate_ym(month: &str) -> Result<(), LedgerError> {
    let bytes = month.as_bytes();
    if bytes.len() != 7
        || bytes[4] != b'-'
        || !bytes[..4].iter().all(|b| b.is_ascii_digit())
        || !bytes[5..].iter().all(|b| b.is_ascii_digit())
    {
        return Err(LedgerError::validation(format!(
            "month must be in YYYY-MM format, got '{month}'"
        )));
    }
    let m: u32 = month[5..7]
        .parse()
        .map_err(|_| LedgerError::validation("invalid month number"))?;
    if !(1..=12).contains(&m) {
        return Err(LedgerError::validation(format!("invalid month number {m}")));
    }
    Ok(())
}

pub fn validate_iso_date(date: &str) -> Result<NaiveDate, LedgerError> {
    let parsed = NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| {
        LedgerError::validation(format!("invalid ISO date '{date}', expected YYYY-MM-DD"))
    })?;
    if date.len() != 10 {
        return Err(LedgerError::validation(format!(
            "invalid ISO date '{date}', expected YYYY-MM-DD"
        )));
    }
    Ok(parsed)
}

pub fn first_day_of_month(ym: &str) -> String {
    format!("{ym}-01")
}

pub fn ym_from_date(date: &str) -> String {
    date[..7].to_string()
}

pub fn last_day_of_month(ym: &str) -> String {
    let year: i32 = ym[..4].parse().unwrap_or(2027);
    let month: u32 = ym[5..7].parse().unwrap_or(1);
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let next_first = NaiveDate::from_ymd_opt(ny, nm, 1)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
    let last = next_first - chrono::Duration::days(1);
    format!("{:04}-{:02}-{:02}", last.year(), last.month(), last.day())
}

pub fn shift_month(ym: &str, delta_months: i32) -> String {
    let year: i32 = ym[..4].parse().unwrap_or(2027);
    let month: i32 = ym[5..7].parse().unwrap_or(1);
    let total = year * 12 + (month - 1) + delta_months;
    let y = total.div_euclid(12);
    let m = total.rem_euclid(12) + 1;
    format!("{y:04}-{m:02}")
}

pub fn months_between_inclusive(start_ym: &str, end_ym: &str) -> Vec<String> {
    let mut out = Vec::new();
    if start_ym > end_ym {
        return out;
    }
    let mut cur = start_ym.to_string();
    while cur.as_str() <= end_ym {
        out.push(cur.clone());
        cur = shift_month(&cur, 1);
        if out.len() > 2400 {
            break;
        }
    }
    out
}

/// Plaid -> internal sign & rounding boundary (ACCOUNTING.md §1.3):
/// `internal_amount_minor = -(plaid_decimal * 100).round_dp(0)` (MidpointAwayFromZero).
pub fn plaid_amount_to_minor(plaid_amount: Decimal) -> i64 {
    let cents = (plaid_amount * Decimal::from(100))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    -(cents.to_i64().unwrap_or(i64::MAX))
}

pub fn is_cash_account_type(t: &str) -> bool {
    matches!(t, "checking" | "savings" | "cash" | "other_asset")
}

/// Net expense spend (`-SUM(amount_minor)`, positive = net outflow after refunds) per category
/// for the `count` completed calendar months immediately before `anchor_month` (`YYYY-MM`).
/// Includes split legs on on-budget accounts; excludes income/CC-payment categories, transfers,
/// pending rows, opening balances, and tombstones. Dates are sargable ISO `YYYY-MM-DD` bounds.
pub async fn trailing_net_spend_by_category(
    pool: &sqlx::SqlitePool,
    budget_id: &str,
    anchor_month: &str,
    count: i64,
) -> Result<std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>, LedgerError>
{
    validate_ym(anchor_month)?;
    let count = count.clamp(1, 24);
    let first_ym = shift_month(anchor_month, -(count as i32));
    let start_date = first_day_of_month(&first_ym);
    let end_date = first_day_of_month(anchor_month);
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        r#"
        SELECT category_id, ym, SUM(-amt) FROM (
            SELECT t.category_id AS category_id, substr(t.posted_date, 1, 7) AS ym, t.amount_minor AS amt
            FROM transactions t
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            JOIN categories c ON c.id = t.category_id AND c.budget_id = t.budget_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND t.source_deleted_at IS NULL AND t.pending = 0
              AND t.is_opening_balance = 0 AND t.transfer_pair_id IS NULL
              AND c.is_income = 0 AND c.is_credit_card_payment = 0
              AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id)
              AND t.posted_date >= ?2 AND t.posted_date < ?3
            UNION ALL
            SELECT s.category_id AS category_id, substr(t.posted_date, 1, 7) AS ym, s.amount_minor AS amt
            FROM transaction_splits s
            JOIN transactions t ON t.id = s.transaction_id
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            JOIN categories c ON c.id = s.category_id AND c.budget_id = t.budget_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND t.source_deleted_at IS NULL AND t.pending = 0
              AND t.is_opening_balance = 0 AND t.transfer_pair_id IS NULL
              AND c.is_income = 0 AND c.is_credit_card_payment = 0
              AND t.posted_date >= ?2 AND t.posted_date < ?3
        ) GROUP BY category_id, ym
        "#,
    )
    .bind(budget_id)
    .bind(start_date)
    .bind(end_date)
    .fetch_all(pool)
    .await?;

    let mut out: std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>> =
        std::collections::BTreeMap::new();
    for (cid, ym, v) in rows {
        out.entry(cid).or_default().insert(ym, v);
    }
    Ok(out)
}
