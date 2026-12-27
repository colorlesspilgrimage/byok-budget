use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::ledger::{
    first_day_of_month, is_cash_account_type, months_between_inclusive, shift_month, validate_ym,
    ym_from_date, LedgerError,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverspendingPolicy {
    #[default]
    #[serde(rename = "subtract-from-next-month-to-budget")]
    SubtractFromNextMonthToBudget,
    #[serde(rename = "rollover-negative")]
    RolloverNegative,
}

impl OverspendingPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SubtractFromNextMonthToBudget => "subtract-from-next-month-to-budget",
            Self::RolloverNegative => "rollover-negative",
        }
    }

    pub fn from_str_opt(s: &str) -> Result<Self, LedgerError> {
        match s {
            "subtract-from-next-month-to-budget" => Ok(Self::SubtractFromNextMonthToBudget),
            "rollover-negative" => Ok(Self::RolloverNegative),
            _ => Err(LedgerError::validation(format!(
                "unknown overspending policy '{s}'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyChange {
    pub month: String,
    pub policy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverspendingPolicyInfo {
    pub overspending_policy: String,
    pub pending_overspending_policy: Option<String>,
    pub pending_overspending_policy_month: Option<String>,
    pub policy_changes: Vec<PolicyChange>,
}

pub fn parse_overspending_policy_info(settings_json: &str) -> OverspendingPolicyInfo {
    let v: serde_json::Value = serde_json::from_str(settings_json).unwrap_or_default();
    let base = v
        .get("overspendingPolicy")
        .and_then(|x| x.as_str())
        .unwrap_or("subtract-from-next-month-to-budget")
        .to_string();
    let mut changes: Vec<PolicyChange> = v
        .get("policyChanges")
        .and_then(|x| serde_json::from_value::<Vec<PolicyChange>>(x.clone()).ok())
        .unwrap_or_default();
    changes.sort_by(|a, b| a.month.cmp(&b.month));
    OverspendingPolicyInfo {
        overspending_policy: base,
        pending_overspending_policy: v
            .get("pendingOverspendingPolicy")
            .and_then(|x| x.as_str())
            .map(str::to_string),
        pending_overspending_policy_month: v
            .get("pendingOverspendingPolicyEffectiveMonth")
            .and_then(|x| x.as_str())
            .map(str::to_string),
        policy_changes: changes,
    }
}

pub fn policy_for_month(settings_json: &str, ym: &str) -> OverspendingPolicy {
    let info = parse_overspending_policy_info(settings_json);
    let mut chosen =
        OverspendingPolicy::from_str_opt(&info.overspending_policy).unwrap_or_default();
    for change in &info.policy_changes {
        if change.month.as_str() <= ym {
            if let Ok(p) = OverspendingPolicy::from_str_opt(&change.policy) {
                chosen = p;
            }
        }
    }
    chosen
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CategoryMonthSummary {
    pub category_id: String,
    pub name: String,
    pub group_id: String,
    pub group_name: String,
    pub is_credit_card_payment: bool,
    pub account_id: Option<String>,
    pub is_archived: bool,
    pub carry_in_minor: i64,
    pub budgeted_minor: i64,
    pub activity_minor: i64,
    pub available_minor: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GroupMonthSummary {
    pub group_id: String,
    pub name: String,
    pub sort_order: i64,
    pub is_archived: bool,
    pub budgeted_minor: i64,
    pub activity_minor: i64,
    pub available_minor: i64,
    pub categories: Vec<CategoryMonthSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BudgetMonthSummary {
    pub month: String,
    pub rta_minor: i64,
    pub held_minor: i64,
    pub cash_in_minor: i64,
    pub income_minor: i64,
    pub budgeted_total_minor: i64,
    pub activity_total_minor: i64,
    pub overspent_total_minor: i64,
    pub available_total_minor: i64,
    pub prior_overspend_deduction_minor: i64,
    pub cash_total_minor: i64,
    pub overspending_policy: String,
    pub master_identity_ok: bool,
    pub uncategorized_activity_minor: i64,
    pub groups: Vec<GroupMonthSummary>,
    pub categories: Vec<CategoryMonthSummary>,
}

#[derive(Debug, Clone, FromRow)]
struct CatMeta {
    id: String,
    group_id: String,
    name: String,
    is_income: i64,
    is_credit_card_payment: i64,
    account_id: Option<String>,
    is_archived: i64,
}

#[derive(Debug, Clone, FromRow)]
struct GroupMeta {
    id: String,
    name: String,
    sort_order: i64,
    is_archived: i64,
}

async fn effective_epoch_start(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    end_month: &str,
) -> Result<String, LedgerError> {
    let (budget_epoch,): (Option<String>,) =
        sqlx::query_as("SELECT epoch_month FROM budgets WHERE id = ?1")
            .bind(budget_id)
            .fetch_one(&mut **tx)
            .await?;
    let earliest_acct: Option<String> = sqlx::query_scalar(
        "SELECT MIN(starting_balance_date) FROM accounts WHERE budget_id = ?1 AND include_in_budget = 1",
    )
    .bind(budget_id)
    .fetch_one(&mut **tx)
    .await?;
    let earliest_txn: Option<String> = sqlx::query_scalar(
        "SELECT MIN(posted_date) FROM transactions WHERE budget_id = ?1 AND source_deleted_at IS NULL AND pending = 0",
    )
    .bind(budget_id)
    .fetch_one(&mut **tx)
    .await?;
    let earliest_bm: Option<String> =
        sqlx::query_scalar("SELECT MIN(month) FROM budget_months WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_one(&mut **tx)
            .await?;

    let mut s: Option<String> = None;
    let mut push_ym = |ym: Option<String>| {
        if let Some(ym) = ym {
            if ym.len() >= 7 {
                let m = ym[..7].to_string();
                if s.as_ref().map(|cur| m < *cur).unwrap_or(true) {
                    s = Some(m);
                }
            }
        }
    };
    push_ym(budget_epoch);
    push_ym(earliest_acct);
    push_ym(earliest_txn);
    push_ym(earliest_bm);
    let epoch = s.unwrap_or_else(|| chrono::Utc::now().format("%Y-%m").to_string());
    Ok(if end_month < epoch.as_str() {
        end_month.to_string()
    } else {
        epoch
    })
}

pub async fn get_budget_month_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    month: &str,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    let series = compute_series_range_tx(tx, budget_id, month, month).await?;
    series
        .get(month)
        .cloned()
        .ok_or_else(|| LedgerError::NotFound(format!("budget month {month}")))
}

pub async fn get_budget_month(
    pool: &SqlitePool,
    budget_id: &str,
    month: &str,
) -> Result<BudgetMonthSummary, LedgerError> {
    validate_ym(month)?;
    let mut tx = pool.begin().await?;
    let s = get_budget_month_tx(&mut tx, budget_id, month).await?;
    tx.commit().await?;
    Ok(s)
}

/// Compute sequential envelope state for all months in `[start_hint..=end_month]`
/// starting at `min(effective_epoch, start_hint, end_month)` so carryover never skips months.
pub async fn compute_series_range_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    start_hint: &str,
    end_month: &str,
) -> Result<BTreeMap<String, BudgetMonthSummary>, LedgerError> {
    validate_ym(start_hint)?;
    validate_ym(end_month)?;
    let epoch = effective_epoch_start(tx, budget_id, end_month).await?;
    let start_ym = epoch.min(start_hint.to_string());

    let (settings_json,): (String,) =
        sqlx::query_as("SELECT settings_json FROM budgets WHERE id = ?1")
            .bind(budget_id)
            .fetch_one(&mut **tx)
            .await?;

    let cats: Vec<CatMeta> = sqlx::query_as(
        "SELECT id, group_id, name, is_income, is_credit_card_payment, account_id, is_archived \
         FROM categories WHERE budget_id = ?1 ORDER BY sort_order ASC, name COLLATE NOCASE ASC, id ASC",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;
    let groups: Vec<GroupMeta> = sqlx::query_as(
        "SELECT id, name, sort_order, is_archived FROM category_groups WHERE budget_id = ?1 ORDER BY sort_order ASC, name ASC",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;

    let non_income_cats: Vec<&CatMeta> = cats.iter().filter(|c| c.is_income == 0).collect();
    let uncategorized_ids: std::collections::HashSet<&str> = cats
        .iter()
        .filter(|c| {
            c.name == crate::ledger::categories::UNCATEGORIZED_NAME
                && c.is_income == 0
                && c.is_credit_card_payment == 0
        })
        .map(|c| c.id.as_str())
        .collect();

    // Batched aggregate 1: attributions by (month, account, category) from splits and unsplit legs.
    let attr_rows = sqlx::query_as::<_, (String, String, String, i64)>(
        r#"
        SELECT ym, account_id, category_id, SUM(total) FROM (
            SELECT substr(t.posted_date, 1, 7) AS ym, t.account_id AS account_id, t.category_id AS category_id, SUM(t.amount_minor) AS total
            FROM transactions t
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND t.source_deleted_at IS NULL AND t.pending = 0
              AND t.category_id IS NOT NULL
              AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id)
              AND substr(t.posted_date, 1, 7) >= ?2 AND substr(t.posted_date, 1, 7) <= ?3
            GROUP BY ym, t.account_id, t.category_id
            UNION ALL
            SELECT substr(t.posted_date, 1, 7) AS ym, t.account_id AS account_id, s.category_id AS category_id, SUM(s.amount_minor) AS total
            FROM transaction_splits s
            JOIN transactions t ON t.id = s.transaction_id
            JOIN accounts a ON a.id = t.account_id AND a.budget_id = t.budget_id
            WHERE t.budget_id = ?1 AND a.include_in_budget = 1
              AND t.source_deleted_at IS NULL AND t.pending = 0
              AND s.category_id IS NOT NULL
              AND substr(t.posted_date, 1, 7) >= ?2 AND substr(t.posted_date, 1, 7) <= ?3
            GROUP BY ym, t.account_id, s.category_id
        ) GROUP BY ym, account_id, category_id
        "#,
    )
    .bind(budget_id)
    .bind(&start_ym)
    .bind(end_month)
    .fetch_all(&mut **tx)
    .await?;

    // CC account ids set for CCSpend per CC.
    let cc_account_ids: std::collections::HashSet<String> = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE budget_id = ?1 AND type = 'credit_card' AND include_in_budget = 1",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    let acct_kind: HashMap<String, String> =
        sqlx::query_as::<_, (String, String)>("SELECT id, type FROM accounts WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .collect();

    // Pre-index CCSpend per (ym, cc_account) and category activity per (ym, category) and CashIn per ym.
    let mut attr_by_ym_cat: HashMap<String, HashMap<String, i64>> = HashMap::new();
    let mut cc_spend: HashMap<String, HashMap<String, i64>> = HashMap::new();
    let mut cash_in_by_ym: HashMap<String, i64> = HashMap::new();
    let income_categories: std::collections::HashSet<String> = cats
        .iter()
        .filter(|c| c.is_income == 1)
        .map(|c| c.id.clone())
        .collect();

    for (ym, aid, cid, sum) in attr_rows {
        *attr_by_ym_cat
            .entry(ym.clone())
            .or_default()
            .entry(cid.clone())
            .or_insert(0) += sum;
        let kind = acct_kind.get(&aid).map(String::as_str).unwrap_or("");
        if kind == "credit_card" && !income_categories.contains(&cid) {
            *cc_spend
                .entry(ym.clone())
                .or_default()
                .entry(aid.clone())
                .or_insert(0) += sum;
        }
        if is_cash_account_type(kind) && income_categories.contains(&cid) {
            *cash_in_by_ym.entry(ym).or_insert(0) += sum;
        }
    }

    // Batched aggregate 2: CC payments out (linked payment transfers from on-budget cash to on-budget CC).
    let cc_pay_out_rows: Vec<(String, String, i64)> = sqlx::query_as(
        r#"
        SELECT substr(ct.posted_date, 1, 7) AS ym, ct.account_id AS cc_id, SUM(ct.amount_minor) AS total
        FROM transactions ct
        JOIN accounts ca ON ca.id = ct.account_id
        JOIN transactions ot ON ot.transfer_pair_id = ct.transfer_pair_id AND ot.id != ct.id
        JOIN accounts oa ON oa.id = ot.account_id
        WHERE ct.budget_id = ?1
          AND ca.type = 'credit_card' AND ca.include_in_budget = 1
          AND oa.type IN ('checking', 'savings', 'cash', 'other_asset') AND oa.include_in_budget = 1
          AND ct.transfer_pair_id IS NOT NULL AND ct.category_id IS NULL AND ct.is_opening_balance = 0
          AND ct.amount_minor > 0 AND ot.amount_minor = -ct.amount_minor
          AND ct.source_deleted_at IS NULL AND ct.pending = 0
          AND ot.source_deleted_at IS NULL AND ot.pending = 0
          AND substr(ct.posted_date, 1, 7) >= ?2 AND substr(ct.posted_date, 1, 7) <= ?3
        GROUP BY ym, ct.account_id
        "#,
    )
    .bind(budget_id)
    .bind(&start_ym)
    .bind(end_month)
    .fetch_all(&mut **tx)
    .await?;
    let mut cc_pay_out: HashMap<String, HashMap<String, i64>> = HashMap::new();
    for (ym, cc_id, total) in cc_pay_out_rows {
        cc_pay_out.entry(ym).or_default().insert(cc_id, total);
    }

    // Batched aggregate 3: allocations and explicit held rows (joined once).
    let alloc_rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT substr(bm.month, 1, 7) AS ym, ba.category_id, ba.budgeted_minor \
         FROM budget_allocations ba JOIN budget_months bm ON bm.id = ba.budget_month_id \
         WHERE bm.budget_id = ?1 AND substr(bm.month, 1, 7) <= ?2",
    )
    .bind(budget_id)
    .bind(end_month)
    .fetch_all(&mut **tx)
    .await?;
    let mut alloc_map: HashMap<String, HashMap<String, i64>> = HashMap::new();
    for (ym, cid, amt) in alloc_rows {
        alloc_map.entry(ym).or_default().insert(cid, amt);
    }

    let held_rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT substr(month, 1, 7), income_held_minor FROM budget_months WHERE budget_id = ?1 AND income_held_minor IS NOT NULL",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;
    let held_explicit: HashMap<String, i64> = held_rows.into_iter().collect();

    // Batched aggregate 4: monthly net cash deltas on on-budget cash accounts (cumulative = Cash(M)).
    let cash_delta_rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT substr(t.posted_date, 1, 7) AS ym, SUM(t.amount_minor) \
         FROM transactions t JOIN accounts a ON a.id = t.account_id \
         WHERE t.budget_id = ?1 AND a.include_in_budget = 1 \
           AND a.type IN ('checking', 'savings', 'cash', 'other_asset') \
           AND t.source_deleted_at IS NULL AND t.pending = 0 \
           AND substr(t.posted_date, 1, 7) <= ?2 \
         GROUP BY ym ORDER BY ym ASC",
    )
    .bind(budget_id)
    .bind(end_month)
    .fetch_all(&mut **tx)
    .await?;
    let cash_deltas: HashMap<String, i64> = cash_delta_rows.into_iter().collect();

    // Category -> account_id map for CC payment categories.
    let cc_cat_account: HashMap<&str, &str> = non_income_cats
        .iter()
        .filter(|c| c.is_credit_card_payment == 1)
        .filter_map(|c| c.account_id.as_deref().map(|aid| (c.id.as_str(), aid)))
        .collect();

    let months = months_between_inclusive(&start_ym, end_month);
    let mut result: BTreeMap<String, BudgetMonthSummary> = BTreeMap::new();

    let mut prev_rta: i64 = 0;
    let mut prev_held: i64 = 0;
    let mut prev_avail: HashMap<String, i64> = HashMap::new();
    let mut cash_cum: i64 = 0;

    for ym in months {
        cash_cum += cash_deltas.get(&ym).copied().unwrap_or(0);
        let policy = policy_for_month(&settings_json, &ym);

        let prior_ded = match policy {
            OverspendingPolicy::SubtractFromNextMonthToBudget => non_income_cats
                .iter()
                .map(|c| (-prev_avail.get(&c.id).copied().unwrap_or(0)).max(0))
                .sum(),
            OverspendingPolicy::RolloverNegative => 0,
        };

        let cash_in = cash_in_by_ym.get(&ym).copied().unwrap_or(0);
        let empty_map = HashMap::new();
        let bud_for_ym = alloc_map.get(&ym).unwrap_or(&empty_map);
        let empty_cat_act = HashMap::new();
        let act_for_ym = attr_by_ym_cat.get(&ym).unwrap_or(&empty_cat_act);
        let cc_spend_ym = cc_spend.get(&ym).unwrap_or(&empty_cat_act);
        let cc_pay_ym = cc_pay_out.get(&ym).unwrap_or(&empty_cat_act);

        let mut curr_avail: HashMap<String, i64> = HashMap::with_capacity(non_income_cats.len());
        let mut cat_summaries: Vec<CategoryMonthSummary> =
            Vec::with_capacity(non_income_cats.len());
        let mut total_budgeted: i64 = 0;
        let mut activity_total: i64 = 0;
        let mut overspent_total: i64 = 0;
        let mut available_total: i64 = 0;
        let mut uncategorized_activity: i64 = 0;
        let mut group_agg: HashMap<String, (i64, i64, i64)> = HashMap::new();

        for c in &non_income_cats {
            let prev_a = prev_avail.get(&c.id).copied().unwrap_or(0);
            let carry = match policy {
                OverspendingPolicy::SubtractFromNextMonthToBudget => prev_a.max(0),
                OverspendingPolicy::RolloverNegative => prev_a,
            };
            let bud = bud_for_ym.get(&c.id).copied().unwrap_or(0);
            let act = if c.is_credit_card_payment == 1 {
                let aid = cc_cat_account.get(c.id.as_str()).copied().unwrap_or("");
                let spend = if cc_account_ids.contains(aid) {
                    cc_spend_ym.get(aid).copied().unwrap_or(0)
                } else {
                    0
                };
                let payout = cc_pay_ym.get(aid).copied().unwrap_or(0);
                -spend - payout
            } else {
                act_for_ym.get(&c.id).copied().unwrap_or(0)
            };
            let avail = carry + bud + act;

            curr_avail.insert(c.id.clone(), avail);
            total_budgeted += bud;
            if c.is_credit_card_payment == 0 {
                activity_total += act;
            }
            if avail < 0 {
                overspent_total += -avail;
            }
            available_total += avail;
            if uncategorized_ids.contains(c.id.as_str()) {
                uncategorized_activity += act;
            }

            let g = group_agg.entry(c.group_id.clone()).or_insert((0, 0, 0));
            g.0 += bud;
            g.1 += act;
            g.2 += avail;

            let gname = groups
                .iter()
                .find(|g| g.id == c.group_id)
                .map(|g| g.name.clone())
                .unwrap_or_default();
            cat_summaries.push(CategoryMonthSummary {
                category_id: c.id.clone(),
                name: c.name.clone(),
                group_id: c.group_id.clone(),
                group_name: gname,
                is_credit_card_payment: c.is_credit_card_payment == 1,
                account_id: c.account_id.clone(),
                is_archived: c.is_archived != 0,
                carry_in_minor: carry,
                budgeted_minor: bud,
                activity_minor: act,
                available_minor: avail,
            });
        }

        let held_explicit_val = held_explicit.get(&ym).copied();
        let held = held_explicit_val.unwrap_or(prev_held);
        let rta = prev_rta + cash_in - total_budgeted - prior_ded + (prev_held - held);
        let identity_sum = rta + available_total + held;
        let master_ok = identity_sum == cash_cum;

        let mut group_summaries = Vec::new();
        for g in &groups {
            let (gb, ga, gav) = group_agg.get(&g.id).copied().unwrap_or((0, 0, 0));
            let children: Vec<CategoryMonthSummary> = cat_summaries
                .iter()
                .filter(|cs| cs.group_id == g.id)
                .cloned()
                .collect();
            if children.is_empty() {
                continue;
            }
            group_summaries.push(GroupMonthSummary {
                group_id: g.id.clone(),
                name: g.name.clone(),
                sort_order: g.sort_order,
                is_archived: g.is_archived != 0,
                budgeted_minor: gb,
                activity_minor: ga,
                available_minor: gav,
                categories: children,
            });
        }

        let summary = BudgetMonthSummary {
            month: ym.clone(),
            rta_minor: rta,
            held_minor: held,
            cash_in_minor: cash_in,
            income_minor: cash_in,
            budgeted_total_minor: total_budgeted,
            activity_total_minor: activity_total,
            overspent_total_minor: overspent_total,
            available_total_minor: available_total,
            prior_overspend_deduction_minor: prior_ded,
            cash_total_minor: cash_cum,
            overspending_policy: policy.as_str().to_string(),
            master_identity_ok: master_ok,
            uncategorized_activity_minor: uncategorized_activity,
            groups: group_summaries,
            categories: cat_summaries,
        };
        result.insert(ym, summary);

        prev_rta = rta;
        prev_held = held;
        prev_avail = curr_avail;
    }

    Ok(result)
}

/// Recompute `budget_month_summary_cache` and `budget_month_category_cache` inside the current
/// SQLite write transaction, sequentially from epoch month so every month's carryover is exact.
pub async fn refresh_budget_cache_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<(), LedgerError> {
    let current_ym = chrono::Utc::now().format("%Y-%m").to_string();
    let horizon_default = shift_month(&current_ym, 24);
    let max_bm: Option<String> =
        sqlx::query_scalar("SELECT MAX(month) FROM budget_months WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_one(&mut **tx)
            .await?;
    let max_tx: Option<String> =
        sqlx::query_scalar("SELECT MAX(posted_date) FROM transactions WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_one(&mut **tx)
            .await?;
    let mut horizon = horizon_default;
    if let Some(m) = max_bm.map(|s| s[..7.min(s.len())].to_string()) {
        if m > horizon {
            horizon = m;
        }
    }
    if let Some(m) = max_tx.map(|s| ym_from_date(&s)) {
        if m > horizon {
            horizon = m;
        }
    }
    let start = effective_epoch_start(tx, budget_id, &horizon).await?;
    let series = compute_series_range_tx(tx, budget_id, &start, &horizon).await?;
    let now = crate::ledger::now_iso();

    sqlx::query("DELETE FROM budget_month_category_cache WHERE budget_id = ?1")
        .bind(budget_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM budget_month_summary_cache WHERE budget_id = ?1")
        .bind(budget_id)
        .execute(&mut **tx)
        .await?;

    for (ym, s) in &series {
        sqlx::query(
            "INSERT INTO budget_month_summary_cache (budget_id, month, rta_minor, cash_in_minor, total_budgeted_minor, \
             prior_overspend_deduction_minor, held_minor, activity_total_minor, overspent_total_minor, cash_total_minor, overspending_policy, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )
        .bind(budget_id)
        .bind(first_day_of_month(ym))
        .bind(s.rta_minor)
        .bind(s.cash_in_minor)
        .bind(s.budgeted_total_minor)
        .bind(s.prior_overspend_deduction_minor)
        .bind(s.held_minor)
        .bind(s.activity_total_minor)
        .bind(s.overspent_total_minor)
        .bind(s.cash_total_minor)
        .bind(&s.overspending_policy)
        .bind(&now)
        .execute(&mut **tx)
        .await?;

        for c in &s.categories {
            sqlx::query(
                "INSERT INTO budget_month_category_cache (budget_id, month, category_id, carry_in_minor, budgeted_minor, activity_minor, available_minor, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .bind(budget_id)
            .bind(first_day_of_month(ym))
            .bind(&c.category_id)
            .bind(c.carry_in_minor)
            .bind(c.budgeted_minor)
            .bind(c.activity_minor)
            .bind(c.available_minor)
            .bind(&now)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

pub async fn get_overspending_policy_info(
    pool: &SqlitePool,
    budget_id: &str,
) -> Result<OverspendingPolicyInfo, LedgerError> {
    let (s,): (String,) = sqlx::query_as("SELECT settings_json FROM budgets WHERE id = ?1")
        .bind(budget_id)
        .fetch_one(pool)
        .await?;
    Ok(parse_overspending_policy_info(&s))
}

pub async fn current_local_month() -> String {
    chrono::Local::now().format("%Y-%m").to_string()
}

pub fn is_on_budget_cash(include_in_budget: i64, account_type: &str) -> bool {
    include_in_budget == 1 && is_cash_account_type(account_type)
}
