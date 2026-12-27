use sqlx::SqlitePool;

use crate::db::undo::{fetch_row_by_pk, Recorder, TableName};
use crate::ledger::models::{
    Category, CategoryGroup, CategoryTree, CreateCategoryInput, CreateGroupInput,
};
use crate::ledger::{new_id, LedgerError};

pub const UNCATEGORIZED_NAME: &str = "Uncategorized";
pub const DEFAULT_INCOME_CATEGORY_NAME: &str = "Ready to Assign";

pub async fn list_category_tree_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<CategoryTree, LedgerError> {
    let groups = sqlx::query_as::<_, CategoryGroup>(
        "SELECT id, budget_id, name, sort_order, is_archived FROM category_groups \
         WHERE budget_id = ?1 ORDER BY sort_order ASC, name COLLATE NOCASE ASC",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;
    let categories = sqlx::query_as::<_, Category>(
        "SELECT id, budget_id, group_id, name, is_income, is_credit_card_payment, account_id, sort_order, is_archived \
         FROM categories WHERE budget_id = ?1 ORDER BY sort_order ASC, name COLLATE NOCASE ASC",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(CategoryTree { groups, categories })
}

pub async fn get_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    category_id: &str,
) -> Result<Option<Category>, LedgerError> {
    Ok(sqlx::query_as::<_, Category>(
        "SELECT id, budget_id, group_id, name, is_income, is_credit_card_payment, account_id, sort_order, is_archived \
         FROM categories WHERE id = ?1",
    )
    .bind(category_id)
    .fetch_optional(&mut **tx)
    .await?)
}

pub async fn get_group_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    group_id: &str,
) -> Result<Option<CategoryGroup>, LedgerError> {
    Ok(sqlx::query_as::<_, CategoryGroup>(
        "SELECT id, budget_id, name, sort_order, is_archived FROM category_groups WHERE id = ?1",
    )
    .bind(group_id)
    .fetch_optional(&mut **tx)
    .await?)
}

pub async fn find_default_income_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<Category, LedgerError> {
    if let Some(cat) = sqlx::query_as::<_, Category>(
        "SELECT id, budget_id, group_id, name, is_income, is_credit_card_payment, account_id, sort_order, is_archived \
         FROM categories WHERE budget_id = ?1 AND is_income = 1 AND is_credit_card_payment = 0 ORDER BY sort_order ASC LIMIT 1",
    )
    .bind(budget_id)
    .fetch_optional(&mut **tx)
    .await?
    {
        return Ok(cat);
    }
    Err(LedgerError::validation("budget has no income category"))
}

pub async fn find_uncategorized_category_id(
    pool: &sqlx::SqlitePool,
    budget_id: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM categories WHERE budget_id = ?1 AND name = ?2 AND is_income = 0 AND is_credit_card_payment = 0 LIMIT 1",
    )
    .bind(budget_id)
    .bind(UNCATEGORIZED_NAME)
    .fetch_optional(pool)
    .await
}

pub async fn find_uncategorized_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    recorder: &mut Recorder,
) -> Result<Category, LedgerError> {
    if let Some(cat) = sqlx::query_as::<_, Category>(
        "SELECT id, budget_id, group_id, name, is_income, is_credit_card_payment, account_id, sort_order, is_archived \
         FROM categories WHERE budget_id = ?1 AND name = ?2 AND is_income = 0 AND is_credit_card_payment = 0 LIMIT 1",
    )
    .bind(budget_id)
    .bind(UNCATEGORIZED_NAME)
    .fetch_optional(&mut **tx)
    .await?
    {
        return Ok(cat);
    }
    let gid = ensure_group_named_tx(tx, budget_id, "System", 90, recorder).await?;
    insert_category_tx(
        tx,
        budget_id,
        &gid,
        UNCATEGORIZED_NAME,
        false,
        None,
        990,
        recorder,
    )
    .await
}

async fn insert_group_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    name: &str,
    sort_order: i64,
    recorder: &mut Recorder,
) -> Result<CategoryGroup, LedgerError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 100 {
        return Err(LedgerError::validation(
            "group name must be 1-100 characters",
        ));
    }
    let id = new_id();
    sqlx::query("INSERT INTO category_groups (id, budget_id, name, sort_order, is_archived) VALUES (?1, ?2, ?3, ?4, 0)")
        .bind(&id)
        .bind(budget_id)
        .bind(trimmed)
        .bind(sort_order)
        .execute(&mut **tx)
        .await?;
    let row = fetch_row_by_pk(
        tx,
        TableName::CategoryGroups,
        &serde_json::json!({"id": id}),
    )
    .await?
    .unwrap();
    recorder.record_create(TableName::CategoryGroups, row);
    Ok(get_group_tx(tx, &id).await?.unwrap())
}

pub async fn ensure_group_named_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    name: &str,
    sort_order: i64,
    recorder: &mut Recorder,
) -> Result<String, LedgerError> {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM category_groups WHERE budget_id = ?1 AND name = ?2 ORDER BY is_archived ASC, sort_order ASC LIMIT 1",
    )
    .bind(budget_id)
    .bind(name)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    Ok(insert_group_tx(tx, budget_id, name, sort_order, recorder)
        .await?
        .id)
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    group_id: &str,
    name: &str,
    is_income: bool,
    cc_payment_account_id: Option<String>,
    sort_order: i64,
    recorder: &mut Recorder,
) -> Result<Category, LedgerError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 100 {
        return Err(LedgerError::validation(
            "category name must be 1-100 characters",
        ));
    }
    let group = get_group_tx(tx, group_id).await?;
    match group {
        Some(g) if g.budget_id == budget_id => {}
        _ => {
            return Err(LedgerError::validation(
                "category group not found in budget",
            ))
        }
    }

    let (is_cc_payment_flag, account_id) = match cc_payment_account_id {
        Some(aid) => (1i64, Some(aid)),
        None => (0i64, None),
    };
    if is_income && is_cc_payment_flag == 1 {
        return Err(LedgerError::validation(
            "category cannot be both income and credit-card payment",
        ));
    }

    let id = new_id();
    sqlx::query(
        "INSERT INTO categories (id, budget_id, group_id, name, is_income, is_credit_card_payment, account_id, sort_order, is_archived) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
    )
    .bind(&id)
    .bind(budget_id)
    .bind(group_id)
    .bind(trimmed)
    .bind(if is_income { 1 } else { 0 })
    .bind(is_cc_payment_flag)
    .bind(&account_id)
    .bind(sort_order)
    .execute(&mut **tx)
    .await?;
    let row = fetch_row_by_pk(tx, TableName::Categories, &serde_json::json!({"id": id}))
        .await?
        .unwrap();
    recorder.record_create(TableName::Categories, row);
    Ok(get_category_tx(tx, &id).await?.unwrap())
}

pub async fn ensure_cc_payment_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    account_id: &str,
    account_name: &str,
    recorder: &mut Recorder,
) -> Result<Category, LedgerError> {
    let existing = sqlx::query_as::<_, Category>(
        "SELECT id, budget_id, group_id, name, is_income, is_credit_card_payment, account_id, sort_order, is_archived \
         FROM categories WHERE account_id = ?1 AND is_credit_card_payment = 1",
    )
    .bind(account_id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(cat) = existing {
        return Ok(cat);
    }
    let group_id = ensure_group_named_tx(tx, budget_id, "Credit Cards", 80, recorder).await?;
    let name = format!("{} Payment", account_name.trim());
    insert_category_tx(
        tx,
        budget_id,
        &group_id,
        &name,
        false,
        Some(account_id.to_string()),
        0,
        recorder,
    )
    .await
}

pub async fn seed_default_categories_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<(), LedgerError> {
    let mut rec = Recorder::new();
    let mut sort_cat = 0i64;

    let income_gid = insert_group_tx(tx, budget_id, "Income", 0, &mut rec)
        .await?
        .id;
    insert_category_tx(
        tx,
        budget_id,
        &income_gid,
        DEFAULT_INCOME_CATEGORY_NAME,
        true,
        None,
        0,
        &mut rec,
    )
    .await?;

    let essentials = insert_group_tx(tx, budget_id, "Essentials", 10, &mut rec)
        .await?
        .id;
    sort_cat += 10;
    for name in [
        "Groceries",
        "Transportation",
        "Housing",
        "Utilities",
        "Health",
    ] {
        insert_category_tx(
            tx,
            budget_id,
            &essentials,
            name,
            false,
            None,
            sort_cat,
            &mut rec,
        )
        .await?;
        sort_cat += 10;
    }

    let lifestyle = insert_group_tx(tx, budget_id, "Lifestyle", 20, &mut rec)
        .await?
        .id;
    sort_cat = 100;
    for name in [
        "Dining Out",
        "Entertainment",
        "Subscriptions",
        "Personal",
        "Travel",
    ] {
        insert_category_tx(
            tx, budget_id, &lifestyle, name, false, None, sort_cat, &mut rec,
        )
        .await?;
        sort_cat += 10;
    }

    let system = insert_group_tx(tx, budget_id, "System", 90, &mut rec)
        .await?
        .id;
    insert_category_tx(
        tx,
        budget_id,
        &system,
        UNCATEGORIZED_NAME,
        false,
        None,
        999,
        &mut rec,
    )
    .await?;

    Ok(())
}

pub async fn ensure_seed_for_budget(pool: &SqlitePool, budget_id: &str) -> Result<(), LedgerError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories WHERE budget_id = ?1")
        .bind(budget_id)
        .fetch_one(pool)
        .await?;
    if count == 0 {
        let mut tx = pool.begin().await?;
        seed_default_categories_tx(&mut tx, budget_id).await?;
        tx.commit().await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// CRUD operations (transaction-scoped, recorded for undo)
// ---------------------------------------------------------------------------

pub async fn create_group_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    input: &CreateGroupInput,
    recorder: &mut Recorder,
) -> Result<CategoryGroup, LedgerError> {
    let sort = match input.sort_order {
        Some(s) => s,
        None => {
            let max_s: Option<i64> = sqlx::query_scalar(
                "SELECT MAX(sort_order) FROM category_groups WHERE budget_id = ?1",
            )
            .bind(&input.budget_id)
            .fetch_one(&mut **tx)
            .await?;
            max_s.unwrap_or(0) + 10
        }
    };
    insert_group_tx(tx, &input.budget_id, &input.name, sort, recorder).await
}

pub async fn update_group_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    group_id: &str,
    name: Option<String>,
    sort_order: Option<i64>,
    is_archived: Option<bool>,
    recorder: &mut Recorder,
) -> Result<CategoryGroup, LedgerError> {
    let before = fetch_row_by_pk(
        tx,
        TableName::CategoryGroups,
        &serde_json::json!({"id": group_id}),
    )
    .await?
    .ok_or_else(|| LedgerError::NotFound(format!("category group {group_id}")))?;
    if let Some(ref n) = name {
        if n.trim().is_empty() {
            return Err(LedgerError::validation("group name must not be empty"));
        }
    }
    sqlx::query(
        "UPDATE category_groups SET \
         name = COALESCE(?2, name), sort_order = COALESCE(?3, sort_order), is_archived = COALESCE(?4, is_archived) \
         WHERE id = ?1",
    )
    .bind(group_id)
    .bind(name.as_deref().map(str::trim))
    .bind(sort_order)
    .bind(is_archived.map(i64::from))
    .execute(&mut **tx)
    .await?;
    let after = fetch_row_by_pk(
        tx,
        TableName::CategoryGroups,
        &serde_json::json!({"id": group_id}),
    )
    .await?
    .unwrap();
    if before != after {
        recorder.record_update(TableName::CategoryGroups, before, after);
    }
    get_group_tx(tx, group_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(group_id.into()))
}

pub async fn create_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    input: &CreateCategoryInput,
    recorder: &mut Recorder,
) -> Result<Category, LedgerError> {
    let sort = match input.sort_order {
        Some(s) => s,
        None => {
            let max_s: Option<i64> =
                sqlx::query_scalar("SELECT MAX(sort_order) FROM categories WHERE group_id = ?1")
                    .bind(&input.group_id)
                    .fetch_one(&mut **tx)
                    .await?;
            max_s.unwrap_or(0) + 10
        }
    };
    insert_category_tx(
        tx,
        &input.budget_id,
        &input.group_id,
        &input.name,
        input.is_income.unwrap_or(false),
        None,
        sort,
        recorder,
    )
    .await
}

pub async fn update_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    category_id: &str,
    name: Option<String>,
    group_id: Option<String>,
    sort_order: Option<i64>,
    is_archived: Option<bool>,
    recorder: &mut Recorder,
) -> Result<Category, LedgerError> {
    let current = get_category_tx(tx, category_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("category {category_id}")))?;
    if current.is_credit_card_payment == 1
        && (name.is_some() || group_id.is_some() || is_archived == Some(true))
    {
        return Err(LedgerError::validation(
            "credit-card payment categories are system-managed and cannot be renamed, moved, or archived",
        ));
    }
    if current.name == UNCATEGORIZED_NAME
        && current.is_income == 0
        && current.is_credit_card_payment == 0
        && (name.is_some() || group_id.is_some() || is_archived == Some(true))
    {
        return Err(LedgerError::validation(
            "the built-in Uncategorized category is a system category and cannot be renamed, moved, or archived",
        ));
    }
    if let Some(ref gid) = group_id {
        let grp = get_group_tx(tx, gid)
            .await?
            .filter(|g| g.budget_id == current.budget_id);
        if grp.is_none() {
            return Err(LedgerError::validation(
                "target category group not found in budget",
            ));
        }
    }
    if name.as_deref().is_some_and(|n| n.trim().is_empty()) {
        return Err(LedgerError::validation("category name must not be empty"));
    }
    let before = fetch_row_by_pk(
        tx,
        TableName::Categories,
        &serde_json::json!({"id": category_id}),
    )
    .await?
    .unwrap();
    sqlx::query(
        "UPDATE categories SET name = COALESCE(?2, name), group_id = COALESCE(?3, group_id), \
         sort_order = COALESCE(?4, sort_order), is_archived = COALESCE(?5, is_archived) WHERE id = ?1",
    )
    .bind(category_id)
    .bind(name.as_deref().map(str::trim))
    .bind(&group_id)
    .bind(sort_order)
    .bind(is_archived.map(i64::from))
    .execute(&mut **tx)
    .await?;
    let after = fetch_row_by_pk(
        tx,
        TableName::Categories,
        &serde_json::json!({"id": category_id}),
    )
    .await?
    .unwrap();
    if before != after {
        recorder.record_update(TableName::Categories, before, after);
    }
    get_category_tx(tx, category_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(category_id.into()))
}

pub async fn delete_category_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    category_id: &str,
    recorder: &mut Recorder,
) -> Result<(), LedgerError> {
    let current = get_category_tx(tx, category_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("category {category_id}")))?;
    if current.is_credit_card_payment == 1 {
        return Err(LedgerError::validation(
            "cannot delete a credit-card payment category",
        ));
    }
    if current.name == UNCATEGORIZED_NAME {
        return Err(LedgerError::validation(
            "the built-in Uncategorized category is a system category and cannot be deleted, renamed, or archived",
        ));
    }
    let usage: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM transactions WHERE category_id = ?1 AND source_deleted_at IS NULL) + \
         (SELECT COUNT(*) FROM transaction_splits s JOIN transactions t ON t.id = s.transaction_id WHERE s.category_id = ?1 AND t.source_deleted_at IS NULL)",
    )
    .bind(category_id)
    .fetch_one(&mut **tx)
    .await?;
    if usage > 0 {
        return Err(LedgerError::validation(
            "category is used by transactions; archive it instead of deleting",
        ));
    }
    // Remaining category references belong only to soft-deleted (tombstoned) transactions/splits.
    // Detach them (with undo records) so the NO ACTION foreign keys allow deleting the category.
    let ref_txn_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM transactions WHERE category_id = ?1 AND source_deleted_at IS NOT NULL",
    )
    .bind(category_id)
    .fetch_all(&mut **tx)
    .await?;
    for tid in &ref_txn_ids {
        if let Some(before) =
            fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid})).await?
        {
            sqlx::query("UPDATE transactions SET category_id = NULL WHERE id = ?1")
                .bind(tid)
                .execute(&mut **tx)
                .await?;
            if let Some(after) =
                fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid}))
                    .await?
            {
                recorder.record_update(TableName::Transactions, before, after);
            }
        }
    }
    let ref_split_ids: Vec<String> = sqlx::query_scalar(
        "SELECT s.id FROM transaction_splits s JOIN transactions t ON t.id = s.transaction_id WHERE s.category_id = ?1 AND t.source_deleted_at IS NOT NULL",
    )
    .bind(category_id)
    .fetch_all(&mut **tx)
    .await?;
    for sid in &ref_split_ids {
        if let Some(before) = fetch_row_by_pk(
            tx,
            TableName::TransactionSplits,
            &serde_json::json!({"id": sid}),
        )
        .await?
        {
            sqlx::query("UPDATE transaction_splits SET category_id = NULL WHERE id = ?1")
                .bind(sid)
                .execute(&mut **tx)
                .await?;
            if let Some(after) = fetch_row_by_pk(
                tx,
                TableName::TransactionSplits,
                &serde_json::json!({"id": sid}),
            )
            .await?
            {
                recorder.record_update(TableName::TransactionSplits, before, after);
            }
        }
    }
    let alloc_rows = crate::db::undo::fetch_allocation_rows_for_category(tx, category_id).await?;
    if !alloc_rows.is_empty() {
        sqlx::query("DELETE FROM budget_allocations WHERE category_id = ?1")
            .bind(category_id)
            .execute(&mut **tx)
            .await?;
        recorder.ops.push(crate::db::undo::InverseOp::DeleteRows {
            table: TableName::BudgetAllocations,
            rows: alloc_rows,
        });
    }
    let row = fetch_row_by_pk(
        tx,
        TableName::Categories,
        &serde_json::json!({"id": category_id}),
    )
    .await?
    .unwrap();
    sqlx::query("DELETE FROM categories WHERE id = ?1")
        .bind(category_id)
        .execute(&mut **tx)
        .await?;
    recorder.record_delete(TableName::Categories, row);
    Ok(())
}
