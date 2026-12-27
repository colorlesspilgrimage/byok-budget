use sqlx::{Row, SqlitePool};

use crate::db::undo::{fetch_row_by_pk, InverseOp, Recorder, TableName};
use crate::ledger::categories::{
    ensure_cc_payment_category_tx, find_default_income_category_tx, find_uncategorized_category_tx,
};
use crate::ledger::models::{
    Account, AccountWithBalance, CreateAccountInput, UpdateAccountInput, ACCOUNT_COLS,
};
use crate::ledger::{is_cash_account_type, new_id, now_iso, validate_iso_date, LedgerError};

pub const ACCOUNT_TYPES: [&str; 6] = [
    "checking",
    "savings",
    "cash",
    "credit_card",
    "loan",
    "other_asset",
];

pub async fn get_account_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
) -> Result<Option<Account>, LedgerError> {
    Ok(sqlx::query_as::<_, Account>(&format!(
        "SELECT {ACCOUNT_COLS} FROM accounts WHERE id = ?1"
    ))
    .bind(account_id)
    .fetch_optional(&mut **tx)
    .await?)
}

pub async fn list_accounts(
    pool: &SqlitePool,
    budget_id: &str,
) -> Result<Vec<AccountWithBalance>, LedgerError> {
    let rows = sqlx::query(&format!(
        "SELECT {ACCOUNT_COLS}, \
         COALESCE((SELECT SUM(t.amount_minor) FROM transactions t \
                   WHERE t.account_id = accounts.id AND t.source_deleted_at IS NULL AND t.pending = 0), 0) AS balance_minor \
         FROM accounts WHERE budget_id = ?1 \
         ORDER BY is_closed ASC, sort_order ASC, name COLLATE NOCASE ASC"
    ))
    .bind(budget_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|r| {
            Ok(AccountWithBalance {
                account: Account {
                    id: r.try_get("id")?,
                    budget_id: r.try_get("budget_id")?,
                    account_type: r.try_get("type")?,
                    name: r.try_get("name")?,
                    mask: r.try_get("mask")?,
                    currency_code: r.try_get("currency_code")?,
                    starting_balance_minor: r.try_get("starting_balance_minor")?,
                    starting_balance_date: r.try_get("starting_balance_date")?,
                    is_closed: r.try_get("is_closed")?,
                    include_in_budget: r.try_get("include_in_budget")?,
                    plaid_account_id: r.try_get("plaid_account_id")?,
                    plaid_item_id: r.try_get("plaid_item_id")?,
                    plaid_balance_current_minor: r.try_get("plaid_balance_current_minor")?,
                    plaid_balance_updated_at: r.try_get("plaid_balance_updated_at")?,
                    sort_order: r.try_get("sort_order")?,
                    created_at: r.try_get("created_at")?,
                    updated_at: r.try_get("updated_at")?,
                },
                balance_minor: r.try_get("balance_minor")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(LedgerError::from)
}

pub async fn create_account_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    input: &CreateAccountInput,
    recorder: &mut Recorder,
) -> Result<Account, LedgerError> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(LedgerError::validation(
            "account name must be 1-100 characters",
        ));
    }
    if !ACCOUNT_TYPES.contains(&input.account_type.as_str()) {
        return Err(LedgerError::validation(format!(
            "invalid account type '{}'",
            input.account_type
        )));
    }
    let (currency_code,): (String,) =
        sqlx::query_as("SELECT currency_code FROM budgets WHERE id = ?1")
            .bind(&input.budget_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| LedgerError::NotFound(format!("budget {}", input.budget_id)))?;

    let include_in_budget = input
        .include_in_budget
        .unwrap_or(input.account_type != "loan");
    let starting_balance_minor = input.starting_balance_minor.unwrap_or(0);
    let starting_balance_date = input
        .starting_balance_date
        .clone()
        .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
    validate_iso_date(&starting_balance_date)?;

    let sort_order = match input.sort_order {
        Some(s) => s,
        None => {
            let m: Option<i64> =
                sqlx::query_scalar("SELECT MAX(sort_order) FROM accounts WHERE budget_id = ?1")
                    .bind(&input.budget_id)
                    .fetch_one(&mut **tx)
                    .await?;
            m.unwrap_or(0) + 10
        }
    };

    let id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO accounts (id, budget_id, type, name, mask, currency_code, starting_balance_minor, starting_balance_date, \
         is_closed, include_in_budget, sort_order, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?10, ?11, ?11)",
    )
    .bind(&id)
    .bind(&input.budget_id)
    .bind(&input.account_type)
    .bind(name)
    .bind(&input.mask)
    .bind(&currency_code)
    .bind(starting_balance_minor)
    .bind(&starting_balance_date)
    .bind(i64::from(include_in_budget))
    .bind(sort_order)
    .bind(&now)
    .execute(&mut **tx)
    .await?;

    if let Some(row) =
        fetch_row_by_pk(tx, TableName::Accounts, &serde_json::json!({"id": id})).await?
    {
        recorder.record_create(TableName::Accounts, row);
    }

    // Opening balance transaction per ACCOUNTING.md §2.2.
    let category_id: Option<String> = if input.account_type == "credit_card" || !include_in_budget {
        None
    } else if is_cash_account_type(&input.account_type) {
        if starting_balance_minor >= 0 {
            Some(
                find_default_income_category_tx(tx, &input.budget_id)
                    .await?
                    .id,
            )
        } else {
            Some(
                find_uncategorized_category_tx(tx, &input.budget_id, recorder)
                    .await?
                    .id,
            )
        }
    } else {
        None
    };

    let txn_id = new_id();
    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, memo, is_cleared, is_reconciled, \
         pending, source, is_opening_balance, category_id, review_status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'Opening Balance', 'Opening Balance', 1, 0, 0, 'manual', 1, ?6, 'ok', ?7, ?7)",
    )
    .bind(&txn_id)
    .bind(&input.budget_id)
    .bind(&id)
    .bind(&starting_balance_date)
    .bind(starting_balance_minor)
    .bind(&category_id)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    if let Some(row) = fetch_row_by_pk(
        tx,
        TableName::Transactions,
        &serde_json::json!({"id": txn_id}),
    )
    .await?
    {
        recorder.record_create(TableName::Transactions, row);
    }

    if input.account_type == "credit_card" && include_in_budget {
        ensure_cc_payment_category_tx(tx, &input.budget_id, &id, name, recorder).await?;
    }

    Ok(get_account_tx(tx, &id).await?.unwrap())
}

pub async fn update_account_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    input: &UpdateAccountInput,
    recorder: &mut Recorder,
) -> Result<Account, LedgerError> {
    let current = get_account_tx(tx, account_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("account {account_id}")))?;
    if let Some(ref n) = input.name {
        if n.trim().is_empty() {
            return Err(LedgerError::validation("account name must not be empty"));
        }
    }
    if let Some(d) = &input.starting_balance_date {
        validate_iso_date(d)?;
    }

    let before = fetch_row_by_pk(
        tx,
        TableName::Accounts,
        &serde_json::json!({"id": account_id}),
    )
    .await?
    .unwrap();

    let new_include_bool = input
        .include_in_budget
        .unwrap_or(current.include_in_budget != 0);

    sqlx::query(
        "UPDATE accounts SET \
         name = COALESCE(?2, name), mask = CASE WHEN ?3 THEN ?4 ELSE mask END, \
         is_closed = COALESCE(?5, is_closed), include_in_budget = COALESCE(?6, include_in_budget), \
         sort_order = COALESCE(?7, sort_order), \
         starting_balance_minor = COALESCE(?8, starting_balance_minor), \
         starting_balance_date = COALESCE(?9, starting_balance_date), \
         updated_at = ?10 \
         WHERE id = ?1",
    )
    .bind(account_id)
    .bind(input.name.as_deref().map(str::trim))
    .bind(input.mask.is_some())
    .bind(&input.mask)
    .bind(input.is_closed.map(i64::from))
    .bind(input.include_in_budget.map(i64::from))
    .bind(input.sort_order)
    .bind(input.starting_balance_minor)
    .bind(&input.starting_balance_date)
    .bind(now_iso())
    .execute(&mut **tx)
    .await?;

    // Keep opening balance transaction in sync with starting_balance_minor/date.
    if input.starting_balance_minor.is_some() || input.starting_balance_date.is_some() {
        let opening: Option<(String, i64, i64)> = sqlx::query_as(
            "SELECT id, is_reconciled, amount_minor FROM transactions WHERE account_id = ?1 AND is_opening_balance = 1 LIMIT 1",
        )
        .bind(account_id)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some((oid, reconciled, old_amount)) = opening {
            if reconciled == 1 {
                return Err(LedgerError::ReconciledLocked(
                    "opening balance transaction is reconciled".into(),
                ));
            }
            let new_amount = input.starting_balance_minor.unwrap_or(old_amount);
            let opening_cat: Option<String> = if current.account_type == "credit_card"
                || !new_include_bool
                || !is_cash_account_type(&current.account_type)
            {
                None
            } else if is_cash_account_type(&current.account_type) {
                if new_amount >= 0 {
                    Some(
                        find_default_income_category_tx(tx, &current.budget_id)
                            .await?
                            .id,
                    )
                } else {
                    Some(
                        find_uncategorized_category_tx(tx, &current.budget_id, recorder)
                            .await?
                            .id,
                    )
                }
            } else {
                None
            };
            let t_before =
                fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": oid}))
                    .await?
                    .unwrap();
            sqlx::query(
                "UPDATE transactions SET amount_minor = ?2, posted_date = COALESCE(?3, posted_date), category_id = ?4, updated_at = ?5 WHERE id = ?1",
            )
            .bind(&oid)
            .bind(new_amount)
            .bind(&input.starting_balance_date)
            .bind(&opening_cat)
            .bind(now_iso())
            .execute(&mut **tx)
            .await?;
            let t_after =
                fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": oid}))
                    .await?
                    .unwrap();
            recorder.record_update(TableName::Transactions, t_before, t_after);
        }
    }

    let after = fetch_row_by_pk(
        tx,
        TableName::Accounts,
        &serde_json::json!({"id": account_id}),
    )
    .await?
    .unwrap();
    if before != after {
        recorder.record_update(TableName::Accounts, before, after);
    }

    let updated = get_account_tx(tx, account_id).await?.unwrap();
    if updated.account_type == "credit_card" && updated.include_in_budget == 1 {
        ensure_cc_payment_category_tx(tx, &updated.budget_id, &updated.id, &updated.name, recorder)
            .await?;
    }
    Ok(updated)
}

pub async fn delete_account_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    account_id: &str,
    recorder: &mut Recorder,
) -> Result<(), LedgerError> {
    get_account_tx(tx, account_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("account {account_id}")))?;
    let non_opening: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE account_id = ?1 AND is_opening_balance = 0 AND source_deleted_at IS NULL",
    )
    .bind(account_id)
    .fetch_one(&mut **tx)
    .await?;
    if non_opening > 0 {
        return Err(LedgerError::validation(
            "account has non-opening transactions; close the account instead of deleting it",
        ));
    }

    let cc_cat_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM categories WHERE account_id = ?1 AND is_credit_card_payment = 1",
    )
    .bind(account_id)
    .fetch_all(&mut **tx)
    .await?;
    for cid in &cc_cat_ids {
        let alloc_rows = crate::db::undo::fetch_allocation_rows_for_category(tx, cid).await?;
        if !alloc_rows.is_empty() {
            recorder.ops.push(InverseOp::DeleteRows {
                table: TableName::BudgetAllocations,
                rows: alloc_rows,
            });
        }
        sqlx::query("DELETE FROM budget_allocations WHERE category_id = ?1")
            .bind(cid)
            .execute(&mut **tx)
            .await?;
        if let Some(crow) =
            fetch_row_by_pk(tx, TableName::Categories, &serde_json::json!({"id": cid})).await?
        {
            sqlx::query("DELETE FROM categories WHERE id = ?1")
                .bind(cid)
                .execute(&mut **tx)
                .await?;
            recorder.record_delete(TableName::Categories, crow);
        }
    }

    // Also remove any allocations referencing categories of this account before account delete cascades.
    sqlx::query("DELETE FROM transaction_splits WHERE transaction_id IN (SELECT id FROM transactions WHERE account_id = ?1)")
        .bind(account_id)
        .execute(&mut **tx)
        .await?;
    let opening_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM transactions WHERE account_id = ?1")
            .bind(account_id)
            .fetch_all(&mut **tx)
            .await?;
    for oid in &opening_ids {
        if let Some(trow) =
            fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": oid})).await?
        {
            recorder.record_delete(TableName::Transactions, trow);
        }
    }
    sqlx::query("DELETE FROM transactions WHERE account_id = ?1")
        .bind(account_id)
        .execute(&mut **tx)
        .await?;

    if let Some(arow) = fetch_row_by_pk(
        tx,
        TableName::Accounts,
        &serde_json::json!({"id": account_id}),
    )
    .await?
    {
        sqlx::query("DELETE FROM accounts WHERE id = ?1")
            .bind(account_id)
            .execute(&mut **tx)
            .await?;
        recorder.record_delete(TableName::Accounts, arow);
    }
    Ok(())
}
