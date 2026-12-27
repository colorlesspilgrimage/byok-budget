use serde::Serialize;
use sqlx::Row;

use crate::db::undo::{fetch_row_by_pk, Recorder, TableName};
use crate::ledger::accounts::get_account_tx;
use crate::ledger::categories::{find_default_income_category_tx, find_uncategorized_category_tx};
use crate::ledger::models::TransactionRow;
use crate::ledger::payees::upsert_payee_tx;
use crate::ledger::transactions::{get_transaction_tx, TXN_COLS_UNPREFIXED};
use crate::ledger::{new_id, now_iso, validate_iso_date, LedgerError};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcilePreview {
    pub account_id: String,
    pub statement_date: String,
    pub statement_balance_minor: i64,
    pub cleared_balance_minor: i64,
    pub working_balance_minor: i64,
    pub difference_minor: i64,
    pub uncleared_transactions: Vec<TransactionRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileOutcome {
    pub completed: bool,
    pub account_id: String,
    pub statement_date: String,
    pub statement_balance_minor: i64,
    pub cleared_balance_minor: i64,
    pub difference_minor: i64,
    pub reconciled_count: i64,
    pub adjustment_transaction_id: Option<String>,
}

pub async fn get_reconcile_preview_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    statement_date: &str,
    statement_balance_minor: i64,
) -> Result<ReconcilePreview, LedgerError> {
    validate_iso_date(statement_date)?;
    let account = get_account_tx(tx, account_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("account {account_id}")))?;

    let cleared: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM transactions \
         WHERE account_id = ?1 AND posted_date <= ?2 AND is_cleared = 1 AND source_deleted_at IS NULL AND pending = 0",
    )
    .bind(account_id)
    .bind(statement_date)
    .fetch_one(&mut **tx)
    .await?;
    let working: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM transactions \
         WHERE account_id = ?1 AND posted_date <= ?2 AND source_deleted_at IS NULL AND pending = 0",
    )
    .bind(account_id)
    .bind(statement_date)
    .fetch_one(&mut **tx)
    .await?;

    let uncleared = sqlx::query_as::<_, TransactionRow>(&format!(
        "SELECT {TXN_COLS_UNPREFIXED} FROM transactions \
         WHERE account_id = ?1 AND posted_date <= ?2 AND is_cleared = 0 AND source_deleted_at IS NULL AND pending = 0 \
         ORDER BY posted_date ASC, id ASC"
    ))
    .bind(account_id)
    .bind(statement_date)
    .fetch_all(&mut **tx)
    .await?;

    Ok(ReconcilePreview {
        account_id: account.id,
        statement_date: statement_date.to_string(),
        statement_balance_minor,
        cleared_balance_minor: cleared,
        working_balance_minor: working,
        difference_minor: statement_balance_minor - cleared,
        uncleared_transactions: uncleared,
    })
}

pub async fn reconcile_account_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    statement_date: &str,
    statement_balance_minor: i64,
    create_adjustment: bool,
    recorder: &mut Recorder,
) -> Result<ReconcileOutcome, LedgerError> {
    let preview =
        get_reconcile_preview_tx(tx, account_id, statement_date, statement_balance_minor).await?;
    let account = get_account_tx(tx, account_id).await?.unwrap();
    let delta = preview.difference_minor;

    if delta != 0 && !create_adjustment {
        return Ok(ReconcileOutcome {
            completed: false,
            account_id: account_id.to_string(),
            statement_date: statement_date.to_string(),
            statement_balance_minor,
            cleared_balance_minor: preview.cleared_balance_minor,
            difference_minor: delta,
            reconciled_count: 0,
            adjustment_transaction_id: None,
        });
    }

    let mut adjustment_id: Option<String> = None;
    if delta != 0 {
        let budget_id = &account.budget_id;
        let category_id = if delta < 0 || account.account_type == "credit_card" {
            // CC positive adjustments use Uncategorized expense category (refund-like positive CC activity)
            // so income categories stay cash-only (§2.2); CC funding cancels expense activity in CCPAY.
            find_uncategorized_category_tx(tx, budget_id, recorder)
                .await?
                .id
        } else {
            find_default_income_category_tx(tx, budget_id).await?.id
        };
        let payee_id =
            upsert_payee_tx(tx, budget_id, "Reconciliation Adjustment", recorder).await?;
        let tid = new_id();
        let now = now_iso();
        sqlx::query(
            "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee, \
             memo, is_cleared, is_reconciled, pending, source, is_opening_balance, category_id, review_status, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'Reconciliation Adjustment', 'reconciliation adjustment', ?7, 1, 1, 0, 'manual', 0, ?8, 'ok', ?9, ?9)",
        )
        .bind(&tid)
        .bind(budget_id)
        .bind(account_id)
        .bind(statement_date)
        .bind(delta)
        .bind(&payee_id)
        .bind(format!("Reconciliation adjustment for statement dated {statement_date}"))
        .bind(&category_id)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        if let Some(row) =
            fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid})).await?
        {
            recorder.record_create(TableName::Transactions, row);
        }
        adjustment_id = Some(tid);
    }

    // Lock all posted rows up to statement_date.
    let target_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM transactions WHERE account_id = ?1 AND posted_date <= ?2 \
         AND source_deleted_at IS NULL AND pending = 0 AND (is_reconciled = 0 OR is_cleared = 0) ORDER BY id",
    )
    .bind(account_id)
    .bind(statement_date)
    .fetch_all(&mut **tx)
    .await?;

    for tid in &target_ids {
        let before = fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid}))
            .await?
            .unwrap();
        sqlx::query("UPDATE transactions SET is_cleared = 1, is_reconciled = 1, updated_at = ?2 WHERE id = ?1")
            .bind(tid)
            .bind(now_iso())
            .execute(&mut **tx)
            .await?;
        let after = fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid}))
            .await?
            .unwrap();
        if before != after {
            recorder.record_update(TableName::Transactions, before, after);
        }
    }

    let cleared_after: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM transactions \
         WHERE account_id = ?1 AND posted_date <= ?2 AND is_cleared = 1 AND source_deleted_at IS NULL AND pending = 0",
    )
    .bind(account_id)
    .bind(statement_date)
    .fetch_one(&mut **tx)
    .await?;

    let count_row = sqlx::query(
        "SELECT COUNT(*) AS c FROM transactions WHERE account_id = ?1 AND posted_date <= ?2 AND is_reconciled = 1 AND source_deleted_at IS NULL",
    )
    .bind(account_id)
    .bind(statement_date)
    .fetch_one(&mut **tx)
    .await?;
    let reconciled_count: i64 = count_row.try_get("c")?;

    Ok(ReconcileOutcome {
        completed: true,
        account_id: account_id.to_string(),
        statement_date: statement_date.to_string(),
        statement_balance_minor,
        cleared_balance_minor: cleared_after,
        difference_minor: statement_balance_minor - cleared_after,
        reconciled_count,
        adjustment_transaction_id: adjustment_id,
    })
}

pub async fn unreconcile_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    from_date: Option<&str>,
    transaction_id: Option<&str>,
    recorder: &mut Recorder,
) -> Result<i64, LedgerError> {
    if let Some(fd) = from_date {
        validate_iso_date(fd)?;
    }
    let ids: Vec<String> = if let Some(tid) = transaction_id {
        let t = get_transaction_tx(tx, tid)
            .await?
            .filter(|t| t.account_id == account_id)
            .ok_or_else(|| LedgerError::NotFound(format!("transaction {tid} on account")))?;
        if t.is_reconciled == 1 {
            vec![tid.to_string()]
        } else {
            Vec::new()
        }
    } else if let Some(fd) = from_date {
        sqlx::query_scalar("SELECT id FROM transactions WHERE account_id = ?1 AND posted_date >= ?2 AND is_reconciled = 1 ORDER BY id")
            .bind(account_id)
            .bind(fd)
            .fetch_all(&mut **tx)
            .await?
    } else {
        sqlx::query_scalar(
            "SELECT id FROM transactions WHERE account_id = ?1 AND is_reconciled = 1 ORDER BY id",
        )
        .bind(account_id)
        .fetch_all(&mut **tx)
        .await?
    };

    for tid in &ids {
        let before = fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid}))
            .await?
            .unwrap();
        sqlx::query("UPDATE transactions SET is_reconciled = 0, updated_at = ?2 WHERE id = ?1")
            .bind(tid)
            .bind(now_iso())
            .execute(&mut **tx)
            .await?;
        let after = fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid}))
            .await?
            .unwrap();
        recorder.record_update(TableName::Transactions, before, after);
    }
    Ok(ids.len() as i64)
}
