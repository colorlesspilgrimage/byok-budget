use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub budget_id: String,
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    pub account_type: String,
    pub name: String,
    pub mask: Option<String>,
    pub currency_code: String,
    pub starting_balance_minor: i64,
    pub starting_balance_date: String,
    pub is_closed: i64,
    pub include_in_budget: i64,
    pub plaid_account_id: Option<String>,
    pub plaid_item_id: Option<String>,
    pub plaid_balance_current_minor: Option<i64>,
    pub plaid_balance_updated_at: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

pub const ACCOUNT_COLS: &str = "id, budget_id, type, name, mask, currency_code, starting_balance_minor, starting_balance_date, is_closed, include_in_budget, plaid_account_id, plaid_item_id, plaid_balance_current_minor, plaid_balance_updated_at, sort_order, created_at, updated_at";

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AccountWithBalance {
    #[serde(flatten)]
    #[sqlx(flatten)]
    pub account: Account,
    pub balance_minor: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAccountInput {
    pub budget_id: String,
    #[serde(rename = "type")]
    pub account_type: String,
    pub name: String,
    pub mask: Option<String>,
    pub starting_balance_minor: Option<i64>,
    pub starting_balance_date: Option<String>,
    pub include_in_budget: Option<bool>,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAccountInput {
    pub name: Option<String>,
    pub mask: Option<String>,
    pub is_closed: Option<bool>,
    pub include_in_budget: Option<bool>,
    pub sort_order: Option<i64>,
    pub starting_balance_minor: Option<i64>,
    pub starting_balance_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct CategoryGroup {
    pub id: String,
    pub budget_id: String,
    pub name: String,
    pub sort_order: i64,
    pub is_archived: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub budget_id: String,
    pub group_id: String,
    pub name: String,
    pub is_income: i64,
    pub is_credit_card_payment: i64,
    pub account_id: Option<String>,
    pub sort_order: i64,
    pub is_archived: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryTree {
    pub groups: Vec<CategoryGroup>,
    pub categories: Vec<Category>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateGroupInput {
    pub budget_id: String,
    pub name: String,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCategoryInput {
    pub budget_id: String,
    pub group_id: String,
    pub name: String,
    pub is_income: Option<bool>,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Payee {
    pub id: String,
    pub budget_id: String,
    pub display_name: String,
    pub normalized_name: String,
    pub default_category_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TransactionSplit {
    pub id: String,
    pub transaction_id: String,
    pub category_id: Option<String>,
    pub amount_minor: i64,
    pub memo: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TransactionRow {
    pub id: String,
    pub budget_id: String,
    pub account_id: String,
    pub posted_date: String,
    pub amount_minor: i64,
    pub payee_id: Option<String>,
    pub raw_payee: String,
    pub normalized_payee: Option<String>,
    pub memo: String,
    pub is_cleared: i64,
    pub is_reconciled: i64,
    pub pending: i64,
    pub source: String,
    pub is_opening_balance: i64,
    pub external_id: Option<String>,
    pub pending_transaction_id: Option<String>,
    pub import_hash: Option<String>,
    pub import_batch_id: Option<String>,
    pub transfer_pair_id: Option<String>,
    pub category_id: Option<String>,
    pub plaid_pfc_primary: Option<String>,
    pub plaid_pfc_detailed: Option<String>,
    pub user_edited_fields_json: String,
    pub source_deleted_at: Option<String>,
    pub review_status: String,
    pub suggested_category_id: Option<String>,
    pub suggested_payee: Option<String>,
    pub ai_confidence: Option<f64>,
    pub ai_dismissed: i64,
    pub ai_suggested_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub const TXN_COLS: &str = "t.id, t.budget_id, t.account_id, t.posted_date, t.amount_minor, t.payee_id, t.raw_payee, t.normalized_payee, t.memo, t.is_cleared, t.is_reconciled, t.pending, t.source, t.is_opening_balance, t.external_id, t.pending_transaction_id, t.import_hash, t.import_batch_id, t.transfer_pair_id, t.category_id, t.plaid_pfc_primary, t.plaid_pfc_detailed, t.user_edited_fields_json, t.source_deleted_at, t.review_status, t.suggested_category_id, t.suggested_payee, t.ai_confidence, t.ai_dismissed, t.ai_suggested_at, t.created_at, t.updated_at";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionView {
    #[serde(flatten)]
    pub txn: TransactionRow,
    pub payee_name: Option<String>,
    pub account_name: String,
    pub account_type: String,
    pub category_name: Option<String>,
    pub transfer_account_id: Option<String>,
    pub transfer_account_name: Option<String>,
    pub splits: Vec<TransactionSplit>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionPage {
    pub items: Vec<TransactionView>,
    pub total_count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionFilter {
    pub account_id: Option<String>,
    pub category_id: Option<String>,
    pub uncategorized_only: Option<bool>,
    pub review_status: Option<String>,
    pub source: Option<String>,
    pub search: Option<String>,
    pub month: Option<String>,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub is_cleared: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub include_opening: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitInput {
    pub category_id: Option<String>,
    pub amount_minor: i64,
    pub memo: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTransactionInput {
    pub budget_id: String,
    pub account_id: String,
    pub posted_date: String,
    pub amount_minor: i64,
    pub payee_name: Option<String>,
    pub payee_id: Option<String>,
    pub memo: Option<String>,
    pub category_id: Option<String>,
    pub is_cleared: Option<bool>,
    pub source: Option<String>,
    pub review_status: Option<String>,
    pub splits: Option<Vec<SplitInput>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTransactionInput {
    pub posted_date: Option<String>,
    pub amount_minor: Option<i64>,
    pub payee_name: Option<String>,
    pub payee_id: Option<String>,
    pub memo: Option<String>,
    pub category_id: Option<String>,
    pub clear_category: Option<bool>,
    pub is_cleared: Option<bool>,
    pub review_status: Option<String>,
    pub splits: Option<Vec<SplitInput>>,
    pub clear_splits: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTransferInput {
    pub budget_id: String,
    pub from_account_id: String,
    pub to_account_id: String,
    pub amount_minor: i64,
    pub posted_date: String,
    pub memo: Option<String>,
    pub category_id: Option<String>,
    pub is_cleared: Option<bool>,
}
