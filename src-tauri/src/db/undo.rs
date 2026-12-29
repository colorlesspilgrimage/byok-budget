//! Row-level inverse patch recording and deterministic undo execution.
//!
//! Every ledger/budget mutation runs inside one SQLite transaction together with:
//! - domain writes,
//! - `Recorder` inverse ops accumulated in forward application order,
//! - `budgets.revision` increment,
//! - `change_batches` insert.
//!
//! Undo replays `inverse_json` in reverse order (children/parents ordered by FK depth)
//! inside a single SQLite transaction, validating optimistic `after` snapshots so a
//! stale batch cannot clobber newer user edits.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{sqlite::SqliteRow, FromRow, SqlitePool};

use crate::ledger::{new_id, now_iso, LedgerError};

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ChangeBatch {
    pub id: String,
    pub budget_id: String,
    pub description: String,
    pub source: String,
    #[serde(skip_serializing, default)]
    pub inverse_json: String,
    pub applied_at: String,
    pub undone_at: Option<String>,
    pub base_revision: i64,
    pub applied_revision: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TableName {
    Budgets,
    Accounts,
    CategoryGroups,
    Categories,
    Payees,
    Transactions,
    TransactionSplits,
    BudgetMonths,
    BudgetAllocations,
    Rules,
    MerchantMemory,
    PlaidAccounts,
}

impl TableName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Budgets => "budgets",
            Self::Accounts => "accounts",
            Self::CategoryGroups => "category_groups",
            Self::Categories => "categories",
            Self::Payees => "payees",
            Self::Transactions => "transactions",
            Self::TransactionSplits => "transaction_splits",
            Self::BudgetMonths => "budget_months",
            Self::BudgetAllocations => "budget_allocations",
            Self::Rules => "rules",
            Self::MerchantMemory => "merchant_memory",
            Self::PlaidAccounts => "plaid_accounts",
        }
    }

    pub fn pk_cols(self) -> &'static [&'static str] {
        match self {
            Self::BudgetAllocations => &["budget_month_id", "category_id"],
            Self::PlaidAccounts => &["plaid_account_id"],
            _ => &["id"],
        }
    }

    /// Foreign-key insertion order depth: parents have smaller depth than children.
    fn fk_depth(self) -> usize {
        match self {
            Self::Budgets | Self::Accounts | Self::CategoryGroups => 0,
            Self::Payees
            | Self::Categories
            | Self::BudgetMonths
            | Self::Rules
            | Self::PlaidAccounts => 1,
            Self::Transactions | Self::BudgetAllocations | Self::MerchantMemory => 2,
            Self::TransactionSplits => 3,
        }
    }

    pub fn all_cols(self) -> &'static [&'static str] {
        match self {
            Self::Budgets => &[
                "id",
                "name",
                "currency_code",
                "created_at",
                "settings_json",
                "revision",
                "epoch_month",
            ],
            Self::Accounts => &[
                "id",
                "budget_id",
                "type",
                "name",
                "mask",
                "currency_code",
                "starting_balance_minor",
                "starting_balance_date",
                "is_closed",
                "include_in_budget",
                "plaid_account_id",
                "plaid_item_id",
                "plaid_balance_current_minor",
                "plaid_balance_updated_at",
                "sort_order",
                "created_at",
                "updated_at",
            ],
            Self::CategoryGroups => &["id", "budget_id", "name", "sort_order", "is_archived"],
            Self::Categories => &[
                "id",
                "budget_id",
                "group_id",
                "name",
                "is_income",
                "is_credit_card_payment",
                "account_id",
                "sort_order",
                "is_archived",
            ],
            Self::Payees => &[
                "id",
                "budget_id",
                "display_name",
                "normalized_name",
                "default_category_id",
            ],
            Self::Transactions => &[
                "id",
                "budget_id",
                "account_id",
                "posted_date",
                "amount_minor",
                "payee_id",
                "raw_payee",
                "normalized_payee",
                "memo",
                "is_cleared",
                "is_reconciled",
                "pending",
                "source",
                "is_opening_balance",
                "external_id",
                "pending_transaction_id",
                "import_hash",
                "import_batch_id",
                "transfer_pair_id",
                "category_id",
                "plaid_pfc_primary",
                "plaid_pfc_detailed",
                "user_edited_fields_json",
                "source_deleted_at",
                "review_status",
                "suggested_category_id",
                "suggested_payee",
                "ai_confidence",
                "ai_dismissed",
                "ai_suggested_at",
                "created_at",
                "updated_at",
            ],
            Self::TransactionSplits => &[
                "id",
                "transaction_id",
                "category_id",
                "amount_minor",
                "memo",
                "sort_order",
            ],
            Self::BudgetMonths => &["id", "budget_id", "month", "income_held_minor", "notes"],
            Self::BudgetAllocations => &["budget_month_id", "category_id", "budgeted_minor"],
            Self::Rules => &[
                "id",
                "budget_id",
                "priority",
                "name",
                "conditions_json",
                "actions_json",
                "enabled",
                "source",
                "hit_count",
                "created_at",
                "updated_at",
            ],
            Self::MerchantMemory => &[
                "id",
                "budget_id",
                "normalized_payee",
                "category_id",
                "confirmed_count",
                "last_used_at",
                "created_at",
            ],
            Self::PlaidAccounts => &[
                "plaid_account_id",
                "item_id",
                "name",
                "official_name",
                "mask",
                "type",
                "subtype",
                "current_balance_minor",
                "available_balance_minor",
                "iso_currency_code",
                "linked_local_account_id",
                "tracking_mode",
                "updated_at",
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum InverseOp {
    /// Forward created these rows; undo deletes them.
    CreateRows { table: TableName, rows: Vec<Value> },
    /// Forward deleted these full rows; undo re-inserts them.
    DeleteRows { table: TableName, rows: Vec<Value> },
    /// Forward updated rows; undo restores `before` fields after checking `after` fields.
    UpdateRows {
        table: TableName,
        before: Vec<Value>,
        after: Vec<Value>,
    },
}

#[derive(Debug, Default)]
pub struct Recorder {
    pub ops: Vec<InverseOp>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn record_create(&mut self, table: TableName, row: Value) {
        self.ops.push(InverseOp::CreateRows {
            table,
            rows: vec![row],
        });
    }

    pub fn record_delete(&mut self, table: TableName, row: Value) {
        self.ops.push(InverseOp::DeleteRows {
            table,
            rows: vec![row],
        });
    }

    pub fn record_update(&mut self, table: TableName, before: Value, after: Value) {
        self.ops.push(InverseOp::UpdateRows {
            table,
            before: vec![before],
            after: vec![after],
        });
    }
}

fn row_to_json(row: &SqliteRow, table: TableName) -> Result<Value, sqlx::Error> {
    crate::db::sqlite_row_to_json(row, table.all_cols())
}

fn pk_where_sql(table: TableName) -> String {
    table
        .pk_cols()
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", i + 1))
        .collect::<Vec<_>>()
        .join(" AND ")
}

pub async fn fetch_row_by_pk(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: TableName,
    row_like: &Value,
) -> Result<Option<Value>, LedgerError> {
    let pks = table.pk_cols();
    let where_sql = pk_where_sql(table);
    let sql = format!("SELECT * FROM {} WHERE {where_sql}", table.as_str());
    let mut q = sqlx::query(&sql);
    for pk in pks {
        q = bind_value(q, row_like.get(pk).unwrap_or(&Value::Null));
    }
    let row = q.fetch_optional(&mut **tx).await?;
    row.as_ref()
        .map(|r| row_to_json(r, table))
        .transpose()
        .map_err(LedgerError::from)
}

pub async fn fetch_rows_by_ids(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: TableName,
    ids: &[String],
) -> Result<Vec<Value>, LedgerError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    if table.pk_cols() != ["id"] {
        let mut out = Vec::new();
        for id in ids {
            if let Some(v) = fetch_row_by_pk(tx, table, &serde_json::json!({ "id": id })).await? {
                out.push(v);
            }
        }
        return Ok(out);
    }
    // Chunked IN (...) lookups avoid N round-trips and stay under SQLite's 999 bind limit.
    let mut by_id: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    for chunk in ids.chunks(900) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT * FROM {} WHERE id IN ({placeholders})",
            table.as_str()
        );
        let mut q = sqlx::query(&sql);
        for id in chunk {
            q = q.bind(id);
        }
        for row in q.fetch_all(&mut **tx).await? {
            let val = row_to_json(&row, table)?;
            if let Some(id) = val.get("id").and_then(Value::as_str) {
                by_id.insert(id.to_string(), val);
            }
        }
    }
    Ok(ids.iter().filter_map(|id| by_id.get(id).cloned()).collect())
}

pub async fn fetch_allocation_rows_for_category(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    category_id: &str,
) -> Result<Vec<Value>, LedgerError> {
    let rows = sqlx::query("SELECT * FROM budget_allocations WHERE category_id = ?1")
        .bind(category_id)
        .fetch_all(&mut **tx)
        .await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(row_to_json(r, TableName::BudgetAllocations)?);
    }
    Ok(out)
}

pub async fn fetch_splits_for_txns(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    txn_ids: &[String],
) -> Result<Vec<Value>, LedgerError> {
    if txn_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for tid in txn_ids {
        let rows = sqlx::query("SELECT * FROM transaction_splits WHERE transaction_id = ?1 ORDER BY sort_order ASC, id ASC")
            .bind(tid)
            .fetch_all(&mut **tx)
            .await?;
        for r in &rows {
            out.push(row_to_json(r, TableName::TransactionSplits)?);
        }
    }
    Ok(out)
}

fn bind_value<'q>(
    q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>,
    val: &'q Value,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    match val {
        Value::Null => q.bind(None::<i64>),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                q.bind(i)
            } else {
                q.bind(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => q.bind(s.clone()),
        other => q.bind(other.to_string()),
    }
}

async fn insert_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: TableName,
    row: &Value,
) -> Result<(), LedgerError> {
    let cols = table.all_cols();
    let col_list = cols.join(", ");
    let placeholders = (1..=cols.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO {} ({col_list}) VALUES ({placeholders})",
        table.as_str()
    );
    let mut q = sqlx::query(&sql);
    for c in cols {
        q = bind_value(q, row.get(c).unwrap_or(&Value::Null));
    }
    q.execute(&mut **tx).await?;
    Ok(())
}

async fn delete_by_pk(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: TableName,
    row: &Value,
) -> Result<(), LedgerError> {
    let pks = table.pk_cols();
    let where_sql = pk_where_sql(table);
    let sql = format!("DELETE FROM {} WHERE {where_sql}", table.as_str());
    let mut q = sqlx::query(&sql);
    for pk in pks {
        q = bind_value(q, row.get(pk).unwrap_or(&Value::Null));
    }
    q.execute(&mut **tx).await?;
    Ok(())
}

async fn update_fields(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: TableName,
    before: &Value,
    pk_source: &Value,
) -> Result<u64, LedgerError> {
    let pks = table.pk_cols();
    let mut static_sets: Vec<&'static str> = Vec::new();
    for &col in table.all_cols() {
        if !pks.contains(&col) {
            if let Some(obj) = before.as_object() {
                if obj.contains_key(col) {
                    static_sets.push(col);
                }
            }
        }
    }
    let sets = static_sets
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let offset = static_sets.len();
    let where_sql = pks
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", offset + i + 1))
        .collect::<Vec<_>>()
        .join(" AND ");
    let sql = format!("UPDATE {} SET {sets} WHERE {where_sql}", table.as_str());
    let mut q = sqlx::query(&sql);
    for c in &static_sets {
        q = bind_value(q, before.get(c).unwrap_or(&Value::Null));
    }
    for pk in pks {
        q = bind_value(q, pk_source.get(pk).unwrap_or(&Value::Null));
    }
    Ok(q.execute(&mut **tx).await?.rows_affected())
}

fn field_matches(current: &Value, expected: &Value) -> bool {
    if let Some(exp_obj) = expected.as_object() {
        for (k, v) in exp_obj {
            if current.get(k).unwrap_or(&Value::Null) != v {
                return false;
            }
        }
    }
    true
}

async fn apply_undo_op(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    op: &InverseOp,
) -> Result<(), LedgerError> {
    match op {
        InverseOp::CreateRows { table, rows } => {
            for row in rows.iter().rev() {
                let current = fetch_row_by_pk(tx, *table, row).await?.ok_or_else(|| {
                    LedgerError::UndoConflict(format!(
                        "created row in {} was already removed or altered",
                        table.as_str()
                    ))
                })?;
                if &current != row {
                    return Err(LedgerError::UndoConflict(format!(
                        "row in {} was modified after this action; undo newer actions first",
                        table.as_str()
                    )));
                }
                delete_by_pk(tx, *table, row).await?;
            }
        }
        InverseOp::DeleteRows { table, rows } => {
            for row in rows {
                let existing = fetch_row_by_pk(tx, *table, row).await?;
                if existing.is_some() {
                    return Err(LedgerError::UndoConflict(format!(
                        "row already exists in {} during undo",
                        table.as_str()
                    )));
                }
                insert_row(tx, *table, row).await?;
            }
        }
        InverseOp::UpdateRows {
            table,
            before,
            after,
        } => {
            for (b, a) in before.iter().zip(after.iter()) {
                let current = fetch_row_by_pk(tx, *table, a).await?.ok_or_else(|| {
                    LedgerError::UndoConflict(format!("row missing in {}", table.as_str()))
                })?;
                if !field_matches(&current, a) {
                    return Err(LedgerError::UndoConflict(format!(
                        "row in {} was modified since this action",
                        table.as_str()
                    )));
                }
                update_fields(tx, *table, b, a).await?;
            }
        }
    }
    Ok(())
}

pub async fn apply_inverse_json(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    inverse_json: &str,
) -> Result<(), LedgerError> {
    let mut ops: Vec<InverseOp> = serde_json::from_str(inverse_json)
        .map_err(|e| LedgerError::validation(format!("invalid inverse_json: {e}")))?;

    // Apply inverse ops in reverse chronological order, with a stable FK-safe parent-before-child
    // ordering for insert (DeleteRows) and parent-after-child deletion handled via FK cascade/ordering.
    ops.reverse();
    // Stable sort by fk_depth only within contiguous groups is insufficient when forward sequence
    // interleaved tables; do a full stable sort by dependency depth for restores, while preserving
    // reverse chronological order inside each table depth. To keep mixed dependency direction safe
    // (e.g. txn deleted before txn splits re-inserted), we order: restores (DeleteRows) ascending by
    // fk_depth first, then updates, then creates (deletions) descending by fk_depth.
    let mut restores: Vec<(usize, InverseOp)> = Vec::new();
    let mut updates: Vec<InverseOp> = Vec::new();
    let mut deletes: Vec<InverseOp> = Vec::new();
    for op in ops.into_iter() {
        match op {
            InverseOp::DeleteRows { table, .. } => restores.push((table.fk_depth(), op)),
            InverseOp::UpdateRows { .. } => updates.push(op),
            InverseOp::CreateRows { .. } => deletes.push(op),
        }
    }
    restores.sort_by_key(|(d, _)| *d);

    // Guard against silent cascade loss: deleting an account created by this same batch would
    // cascade-delete any transactions attached to it that this batch did NOT create. Only
    // transactions being deleted by this inverse batch itself are allowed to disappear with it.
    let deleting_txn_ids: std::collections::HashSet<String> = deletes
        .iter()
        .filter_map(|op| match op {
            InverseOp::CreateRows {
                table: TableName::Transactions,
                rows,
            } => Some(
                rows.iter()
                    .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_string)),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    for op in &deletes {
        if let InverseOp::CreateRows {
            table: TableName::Accounts,
            rows,
        } = op
        {
            for row in rows {
                let Some(account_id) = row.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let existing_txn_ids: Vec<String> =
                    sqlx::query_scalar("SELECT id FROM transactions WHERE account_id = ?1")
                        .bind(account_id)
                        .fetch_all(&mut **tx)
                        .await?;
                if let Some(unrecorded) = existing_txn_ids
                    .iter()
                    .find(|id| !deleting_txn_ids.contains(id.as_str()))
                {
                    return Err(LedgerError::UndoConflict(format!(
                        "account {account_id} has transaction {unrecorded} not created by this action; undo newer actions first"
                    )));
                }
            }
        }
    }

    for (_, op) in restores {
        apply_undo_op(tx, &op).await?;
    }
    for op in &updates {
        apply_undo_op(tx, op).await?;
    }
    for op in &deletes {
        apply_undo_op(tx, op).await?;
    }
    Ok(())
}

/// Persist the inverse change batch (if non-empty) in the current transaction.
/// Call before committing any ledger/budget mutation transaction.
pub async fn finish_budget_mutation_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    description: &str,
    source: &str,
    recorder: Recorder,
) -> Result<Option<ChangeBatch>, LedgerError> {
    insert_change_batch(tx, budget_id, description, source, recorder, true).await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    pub undone_batch_id: String,
    pub budget_id: String,
    pub description: String,
    pub revision: i64,
}

pub async fn insert_change_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    description: &str,
    source: &str,
    recorder: Recorder,
    bump_revision: bool,
) -> Result<Option<ChangeBatch>, LedgerError> {
    if recorder.is_empty() {
        return Ok(None);
    }
    let inverse_json = serde_json::to_string(&recorder.ops)
        .map_err(|e| LedgerError::validation(format!("serialize inverse ops: {e}")))?;
    let id = new_id();
    let now = now_iso();
    let base_revision: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(budget_id)
        .fetch_one(&mut **tx)
        .await?;
    let applied_revision = if bump_revision {
        base_revision + 1
    } else {
        base_revision
    };
    if bump_revision {
        sqlx::query("UPDATE budgets SET revision = ?2 WHERE id = ?1")
            .bind(budget_id)
            .bind(applied_revision)
            .execute(&mut **tx)
            .await?;
    }
    sqlx::query(
        "INSERT INTO change_batches (id, budget_id, description, source, inverse_json, applied_at, undone_at, base_revision, applied_revision) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8)",
    )
    .bind(&id)
    .bind(budget_id)
    .bind(description)
    .bind(source)
    .bind(&inverse_json)
    .bind(&now)
    .bind(base_revision)
    .bind(applied_revision)
    .execute(&mut **tx)
    .await?;
    Ok(Some(ChangeBatch {
        id,
        budget_id: budget_id.to_string(),
        description: description.to_string(),
        source: source.to_string(),
        inverse_json,
        applied_at: now,
        undone_at: None,
        base_revision,
        applied_revision,
    }))
}

pub async fn list_change_batches(
    pool: &SqlitePool,
    budget_id: &str,
    limit: i64,
) -> Result<Vec<ChangeBatch>, LedgerError> {
    let limit = limit.clamp(1, 500);
    let rows = sqlx::query_as::<_, ChangeBatch>(
        "SELECT id, budget_id, description, source, '' AS inverse_json, applied_at, undone_at, base_revision, applied_revision \
         FROM change_batches WHERE budget_id = ?1 ORDER BY applied_revision DESC, applied_at DESC, rowid DESC LIMIT ?2",
    )
    .bind(budget_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn get_budget_revision(pool: &SqlitePool, budget_id: &str) -> Result<i64, LedgerError> {
    Ok(
        sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
            .bind(budget_id)
            .fetch_one(pool)
            .await?,
    )
}

/// Execute undo of a specific batch inside the current transaction.
pub async fn undo_batch_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    batch_id: &str,
) -> Result<UndoResult, LedgerError> {
    let batch = sqlx::query_as::<_, ChangeBatch>(
        "SELECT id, budget_id, description, source, inverse_json, applied_at, undone_at, base_revision, applied_revision \
         FROM change_batches WHERE id = ?1",
    )
    .bind(batch_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| LedgerError::NotFound(format!("change batch {batch_id}")))?;

    if batch.undone_at.is_some() {
        return Err(LedgerError::validation("change batch was already undone"));
    }

    apply_inverse_json(tx, &batch.inverse_json).await?;

    let now = now_iso();
    sqlx::query("UPDATE change_batches SET undone_at = ?2 WHERE id = ?1")
        .bind(batch_id)
        .bind(&now)
        .execute(&mut **tx)
        .await?;

    let revision: i64 = sqlx::query_scalar(
        "UPDATE budgets SET revision = revision + 1 WHERE id = ?1 RETURNING revision",
    )
    .bind(&batch.budget_id)
    .fetch_one(&mut **tx)
    .await?;

    Ok(UndoResult {
        undone_batch_id: batch.id,
        budget_id: batch.budget_id,
        description: batch.description,
        revision,
    })
}
