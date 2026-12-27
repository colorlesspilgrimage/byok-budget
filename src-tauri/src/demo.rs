use chrono::{Datelike, Utc};
use serde::Serialize;

use crate::db::budgets::Budget;
use crate::db::undo::Recorder;
use crate::ledger::accounts::create_account_tx;
use crate::ledger::categories::find_default_income_category_tx;
use crate::ledger::models::{CreateAccountInput, CreateTransferInput};
use crate::ledger::payees::normalize_payee;
use crate::ledger::transactions::create_transfer_tx;
use crate::ledger::{new_id, now_iso, shift_month, LedgerError};
use crate::state::AppState;

pub const DEMO_BUDGET_NAME: &str = "Demo Budget (Synthetic)";

pub fn is_demo_settings(settings_json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(settings_json)
        .ok()
        .and_then(|v| v.get("isDemo").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

/// Small deterministic LCG so demo data is reproducible across runs and platforms.
struct Lcg(u64);

impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        if hi <= lo {
            return lo;
        }
        lo + (self.next_u64() % ((hi - lo + 1) as u64)) as i64
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveDemoResult {
    pub removed_count: usize,
    pub removed_names: Vec<String>,
}

pub async fn create_demo_budget(state: &AppState) -> Result<Budget, LedgerError> {
    let current_ym = Utc::now().format("%Y-%m").to_string();
    let months: Vec<String> = (-5..=0).map(|d| shift_month(&current_ym, d)).collect();
    let first_month = months[0].clone();
    let first_date = format!("{first_month}-01");
    let today_day = Utc::now().day();

    let mut rng = Lcg(0xB0B_2026_5EED_C0DE);
    let mut rec = Recorder::new();
    let mut tx = state.db.pool().begin().await?;

    let budget_id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO budgets (id, name, currency_code, created_at, settings_json, revision, epoch_month) \
         VALUES (?1, ?2, 'USD', ?3, ?4, 0, ?5)",
    )
    .bind(&budget_id)
    .bind(DEMO_BUDGET_NAME)
    .bind(&now)
    .bind("{\"overspendingPolicy\":\"subtract-from-next-month-to-budget\",\"isDemo\":true}")
    .bind(&first_month)
    .execute(&mut *tx)
    .await?;

    // Groups: Housing, Bills, Everyday, Lifestyle, Income + System + Credit Cards.
    let group_defs = [
        ("Housing", 10),
        ("Bills", 20),
        ("Everyday", 30),
        ("Lifestyle", 40),
        ("Income", 50),
        ("System", 90),
    ];
    let mut group_ids = std::collections::HashMap::new();
    for (name, sort) in group_defs {
        let gid = new_id();
        group_ids.insert(name, gid.clone());
        sqlx::query("INSERT INTO category_groups (id, budget_id, name, sort_order, is_archived) VALUES (?1, ?2, ?3, ?4, 0)")
            .bind(&gid)
            .bind(&budget_id)
            .bind(name)
            .bind(sort)
            .execute(&mut *tx)
            .await?;
    }

    let cat_defs: [(&str, &str, bool); 17] = [
        ("Ready to Assign", "Income", true),
        ("Rent", "Housing", false),
        ("Home Maintenance", "Housing", false),
        ("Utilities", "Bills", false),
        ("Internet", "Bills", false),
        ("Phone", "Bills", false),
        ("Auto Insurance", "Bills", false),
        ("Groceries", "Everyday", false),
        ("Household", "Everyday", false),
        ("Transportation", "Everyday", false),
        ("Health", "Everyday", false),
        ("Personal Care", "Everyday", false),
        ("Dining Out", "Lifestyle", false),
        ("Subscriptions", "Lifestyle", false),
        ("Entertainment", "Lifestyle", false),
        ("Shopping", "Lifestyle", false),
        ("Uncategorized", "System", false),
    ];
    let mut cats = std::collections::HashMap::new();
    for (idx, (name, gname, is_income)) in cat_defs.iter().enumerate() {
        let cid = new_id();
        sqlx::query(
            "INSERT INTO categories (id, budget_id, group_id, name, is_income, is_credit_card_payment, sort_order, is_archived) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, 0)",
        )
        .bind(&cid)
        .bind(&budget_id)
        .bind(&group_ids[gname])
        .bind(name)
        .bind(if *is_income { 1 } else { 0 })
        .bind((idx as i64 + 1) * 10)
        .execute(&mut *tx)
        .await?;
        cats.insert(*name, cid);
    }
    let income_cat = find_default_income_category_tx(&mut tx, &budget_id).await?;
    debug_assert_eq!(income_cat.id, cats["Ready to Assign"]);

    // 3 accounts with linked CC payment category.
    let checking = create_account_tx(
        &mut tx,
        &CreateAccountInput {
            budget_id: budget_id.clone(),
            account_type: "checking".into(),
            name: "Everyday Checking".into(),
            mask: Some("1234".into()),
            starting_balance_minor: Some(180_000), // $1,800 opening balance
            starting_balance_date: Some(first_date.clone()),
            include_in_budget: Some(true),
            sort_order: Some(10),
        },
        &mut rec,
    )
    .await?;
    let savings = create_account_tx(
        &mut tx,
        &CreateAccountInput {
            budget_id: budget_id.clone(),
            account_type: "savings".into(),
            name: "High-Yield Savings".into(),
            mask: Some("5678".into()),
            starting_balance_minor: Some(500_000), // $5,000 opening balance
            starting_balance_date: Some(first_date.clone()),
            include_in_budget: Some(true),
            sort_order: Some(20),
        },
        &mut rec,
    )
    .await?;
    let cc = create_account_tx(
        &mut tx,
        &CreateAccountInput {
            budget_id: budget_id.clone(),
            account_type: "credit_card".into(),
            name: "Rewards Credit Card".into(),
            mask: Some("9876".into()),
            starting_balance_minor: Some(-12_000), // $120 opening balance owed
            starting_balance_date: Some(first_date.clone()),
            include_in_budget: Some(true),
            sort_order: Some(30),
        },
        &mut rec,
    )
    .await?;

    // Helper to insert non-opening transactions directly with payee upsert.
    #[allow(clippy::too_many_arguments)]
    async fn insert_txn(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        budget_id: &str,
        account_id: &str,
        date: &str,
        amount_minor: i64,
        payee: &str,
        category_id: Option<&str>,
        cleared: bool,
        splits: Option<&[(Option<&str>, i64, &str)]>,
    ) -> Result<String, LedgerError> {
        let id = new_id();
        let now = now_iso();
        let payee_id: Option<String> = if payee.trim().is_empty() {
            None
        } else {
            let norm = normalize_payee(payee);
            if let Some((pid,)) = sqlx::query_as::<_, (String,)>(
                "SELECT id FROM payees WHERE budget_id = ?1 AND normalized_name = ?2",
            )
            .bind(budget_id)
            .bind(&norm)
            .fetch_optional(&mut **tx)
            .await?
            {
                Some(pid)
            } else {
                let pid = new_id();
                sqlx::query(
                    "INSERT INTO payees (id, budget_id, display_name, normalized_name) VALUES (?1, ?2, ?3, ?4)",
                )
                .bind(&pid)
                .bind(budget_id)
                .bind(payee)
                .bind(&norm)
                .execute(&mut **tx)
                .await?;
                Some(pid)
            }
        };
        let parent_cat: Option<&str> = if splits.is_some() { None } else { category_id };
        sqlx::query(
            "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee, memo, \
             is_cleared, is_reconciled, pending, source, is_opening_balance, category_id, review_status, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '', ?9, 0, 0, 'manual', 0, ?10, 'ok', ?11, ?11)",
        )
        .bind(&id)
        .bind(budget_id)
        .bind(account_id)
        .bind(date)
        .bind(amount_minor)
        .bind(&payee_id)
        .bind(payee)
        .bind(normalize_payee(payee))
        .bind(i64::from(cleared))
        .bind(parent_cat)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        if let Some(sp) = splits {
            for (i, (cid, amt, memo)) in sp.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO transaction_splits (id, transaction_id, category_id, amount_minor, memo, sort_order) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .bind(new_id())
                .bind(&id)
                .bind(cid)
                .bind(amt)
                .bind(memo)
                .bind(i as i64)
                .execute(&mut **tx)
                .await?;
            }
        }
        Ok(id)
    }

    let max_day_for = |m_idx: usize| -> u32 {
        if m_idx == 5 {
            today_day.clamp(1, 28)
        } else {
            28
        }
    };
    let clamp_day = |m_idx: usize, d: u32| -> String {
        format!("{}-{:02}", months[m_idx], d.min(max_day_for(m_idx)).max(1))
    };

    for (m, month_ym) in months.iter().enumerate() {
        // Salary paycheck on 1st -> default income category so RTA is funded.
        insert_txn(
            &mut tx,
            &budget_id,
            &checking.id,
            &clamp_day(m, 1),
            550_000, // $5,500
            "Acme Corp Payroll",
            Some(&cats["Ready to Assign"]),
            true,
            None,
        )
        .await?;

        // Rent on 2nd.
        insert_txn(
            &mut tx,
            &budget_id,
            &checking.id,
            &clamp_day(m, 2),
            -165_000, // $1,650
            "Oakview Apartments",
            Some(&cats["Rent"]),
            true,
            None,
        )
        .await?;

        // Varying utilities + internet + phone + insurance.
        let util = -rng.range(7_500, 19_000);
        insert_txn(
            &mut tx,
            &budget_id,
            &checking.id,
            &clamp_day(m, 8),
            util,
            "City Power & Water",
            Some(&cats["Utilities"]),
            true,
            None,
        )
        .await?;
        insert_txn(
            &mut tx,
            &budget_id,
            &checking.id,
            &clamp_day(m, 12),
            -7_999,
            "FiberNet Internet",
            Some(&cats["Internet"]),
            true,
            None,
        )
        .await?;
        insert_txn(
            &mut tx,
            &budget_id,
            &cc.id,
            &clamp_day(m, 15),
            -rng.range(3_500, 6_500),
            "MobileOne Wireless",
            Some(&cats["Phone"]),
            true,
            None,
        )
        .await?;
        if m % 2 == 1 {
            insert_txn(
                &mut tx,
                &budget_id,
                &checking.id,
                &clamp_day(m, 18),
                -12_500,
                "SafeGuard Auto Insurance",
                Some(&cats["Auto Insurance"]),
                true,
                None,
            )
            .await?;
        }

        // Weekly groceries (4x per month) + occasional Costco split.
        for w in 0..4u32 {
            let amt = -rng.range(6_000, 13_500);
            insert_txn(
                &mut tx,
                &budget_id,
                &cc.id,
                &clamp_day(m, 3 + w * 7),
                amt,
                if w == 2 {
                    "COSTCO WHSE #432"
                } else {
                    "FreshMart Supermarket"
                },
                Some(&cats["Groceries"]),
                w < 3,
                None,
            )
            .await?;
        }
        // Costco split: Groceries + Household (exact sum to parent total).
        if m % 2 == 0 {
            let g_amt = -rng.range(7_000, 10_000);
            let h_amt = -rng.range(3_500, 6_000);
            let split_parts = [
                (Some(cats["Groceries"].as_str()), g_amt, "Groceries"),
                (
                    Some(cats["Household"].as_str()),
                    h_amt,
                    "Paper goods & cleaning",
                ),
            ];
            let total = g_amt + h_amt;
            insert_txn(
                &mut tx,
                &budget_id,
                &cc.id,
                &clamp_day(m, 20),
                total,
                "Costco Wholesale Split",
                None,
                true,
                Some(&split_parts),
            )
            .await?;
        }

        // Dining, transport, subscriptions, entertainment on credit card.
        let dining_count = if m == 2 { 11 } else { 4 }; // month index 2 has overspent dining!
        for d in 0..dining_count {
            insert_txn(
                &mut tx,
                &budget_id,
                &cc.id,
                &clamp_day(m, 2 + (d as u32 * 2)),
                -rng.range(1_800, 6_200),
                [
                    "Taco Verde",
                    "Sushi Nara",
                    "Blue Bottle Coffee",
                    "Bistro Central",
                ][d % 4],
                Some(&cats["Dining Out"]),
                true,
                None,
            )
            .await?;
        }
        // A CC refund transaction (positive amount on credit card reducing Dining Out net spend).
        insert_txn(
            &mut tx,
            &budget_id,
            &cc.id,
            &clamp_day(m, 22),
            2_500,
            "Blue Bottle Coffee Refund",
            Some(&cats["Dining Out"]),
            true,
            None,
        )
        .await?;

        for t in 0..3u32 {
            insert_txn(
                &mut tx,
                &budget_id,
                &checking.id,
                &clamp_day(m, 4 + t * 9),
                -rng.range(2_200, 4_800),
                "Metro Transit",
                Some(&cats["Transportation"]),
                true,
                None,
            )
            .await?;
        }
        insert_txn(
            &mut tx,
            &budget_id,
            &cc.id,
            &clamp_day(m, 6),
            -1_599,
            "StreamFlix Subscription",
            Some(&cats["Subscriptions"]),
            true,
            None,
        )
        .await?;
        insert_txn(
            &mut tx,
            &budget_id,
            &cc.id,
            &clamp_day(m, 14),
            -rng.range(2_000, 6_500),
            "Cinema Palace",
            Some(&cats["Entertainment"]),
            true,
            None,
        )
        .await?;

        // Seeded budget allocations (sum well below monthly salary so RTA stays >= 0).
        let alloc_targets: [(&str, i64); 14] = [
            ("Rent", 165_000),
            ("Home Maintenance", 10_000),
            ("Utilities", 15_000),
            ("Internet", 8_000),
            ("Phone", 6_000),
            ("Auto Insurance", 6_500),
            ("Groceries", 45_000),
            ("Household", 8_000),
            ("Transportation", 12_000),
            ("Health", 5_000),
            ("Personal Care", 4_000),
            ("Dining Out", if m == 2 { 25_000 } else { 28_000 }), // overspent in m==2
            ("Subscriptions", 4_000),
            ("Entertainment", 8_000),
        ];
        let bm_id = new_id();
        sqlx::query("INSERT INTO budget_months (id, budget_id, month, income_held_minor, notes) VALUES (?1, ?2, ?3, NULL, '')")
            .bind(&bm_id)
            .bind(&budget_id)
            .bind(format!("{month_ym}-01"))
            .execute(&mut *tx)
            .await?;
        for (cname, amt) in alloc_targets {
            sqlx::query("INSERT INTO budget_allocations (budget_month_id, category_id, budgeted_minor) VALUES (?1, ?2, ?3)")
                .bind(&bm_id)
                .bind(&cats[cname])
                .bind(amt)
                .execute(&mut *tx)
                .await?;
        }

        // Checking -> Savings monthly savings transfer.
        create_transfer_tx(
            &mut tx,
            &CreateTransferInput {
                budget_id: budget_id.clone(),
                from_account_id: checking.id.clone(),
                to_account_id: savings.id.clone(),
                amount_minor: 40_000, // $400
                posted_date: clamp_day(m, 3),
                memo: Some("Monthly savings transfer".into()),
                category_id: None,
                is_cleared: Some(true),
            },
            &mut rec,
        )
        .await?;

        // CC payment transfer: Checking -> Credit Card on 25th (covers CC spend).
        create_transfer_tx(
            &mut tx,
            &CreateTransferInput {
                budget_id: budget_id.clone(),
                from_account_id: checking.id.clone(),
                to_account_id: cc.id.clone(),
                amount_minor: 65_000, // $650
                posted_date: clamp_day(m, 25),
                memo: Some("Credit card payment".into()),
                category_id: None,
                is_cleared: Some(true),
            },
            &mut rec,
        )
        .await?;
    }

    // Drop recorder created during helper calls — demo budget seeding is initial creation, not an undoable user edit.
    let _ = rec;
    crate::budget::engine::refresh_budget_cache_tx(&mut tx, &budget_id).await?;
    sqlx::query("UPDATE budgets SET revision = 1 WHERE id = ?1")
        .bind(&budget_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    let row = sqlx::query_as::<_, Budget>(
        "SELECT id, name, currency_code, created_at, settings_json, revision, epoch_month FROM budgets WHERE id = ?1",
    )
    .bind(&budget_id)
    .fetch_one(state.db.pool())
    .await?;
    Ok(row)
}

pub async fn remove_demo_budgets(state: &AppState) -> Result<RemoveDemoResult, LedgerError> {
    let budgets = sqlx::query_as::<_, Budget>(
        "SELECT id, name, currency_code, created_at, settings_json, revision, epoch_month FROM budgets ORDER BY created_at ASC",
    )
    .fetch_all(state.db.pool())
    .await?;
    let mut removed_names = Vec::new();
    let mut tx = state.db.pool().begin().await?;
    for b in budgets {
        if is_demo_settings(&b.settings_json) {
            sqlx::query("DELETE FROM budgets WHERE id = ?1")
                .bind(&b.id)
                .execute(&mut *tx)
                .await?;
            removed_names.push(b.name);
        }
    }
    tx.commit().await?;
    Ok(RemoveDemoResult {
        removed_count: removed_names.len(),
        removed_names,
    })
}
