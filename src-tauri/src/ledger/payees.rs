use sqlx::Row;

use crate::db::undo::{fetch_row_by_pk, Recorder, TableName};
use crate::ledger::models::Payee;
use crate::ledger::{new_id, now_iso, LedgerError};

/// Trim, collapse whitespace, strip common punctuation, and lowercase for matching keys.
pub fn normalize_payee(name: &str) -> String {
    let mut out = String::new();
    let mut prev_space = true; // trims leading whitespace
    for ch in name.trim().chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        } else if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            // Apostrophes join words (Joe's -> Joes); other punctuation separates tokens.
            if ch != '\'' && !prev_space {
                out.push(' ');
                prev_space = true;
            }
        }
    }
    let trimmed = out.trim().to_string();
    if trimmed.is_empty() {
        name.trim().to_lowercase()
    } else {
        trimmed
    }
}

fn clean_display_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub async fn list_payees_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<Vec<Payee>, LedgerError> {
    Ok(sqlx::query_as::<_, Payee>(
        "SELECT id, budget_id, display_name, normalized_name, default_category_id \
         FROM payees WHERE budget_id = ?1 ORDER BY display_name COLLATE NOCASE ASC",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?)
}

pub async fn get_payee_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    payee_id: &str,
) -> Result<Option<Payee>, LedgerError> {
    Ok(sqlx::query_as::<_, Payee>(
        "SELECT id, budget_id, display_name, normalized_name, default_category_id \
         FROM payees WHERE id = ?1",
    )
    .bind(payee_id)
    .fetch_optional(&mut **tx)
    .await?)
}

pub async fn upsert_payee_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    display_name: &str,
    recorder: &mut Recorder,
) -> Result<Option<String>, LedgerError> {
    let display = clean_display_name(display_name);
    if display.is_empty() {
        return Ok(None);
    }
    let normalized = normalize_payee(&display);
    let existing: Option<(String, String)> = sqlx::query_as(
        "SELECT id, display_name FROM payees WHERE budget_id = ?1 AND normalized_name = ?2",
    )
    .bind(budget_id)
    .bind(&normalized)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((id, _)) = existing {
        return Ok(Some(id));
    }

    let id = new_id();
    sqlx::query(
        "INSERT INTO payees (id, budget_id, display_name, normalized_name, default_category_id) \
         VALUES (?1, ?2, ?3, ?4, NULL)",
    )
    .bind(&id)
    .bind(budget_id)
    .bind(&display)
    .bind(&normalized)
    .execute(&mut **tx)
    .await?;

    if let Some(row) =
        fetch_row_by_pk(tx, TableName::Payees, &serde_json::json!({"id": id})).await?
    {
        recorder.record_create(TableName::Payees, row);
    }
    Ok(Some(id))
}

pub async fn delete_payee_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    payee_id: &str,
    recorder: &mut Recorder,
) -> Result<(), LedgerError> {
    // Record updates for transactions pointing at this payee (payee_id -> NULL).
    let rows = sqlx::query("SELECT * FROM transactions WHERE payee_id = ?1")
        .bind(payee_id)
        .fetch_all(&mut **tx)
        .await?;
    for r in rows {
        let id: String = r.try_get("id")?;
        let before =
            fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": id})).await?;
        sqlx::query("UPDATE transactions SET payee_id = NULL, updated_at = ?2 WHERE id = ?1")
            .bind(&id)
            .bind(now_iso())
            .execute(&mut **tx)
            .await?;
        if let Some(b) = before {
            let a = fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": id}))
                .await?
                .unwrap_or(b.clone());
            recorder.record_update(TableName::Transactions, b, a);
        }
    }

    let row = fetch_row_by_pk(tx, TableName::Payees, &serde_json::json!({"id": payee_id})).await?;
    if let Some(row) = row {
        sqlx::query("DELETE FROM payees WHERE id = ?1")
            .bind(payee_id)
            .execute(&mut **tx)
            .await?;
        recorder.record_delete(TableName::Payees, row);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payee_normalization_strips_case_punctuation_whitespace() {
        assert_eq!(normalize_payee("  Starbucks,  Inc. "), "starbucks inc");
        assert_eq!(normalize_payee("Joe's  Cafe"), "joes cafe");
        assert_eq!(normalize_payee("AMZN*Mktp US"), "amzn mktp us");
        assert_eq!(normalize_payee("WHOLE FOODS"), "whole foods");
    }
}
