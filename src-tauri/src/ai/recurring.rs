//! Deterministic recurring bill/subscription detector over local ledger history.
//! Pure Rust heuristic over parameterized SQL reads; also intended for reuse by M5 recurring items.

use std::collections::{BTreeMap, HashSet};

use chrono::{Duration as ChronoDuration, NaiveDate, Utc};
use serde::Serialize;
use sqlx::SqlitePool;

use crate::ledger::payees::normalize_payee;

use super::AiError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurringBill {
    pub payee: String,
    pub typical_amount_minor: i64,
    pub median_amount_minor: i64,
    pub cadence: String,
    pub last_seen_date: String,
    pub expected_next_date: String,
    pub occurrences: i64,
}

struct PayeeSample {
    payee_latest: String,
    by_date: BTreeMap<NaiveDate, i64>,
}

pub async fn detect_recurring_bills(
    pool: &SqlitePool,
    budget_id: &str,
    days_ahead: u32,
    excluded_accounts: &HashSet<String>,
) -> Result<Vec<RecurringBill>, AiError> {
    let max_posted: Option<String> = sqlx::query_scalar(
        "SELECT MAX(posted_date) FROM transactions WHERE budget_id = ?1 AND source_deleted_at IS NULL AND pending = 0 AND is_opening_balance = 0",
    )
    .bind(budget_id)
    .fetch_one(pool)
    .await?;
    let today = Utc::now().date_naive();
    let anchor: NaiveDate = match max_posted {
        Some(mp) => NaiveDate::parse_from_str(&mp[..10.min(mp.len())], "%Y-%m-%d")
            .map(|d| if d > today { today } else { d })
            .unwrap_or(today),
        None => today,
    };
    let window_start = (anchor - ChronoDuration::days(150))
        .format("%Y-%m-%d")
        .to_string();
    let anchor_s = anchor.format("%Y-%m-%d").to_string();

    let rows: Vec<(String, String, i64, String, String)> = sqlx::query_as(
        r#"
        SELECT t.raw_payee, COALESCE(t.normalized_payee, ''), -t.amount_minor AS amt, t.posted_date, t.account_id
        FROM transactions t
        LEFT JOIN categories c ON c.id = t.category_id
        WHERE t.budget_id = ?1
          AND t.source_deleted_at IS NULL AND t.pending = 0
          AND t.is_opening_balance = 0 AND t.transfer_pair_id IS NULL
          AND t.amount_minor < 0
          AND COALESCE(c.is_income, 0) = 0
          AND t.posted_date >= ?2 AND t.posted_date <= ?3
        ORDER BY t.posted_date ASC, t.rowid ASC
        "#,
    )
    .bind(budget_id)
    .bind(&window_start)
    .bind(&anchor_s)
    .fetch_all(pool)
    .await?;

    let mut groups: BTreeMap<String, PayeeSample> = BTreeMap::new();
    for (raw_payee, norm, amt, posted_date, account_id) in rows {
        if excluded_accounts.contains(&account_id) {
            continue;
        }
        let key = if norm.trim().is_empty() {
            normalize_payee(&raw_payee)
        } else {
            norm
        };
        if key.is_empty() {
            continue;
        }
        let Ok(date) = NaiveDate::parse_from_str(&posted_date[..10], "%Y-%m-%d") else {
            continue;
        };
        let entry = groups.entry(key).or_insert_with(|| PayeeSample {
            payee_latest: raw_payee.clone(),
            by_date: BTreeMap::new(),
        });
        entry.payee_latest = raw_payee;
        *entry.by_date.entry(date).or_insert(0) += amt;
    }

    let days_ahead_i = i64::from(days_ahead.min(365));
    let mut bills: Vec<RecurringBill> = Vec::new();
    for sample in groups.into_values() {
        if sample.by_date.len() < 3 {
            continue;
        }
        let dates: Vec<NaiveDate> = sample.by_date.keys().copied().collect();
        let amounts: Vec<i64> = sample.by_date.values().copied().collect();
        let intervals: Vec<f64> = dates
            .windows(2)
            .map(|w| (w[1] - w[0]).num_days() as f64)
            .collect();
        let mut sorted_intervals = intervals.clone();
        sorted_intervals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med_interval = median_f64(&sorted_intervals);

        let cadence = if (6.0..=10.0).contains(&med_interval) {
            "weekly"
        } else if (26.0..=35.0).contains(&med_interval) {
            "monthly"
        } else {
            continue;
        };

        let mean_amt = amounts.iter().sum::<i64>() as f64 / amounts.len() as f64;
        if mean_amt <= 0.0 {
            continue;
        }
        let all_equal = amounts.iter().all(|a| *a == amounts[0]);
        let var = amounts
            .iter()
            .map(|a| {
                let d = *a as f64 - mean_amt;
                d * d
            })
            .sum::<f64>()
            / amounts.len() as f64;
        let cv = var.sqrt() / mean_amt;
        if !(all_equal || cv < 0.20) {
            continue;
        }

        let mut sorted_amounts = amounts.clone();
        sorted_amounts.sort_unstable();
        let median_amt = {
            let m = sorted_amounts.len();
            if m % 2 == 1 {
                sorted_amounts[m / 2]
            } else {
                (sorted_amounts[m / 2 - 1] + sorted_amounts[m / 2]) / 2
            }
        };

        let last_date = *dates.last().unwrap();
        let next_expected = last_date + ChronoDuration::days(med_interval.round() as i64);
        let delta_days = (next_expected - anchor).num_days();
        if !(0..=days_ahead_i).contains(&delta_days) {
            continue;
        }

        bills.push(RecurringBill {
            payee: sample.payee_latest,
            typical_amount_minor: median_amt,
            median_amount_minor: median_amt,
            cadence: cadence.to_string(),
            last_seen_date: last_date.format("%Y-%m-%d").to_string(),
            expected_next_date: next_expected.format("%Y-%m-%d").to_string(),
            occurrences: dates.len() as i64,
        });
    }

    bills.sort_by(|a, b| {
        a.expected_next_date
            .cmp(&b.expected_next_date)
            .then_with(|| a.payee.cmp(&b.payee))
    });
    bills.truncate(50);
    Ok(bills)
}

fn median_f64(sorted: &[f64]) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let m = sorted.len();
    if m % 2 == 1 {
        sorted[m / 2]
    } else {
        (sorted[m / 2 - 1] + sorted[m / 2]) / 2.0
    }
}
