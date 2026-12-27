use sqlx::SqlitePool;

use crate::ledger::{new_id, now_iso, validate_iso_date, validate_ym, LedgerError};
use crate::plaid::types::{CreateSavingsGoalInput, SavingsGoalView, UpdateSavingsGoalInput};

use crate::budget::engine::get_budget_month;

#[derive(Debug, Clone, sqlx::FromRow)]
struct GoalRow {
    id: String,
    budget_id: String,
    category_id: String,
    name: String,
    target_minor: i64,
    target_date: Option<String>,
    is_archived: i64,
    created_at: String,
    updated_at: String,
}

const GOAL_COLS: &str = "id, budget_id, category_id, name, target_minor, target_date, is_archived, created_at, updated_at";

async fn load_goal_row(pool: &SqlitePool, goal_id: &str) -> Result<GoalRow, LedgerError> {
    sqlx::query_as::<_, GoalRow>(&format!(
        "SELECT {GOAL_COLS} FROM savings_goals WHERE id = ?1"
    ))
    .bind(goal_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| LedgerError::NotFound(format!("savings goal {goal_id}")))
}

async fn validate_category_for_goal(
    pool: &SqlitePool,
    budget_id: &str,
    category_id: &str,
) -> Result<String, LedgerError> {
    let row: Option<(String, i64, i64)> = sqlx::query_as(
        "SELECT name, is_income, is_credit_card_payment FROM categories WHERE id = ?1 AND budget_id = ?2",
    )
    .bind(category_id)
    .bind(budget_id)
    .fetch_optional(pool)
    .await?;
    let Some((name, is_income, is_ccp)) = row else {
        return Err(LedgerError::validation("category not found in this budget"));
    };
    if is_income == 1 || is_ccp == 1 {
        return Err(LedgerError::validation(
            "savings goals must target a spending category (not income or credit-card payment)",
        ));
    }
    Ok(name)
}

pub async fn compute_goal_views(
    pool: &SqlitePool,
    budget_id: &str,
    include_archived: bool,
    month: Option<&str>,
) -> Result<Vec<SavingsGoalView>, LedgerError> {
    let month_str = match month {
        Some(m) => {
            validate_ym(m)?;
            m.to_string()
        }
        None => chrono::Utc::now().format("%Y-%m").to_string(),
    };
    let mut rows = sqlx::query_as::<_, GoalRow>(&format!(
        "SELECT {GOAL_COLS} FROM savings_goals WHERE budget_id = ?1 ORDER BY is_archived ASC, created_at ASC, name ASC"
    ))
    .bind(budget_id)
    .fetch_all(pool)
    .await?;
    if !include_archived {
        rows.retain(|r| r.is_archived == 0);
    }

    let mut cat_names: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let cats: Vec<(String, String)> =
        sqlx::query_as("SELECT id, name FROM categories WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_all(pool)
            .await?;
    for (id, name) in cats {
        cat_names.insert(id, name);
    }

    let summary = get_budget_month(pool, budget_id, &month_str).await?;
    let mut avail_map = std::collections::HashMap::new();
    for c in &summary.categories {
        avail_map.insert(c.category_id.clone(), c.available_minor);
    }

    let today = chrono::Utc::now().date_naive();
    let cur_ym = today.format("%Y-%m").to_string();
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let funded = avail_map.get(&r.category_id).copied().unwrap_or(0).max(0);
        let remaining = (r.target_minor - funded).max(0);
        let percent = if r.target_minor <= 0 {
            100
        } else {
            ((funded.min(r.target_minor).max(0)) as i128 * 100i128 / r.target_minor as i128) as i64
        };

        let mut monthly_needed: Option<i64> = None;
        let mut months_remaining: Option<i64> = None;
        let mut overdue = false;
        if let Some(ref td) = r.target_date {
            if let Ok(td_parsed) = chrono::NaiveDate::parse_from_str(td, "%Y-%m-%d") {
                let target_ym = td_parsed.format("%Y-%m").to_string();
                if target_ym < cur_ym || td_parsed < today {
                    overdue = true;
                    months_remaining = Some(0);
                    if remaining > 0 {
                        monthly_needed = Some(remaining);
                    }
                } else {
                    // Same month => 1 month remaining (full remaining due now, never divide by 0).
                    let months = if target_ym == cur_ym {
                        1
                    } else {
                        let (ty, tm) = (
                            target_ym[..4].parse::<i32>().unwrap_or(0),
                            target_ym[5..7].parse::<u32>().unwrap_or(1),
                        );
                        let (cy, cm) = (
                            cur_ym[..4].parse::<i32>().unwrap_or(0),
                            cur_ym[5..7].parse::<u32>().unwrap_or(1),
                        );
                        ((ty - cy) * 12 + (tm as i32 - cm as i32) + 1).max(1) as i64
                    };
                    months_remaining = Some(months);
                    if remaining > 0 {
                        monthly_needed = Some((remaining + months - 1) / months);
                    }
                }
            }
        }

        // 3-month trailing average monthly spend on this category (positive minor).
        let window_start = (today - chrono::Duration::days(90))
            .format("%Y-%m-%d")
            .to_string();
        let total_spend: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(-amount_minor), 0) FROM transactions \
             WHERE category_id = ?1 AND amount_minor < 0 AND source_deleted_at IS NULL AND pending = 0 \
             AND is_opening_balance = 0 AND posted_date >= ?2",
        )
        .bind(&r.category_id)
        .bind(&window_start)
        .fetch_one(pool)
        .await
        .unwrap_or(0);
        let avg_monthly = (total_spend.max(0)) / 3;

        out.push(SavingsGoalView {
            id: r.id,
            budget_id: r.budget_id,
            category_name: cat_names
                .get(&r.category_id)
                .cloned()
                .unwrap_or_else(|| "Unknown category".into()),
            category_id: r.category_id,
            name: r.name,
            target_minor: r.target_minor,
            target_date: r.target_date,
            is_archived: r.is_archived != 0,
            month: month_str.clone(),
            funded_minor: funded,
            remaining_minor: remaining,
            percent_complete: percent,
            monthly_needed_minor: monthly_needed,
            months_remaining,
            overdue,
            avg_monthly_spend_minor: avg_monthly,
            created_at: r.created_at,
            updated_at: r.updated_at,
        });
    }
    Ok(out)
}

pub async fn create_goal(
    pool: &SqlitePool,
    input: &CreateSavingsGoalInput,
) -> Result<SavingsGoalView, LedgerError> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(LedgerError::validation(
            "goal name must be 1-100 characters",
        ));
    }
    if input.target_minor <= 0 {
        return Err(LedgerError::validation("target_minor must be positive"));
    }
    if let Some(ref td) = input.target_date {
        validate_iso_date(td)?;
    }
    validate_category_for_goal(pool, &input.budget_id, &input.category_id).await?;
    let id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO savings_goals (id, budget_id, category_id, name, target_minor, target_date, is_archived, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?7)",
    )
    .bind(&id)
    .bind(&input.budget_id)
    .bind(&input.category_id)
    .bind(name)
    .bind(input.target_minor)
    .bind(&input.target_date)
    .bind(&now)
    .execute(pool)
    .await?;
    get_goal(pool, &id).await
}

pub async fn get_goal(pool: &SqlitePool, goal_id: &str) -> Result<SavingsGoalView, LedgerError> {
    let row = load_goal_row(pool, goal_id).await?;
    let views = compute_goal_views(pool, &row.budget_id, true, None).await?;
    views
        .into_iter()
        .find(|v| v.id == goal_id)
        .ok_or_else(|| LedgerError::NotFound(format!("savings goal {goal_id}")))
}

pub async fn update_goal(
    pool: &SqlitePool,
    goal_id: &str,
    input: &UpdateSavingsGoalInput,
) -> Result<SavingsGoalView, LedgerError> {
    let row = load_goal_row(pool, goal_id).await?;
    if let Some(ref name) = input.name {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 100 {
            return Err(LedgerError::validation(
                "goal name must be 1-100 characters",
            ));
        }
    }
    if let Some(t) = input.target_minor {
        if t <= 0 {
            return Err(LedgerError::validation("target_minor must be positive"));
        }
    }
    let cat_id = input.category_id.as_deref().unwrap_or(&row.category_id);
    if input.category_id.is_some() {
        validate_category_for_goal(pool, &row.budget_id, cat_id).await?;
    }
    let next_name = input
        .name
        .as_deref()
        .map(str::trim)
        .unwrap_or(&row.name)
        .to_string();
    let next_target = input.target_minor.unwrap_or(row.target_minor);
    let next_date = if input.clear_target_date == Some(true) {
        None
    } else {
        input.target_date.clone().or(row.target_date.clone())
    };
    if let Some(ref td) = next_date {
        validate_iso_date(td)?;
    }
    let next_archived = match input.is_archived {
        Some(true) => 1,
        Some(false) => 0,
        None => row.is_archived,
    };
    sqlx::query(
        "UPDATE savings_goals SET name = ?2, category_id = ?3, target_minor = ?4, target_date = ?5, is_archived = ?6, updated_at = ?7 WHERE id = ?1",
    )
    .bind(goal_id)
    .bind(&next_name)
    .bind(cat_id)
    .bind(next_target)
    .bind(&next_date)
    .bind(next_archived)
    .bind(now_iso())
    .execute(pool)
    .await?;
    get_goal(pool, goal_id).await
}

pub async fn delete_goal(pool: &SqlitePool, goal_id: &str) -> Result<(), LedgerError> {
    sqlx::query("DELETE FROM savings_goals WHERE id = ?1")
        .bind(goal_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[tokio::test]
    async fn goal_crud_and_progress_math() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Db::open_at(&tmp.path().join("goals.db"))
            .await
            .expect("open test db");
        let budget = crate::db::budgets::ensure_default_budget(db.pool())
            .await
            .expect("default budget");
        let cats: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT id, name, is_income FROM categories WHERE budget_id = ?1 AND is_credit_card_payment = 0",
        )
        .bind(&budget.id)
        .fetch_all(db.pool())
        .await
        .unwrap();
        let expense = cats.iter().find(|c| c.2 == 0).unwrap().0.clone();

        let goal = create_goal(
            db.pool(),
            &CreateSavingsGoalInput {
                budget_id: budget.id.clone(),
                name: "  Vacation Fund  ".into(),
                category_id: expense.clone(),
                target_minor: 100_000,
                target_date: None,
            },
        )
        .await
        .expect("create goal");
        assert_eq!(goal.name, "Vacation Fund");
        assert_eq!(goal.funded_minor, 0);
        assert_eq!(goal.remaining_minor, 100_000);
        assert_eq!(goal.percent_complete, 0);
        assert_eq!(goal.monthly_needed_minor, None);

        // Fund via budget allocation for current month.
        let ym = chrono::Utc::now().format("%Y-%m").to_string();
        sqlx::query(
            "INSERT INTO budget_months (id, budget_id, month, income_held_minor, notes) VALUES (?1, ?2, ?3, 0, '') \
             ON CONFLICT(budget_id, month) DO NOTHING",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&budget.id)
        .bind(&ym)
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO budget_allocations (budget_month_id, category_id, budgeted_minor) \
             VALUES ((SELECT id FROM budget_months WHERE budget_id = ?1 AND month = ?2), ?3, 30000) \
             ON CONFLICT(budget_month_id, category_id) DO UPDATE SET budgeted_minor = 30000",
        )
        .bind(&budget.id)
        .bind(&ym)
        .bind(&expense)
        .execute(db.pool())
        .await
        .unwrap();

        let v = compute_goal_views(db.pool(), &budget.id, false, None)
            .await
            .unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].funded_minor, 30_000);
        assert_eq!(v[0].remaining_minor, 70_000);
        assert_eq!(v[0].percent_complete, 30);

        // Same-month target: full remaining due now (months_remaining = 1).
        let today_str = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let upd = update_goal(
            db.pool(),
            &goal.id,
            &UpdateSavingsGoalInput {
                target_date: Some(today_str),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(upd.months_remaining, Some(1));
        assert_eq!(upd.monthly_needed_minor, Some(70_000));
        assert!(!upd.overdue);

        // Overdue target: overdue flag + full remaining now.
        let past = (chrono::Utc::now() - chrono::Duration::days(10))
            .format("%Y-%m-%d")
            .to_string();
        let upd2 = update_goal(
            db.pool(),
            &goal.id,
            &UpdateSavingsGoalInput {
                target_date: Some(past),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(upd2.overdue);
        assert_eq!(upd2.months_remaining, Some(0));
        assert_eq!(upd2.monthly_needed_minor, Some(70_000));

        // Archive & exclude from default list.
        let archived = update_goal(
            db.pool(),
            &goal.id,
            &UpdateSavingsGoalInput {
                is_archived: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(archived.is_archived);
        assert!(compute_goal_views(db.pool(), &budget.id, false, None)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            compute_goal_views(db.pool(), &budget.id, true, None)
                .await
                .unwrap()
                .len(),
            1
        );
    }
}
