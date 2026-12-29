//! Single-source table definitions (columns, primary keys, FK depth) shared by
//! undo snapshots, full-JSON backup/restore, and SQL column-list constants.
//!
//! Each table is declared once via [`define_table!`], which emits both the
//! `TableDef` (slice of column names) and a comma-separated SQL column string
//! (`*_COLS`) so the two can never drift.

#[derive(Debug, Clone, Copy)]
pub struct TableDef {
    pub table: &'static str,
    pub cols: &'static [&'static str],
    pub pks: &'static [&'static str],
    pub fk_depth: u8,
}

/// Joins the given string literals with `", "` at compile time.
macro_rules! join_cols {
    ($first:literal $(, $rest:literal)*) => {
        concat!($first $(, ", ", $rest)*)
    };
}

macro_rules! define_table {
    (
        $def:ident, $cols_str:ident, $table:literal, $fk_depth:expr, $pks:expr,
        [$($col:literal),+ $(,)?]
    ) => {
        pub const $def: TableDef = TableDef {
            table: $table,
            cols: &[$($col),+],
            pks: $pks,
            fk_depth: $fk_depth,
        };
        pub const $cols_str: &str = join_cols!($($col),+);
    };
}

define_table!(
    BUDGETS,
    BUDGETS_COLS,
    "budgets",
    0,
    &["id"],
    [
        "id",
        "name",
        "currency_code",
        "created_at",
        "settings_json",
        "revision",
        "epoch_month",
    ]
);

define_table!(
    ACCOUNTS,
    ACCOUNTS_COLS,
    "accounts",
    0,
    &["id"],
    [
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
    ]
);

define_table!(
    CATEGORY_GROUPS,
    CATEGORY_GROUPS_COLS,
    "category_groups",
    0,
    &["id"],
    ["id", "budget_id", "name", "sort_order", "is_archived"]
);

define_table!(
    CATEGORIES,
    CATEGORIES_COLS,
    "categories",
    1,
    &["id"],
    [
        "id",
        "budget_id",
        "group_id",
        "name",
        "is_income",
        "is_credit_card_payment",
        "account_id",
        "sort_order",
        "is_archived",
    ]
);

define_table!(
    PAYEES,
    PAYEES_COLS,
    "payees",
    1,
    &["id"],
    [
        "id",
        "budget_id",
        "display_name",
        "normalized_name",
        "default_category_id",
    ]
);

define_table!(
    TRANSACTIONS,
    TRANSACTIONS_COLS,
    "transactions",
    2,
    &["id"],
    [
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
    ]
);

define_table!(
    TRANSACTION_SPLITS,
    TRANSACTION_SPLITS_COLS,
    "transaction_splits",
    3,
    &["id"],
    [
        "id",
        "transaction_id",
        "category_id",
        "amount_minor",
        "memo",
        "sort_order",
    ]
);

define_table!(
    BUDGET_MONTHS,
    BUDGET_MONTHS_COLS,
    "budget_months",
    1,
    &["id"],
    ["id", "budget_id", "month", "income_held_minor", "notes"]
);

define_table!(
    BUDGET_ALLOCATIONS,
    BUDGET_ALLOCATIONS_COLS,
    "budget_allocations",
    2,
    &["budget_month_id", "category_id"],
    ["budget_month_id", "category_id", "budgeted_minor"]
);

define_table!(
    RULES,
    RULES_COLS,
    "rules",
    1,
    &["id"],
    [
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
    ]
);

define_table!(
    MERCHANT_MEMORY,
    MERCHANT_MEMORY_COLS,
    "merchant_memory",
    2,
    &["id"],
    [
        "id",
        "budget_id",
        "normalized_payee",
        "category_id",
        "confirmed_count",
        "last_used_at",
        "created_at",
    ]
);

define_table!(
    PLAID_ACCOUNTS,
    PLAID_ACCOUNTS_COLS,
    "plaid_accounts",
    1,
    &["plaid_account_id"],
    [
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
    ]
);

define_table!(
    SAVINGS_GOALS,
    SAVINGS_GOALS_COLS,
    "savings_goals",
    1,
    &["id"],
    [
        "id",
        "budget_id",
        "category_id",
        "name",
        "target_minor",
        "target_date",
        "is_archived",
        "created_at",
        "updated_at",
    ]
);

/// Tables included in full-JSON backups, in stable export/import order.
pub const BACKED_UP_TABLES: &[TableDef] = &[
    ACCOUNTS,
    CATEGORY_GROUPS,
    CATEGORIES,
    PAYEES,
    TRANSACTIONS,
    TRANSACTION_SPLITS,
    BUDGET_MONTHS,
    BUDGET_ALLOCATIONS,
    RULES,
    MERCHANT_MEMORY,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::undo::TableName;
    use crate::db::Db;
    use sqlx::Row;

    async fn pragma_columns(db: &Db, table: &str) -> anyhow::Result<(Vec<String>, Vec<String>)> {
        let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(db.pool())
            .await?;
        let mut cols = Vec::new();
        let mut pks: Vec<(i64, String)> = Vec::new();
        for row in &rows {
            let name: String = row.try_get("name")?;
            let pk: i64 = row.try_get("pk")?;
            cols.push(name.clone());
            if pk > 0 {
                pks.push((pk, name));
            }
        }
        pks.sort_by_key(|(ord, _)| *ord);
        Ok((cols, pks.into_iter().map(|(_, name)| name).collect()))
    }

    #[tokio::test]
    async fn table_defs_match_migrated_schema() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = Db::open_at(&tmp.path().join("budget.db")).await?;

        for table in TableName::ALL {
            let (db_cols, db_pks) = pragma_columns(&db, table.as_str()).await?;
            let expected_cols: Vec<String> =
                table.all_cols().iter().map(|c| (*c).to_string()).collect();
            assert_eq!(
                db_cols,
                expected_cols,
                "column drift for table {}",
                table.as_str()
            );
            let expected_pks: Vec<String> =
                table.pk_cols().iter().map(|c| (*c).to_string()).collect();
            assert_eq!(
                db_pks,
                expected_pks,
                "primary-key drift for table {}",
                table.as_str()
            );
        }

        for def in BACKED_UP_TABLES {
            let (db_cols, _) = pragma_columns(&db, def.table).await?;
            let expected_cols: Vec<String> = def.cols.iter().map(|c| (*c).to_string()).collect();
            assert_eq!(
                db_cols, expected_cols,
                "backup column drift for table {}",
                def.table
            );
        }

        db.close().await;
        Ok(())
    }
}
