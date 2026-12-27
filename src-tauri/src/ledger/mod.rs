pub mod accounts;
pub mod categories;
pub mod goals;
pub mod models;
pub mod payees;
pub mod reconcile;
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
