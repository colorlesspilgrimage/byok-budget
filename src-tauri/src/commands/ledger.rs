use crate::budget::allocations::AllocationAmountInput;
use crate::budget::engine::{BudgetMonthSummary, OverspendingPolicyInfo};
use crate::budget::reports::{CashFlowMonthPoint, CategorySpendingRow};
use crate::ledger::models::*;
use crate::ledger::reconcile::{ReconcileOutcome, ReconcilePreview};
use crate::state::AppState;

use super::core::CommandError;

// Domain orchestration and transaction wrappers live in `ledger::service`; re-export the `_inner`
// test seam and result types so existing test imports keep working unchanged.
pub use crate::ledger::service::*;

// ---------------------------------------------------------------------------
// Thin Tauri command handlers (kebab/camel arg names bridged automatically by Tauri 2).
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_accounts(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AccountWithBalance>, CommandError> {
    list_accounts_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn create_account(
    input: CreateAccountInput,
    state: tauri::State<'_, AppState>,
) -> Result<Account, CommandError> {
    create_account_inner(&state, &input).await
}

#[tauri::command]
pub async fn update_account(
    account_id: String,
    input: UpdateAccountInput,
    state: tauri::State<'_, AppState>,
) -> Result<Account, CommandError> {
    update_account_inner(&state, &account_id, &input).await
}

#[tauri::command]
pub async fn set_account_closed(
    account_id: String,
    is_closed: bool,
    state: tauri::State<'_, AppState>,
) -> Result<Account, CommandError> {
    set_account_closed_inner(&state, &account_id, is_closed).await
}

#[tauri::command]
pub async fn delete_account(
    account_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    delete_account_inner(&state, &account_id).await
}

#[tauri::command]
pub async fn list_category_tree(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<CategoryTree, CommandError> {
    list_category_tree_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn create_category_group(
    input: CreateGroupInput,
    state: tauri::State<'_, AppState>,
) -> Result<CategoryGroup, CommandError> {
    create_category_group_inner(&state, &input).await
}

#[tauri::command]
pub async fn update_category_group(
    group_id: String,
    name: Option<String>,
    sort_order: Option<i64>,
    is_archived: Option<bool>,
    state: tauri::State<'_, AppState>,
) -> Result<CategoryGroup, CommandError> {
    update_category_group_inner(&state, &group_id, name, sort_order, is_archived).await
}

#[tauri::command]
pub async fn create_category(
    input: CreateCategoryInput,
    state: tauri::State<'_, AppState>,
) -> Result<Category, CommandError> {
    create_category_inner(&state, &input).await
}

#[tauri::command]
pub async fn update_category(
    category_id: String,
    name: Option<String>,
    group_id: Option<String>,
    sort_order: Option<i64>,
    is_archived: Option<bool>,
    state: tauri::State<'_, AppState>,
) -> Result<Category, CommandError> {
    update_category_inner(
        &state,
        &category_id,
        name,
        group_id,
        sort_order,
        is_archived,
    )
    .await
}

#[tauri::command]
pub async fn delete_category(
    category_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    delete_category_inner(&state, &category_id).await
}

#[tauri::command]
pub async fn list_payees(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<Payee>, CommandError> {
    list_payees_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn delete_payee(
    payee_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    delete_payee_inner(&state, &payee_id).await
}

#[tauri::command]
pub async fn list_transactions(
    budget_id: String,
    filter: TransactionFilter,
    state: tauri::State<'_, AppState>,
) -> Result<TransactionPage, CommandError> {
    list_transactions_inner(&state, &budget_id, &filter).await
}

#[tauri::command]
pub async fn create_transaction(
    input: CreateTransactionInput,
    state: tauri::State<'_, AppState>,
) -> Result<TransactionRow, CommandError> {
    create_transaction_inner(&state, &input).await
}

#[tauri::command]
pub async fn update_transaction(
    transaction_id: String,
    input: UpdateTransactionInput,
    state: tauri::State<'_, AppState>,
) -> Result<TransactionRow, CommandError> {
    update_transaction_inner(&state, &transaction_id, &input).await
}

#[tauri::command]
pub async fn delete_transaction(
    transaction_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<String>, CommandError> {
    delete_transaction_inner(&state, &transaction_id).await
}

#[tauri::command]
pub async fn set_transaction_cleared(
    transaction_id: String,
    is_cleared: bool,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    set_transaction_cleared_inner(&state, &transaction_id, is_cleared).await
}

#[tauri::command]
pub async fn create_transfer(
    input: CreateTransferInput,
    state: tauri::State<'_, AppState>,
) -> Result<TransferPairResult, CommandError> {
    create_transfer_inner(&state, &input).await
}

#[tauri::command]
pub async fn get_reconcile_preview(
    account_id: String,
    statement_date: String,
    statement_balance_minor: i64,
    state: tauri::State<'_, AppState>,
) -> Result<ReconcilePreview, CommandError> {
    get_reconcile_preview_inner(
        &state,
        &account_id,
        &statement_date,
        statement_balance_minor,
    )
    .await
}

#[tauri::command]
pub async fn reconcile_account(
    account_id: String,
    statement_date: String,
    statement_balance_minor: i64,
    create_adjustment: bool,
    state: tauri::State<'_, AppState>,
) -> Result<ReconcileOutcome, CommandError> {
    reconcile_account_inner(
        &state,
        &account_id,
        &statement_date,
        statement_balance_minor,
        create_adjustment,
    )
    .await
}

#[tauri::command]
pub async fn unreconcile_account(
    account_id: String,
    from_date: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<i64, CommandError> {
    unreconcile_account_inner(&state, &account_id, from_date.as_deref()).await
}

#[tauri::command]
pub async fn unreconcile_transaction(
    transaction_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), CommandError> {
    unreconcile_transaction_inner(&state, &transaction_id).await
}

#[tauri::command]
pub async fn get_budget_month(
    budget_id: String,
    month: String,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    get_budget_month_inner(&state, &budget_id, &month).await
}

#[tauri::command]
pub async fn set_allocation(
    budget_id: String,
    month: String,
    category_id: String,
    budgeted_minor: i64,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    set_allocation_inner(&state, &budget_id, &month, &category_id, budgeted_minor).await
}

#[tauri::command]
pub async fn move_budget_money(
    budget_id: String,
    month: String,
    from_category_id: Option<String>,
    to_category_id: Option<String>,
    amount_minor: i64,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    move_budget_money_inner(
        &state,
        &budget_id,
        &month,
        from_category_id.as_deref(),
        to_category_id.as_deref(),
        amount_minor,
    )
    .await
}

#[tauri::command]
pub async fn assign_ready_to_assign(
    budget_id: String,
    month: String,
    strategy: String,
    category_ids: Option<Vec<String>>,
    amounts: Option<Vec<AllocationAmountInput>>,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    assign_ready_to_assign_inner(&state, &budget_id, &month, &strategy, category_ids, amounts).await
}

#[tauri::command]
pub async fn hold_for_next_month(
    budget_id: String,
    month: String,
    amount_minor: i64,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    hold_for_next_month_inner(&state, &budget_id, &month, amount_minor).await
}

#[tauri::command]
pub async fn set_hold(
    budget_id: String,
    month: String,
    held_minor: i64,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    set_hold_inner(&state, &budget_id, &month, held_minor).await
}

#[tauri::command]
pub async fn copy_last_month(
    budget_id: String,
    month: String,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    copy_last_month_inner(&state, &budget_id, &month).await
}

#[tauri::command]
pub async fn quick_fill(
    budget_id: String,
    month: String,
    mode: String,
    category_ids: Option<Vec<String>>,
    state: tauri::State<'_, AppState>,
) -> Result<BudgetMonthSummary, CommandError> {
    quick_fill_inner(&state, &budget_id, &month, &mode, category_ids).await
}

#[tauri::command]
pub async fn set_overspending_policy(
    budget_id: String,
    policy: String,
    current_month: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<OverspendingPolicyInfo, CommandError> {
    set_overspending_policy_inner(&state, &budget_id, &policy, current_month.as_deref()).await
}

#[tauri::command]
pub async fn get_overspending_policy(
    budget_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<OverspendingPolicyInfo, CommandError> {
    get_overspending_policy_inner(&state, &budget_id).await
}

#[tauri::command]
pub async fn get_cash_flow_report(
    budget_id: String,
    end_month: String,
    months: u32,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<CashFlowMonthPoint>, CommandError> {
    get_cash_flow_report_inner(&state, &budget_id, &end_month, months).await
}

#[tauri::command]
pub async fn get_spending_by_category(
    budget_id: String,
    month: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<CategorySpendingRow>, CommandError> {
    get_spending_by_category_inner(&state, &budget_id, &month).await
}
