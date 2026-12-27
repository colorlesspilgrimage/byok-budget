use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    pub id: String,
    pub name: String,
    pub currency_code: String,
    pub created_at: String,
    pub settings_json: String,
}

#[derive(Debug, Error)]
pub enum BudgetError {
    #[error("budget name must be between 1 and 100 characters")]
    InvalidName,
    #[error("currency code must be a 3-letter ISO code (e.g. USD)")]
    InvalidCurrency,
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
}

pub async fn list_budgets(pool: &SqlitePool) -> Result<Vec<Budget>, BudgetError> {
    let rows = sqlx::query_as::<_, Budget>(
        "SELECT id, name, currency_code, created_at, settings_json \
         FROM budgets ORDER BY created_at ASC, id ASC",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_budget(
    pool: &SqlitePool,
    name: &str,
    currency_code: &str,
) -> Result<Budget, BudgetError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 100 {
        return Err(BudgetError::InvalidName);
    }
    let currency = currency_code.trim().to_ascii_uppercase();
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(BudgetError::InvalidCurrency);
    }

    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();

    let row = sqlx::query_as::<_, Budget>(
        "INSERT INTO budgets (id, name, currency_code, created_at, settings_json) \
         VALUES (?1, ?2, ?3, ?4, '{}') \
         RETURNING id, name, currency_code, created_at, settings_json",
    )
    .bind(&id)
    .bind(trimmed)
    .bind(&currency)
    .bind(&now)
    .fetch_one(pool)
    .await?;
    Ok(row)
}

pub async fn ensure_default_budget(pool: &SqlitePool) -> Result<Budget, BudgetError> {
    let budgets = list_budgets(pool).await?;
    if let Some(first) = budgets.into_iter().next() {
        return Ok(first);
    }
    create_budget(pool, "Personal", "USD").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[tokio::test]
    async fn budget_crud_and_validation() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = Db::open_at(&tmp.path().join("budget.db")).await?;
        assert!(list_budgets(db.pool()).await?.is_empty());

        let b = create_budget(db.pool(), "  Household  ", "usd").await?;
        assert_eq!(b.name, "Household");
        assert_eq!(b.currency_code, "USD");
        assert!(!b.id.is_empty());

        let all = list_budgets(db.pool()).await?;
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, b.id);

        assert!(matches!(
            create_budget(db.pool(), "   ", "USD").await,
            Err(BudgetError::InvalidName)
        ));
        assert!(matches!(
            create_budget(db.pool(), "Test", "US").await,
            Err(BudgetError::InvalidCurrency)
        ));
        assert!(matches!(
            create_budget(db.pool(), "Test", "12A").await,
            Err(BudgetError::InvalidCurrency)
        ));
        Ok(())
    }
}
