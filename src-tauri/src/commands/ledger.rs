use serde::Serialize;

use crate::budget::allocations::{
    assign_ready_to_assign_tx, copy_last_month_tx, hold_for_next_month_tx, move_budget_money_tx,
    quick_fill_tx, set_allocation_tx, set_hold_tx, set_overspending_policy_tx,
    AllocationAmountInput,
};
use crate::budget::engine::{
    get_budget_month as get_budget_month_pool, get_budget_month_tx, get_overspending_policy_info,
    BudgetMonthSummary, OverspendingPolicyInfo,
};
use crate::budget::reports::{
    get_cash_flow_report as get_cash_flow_report_pool,
    get_spending_by_category as get_spending_by_category_pool, CashFlowMonthPoint,
    CategorySpendingRow,
};
use crate::db::undo::{finish_budget_mutation_tx, Recorder};
use crate::ledger::accounts::{
    create_account_tx, delete_account_tx, get_account_tx, list_accounts as list_accounts_pool,
    update_account_tx,
};
use crate::ledger::categories::{
    create_category_tx, create_group_tx, delete_category_tx, get_category_tx,
    list_category_tree_tx, update_category_tx, update_group_tx,
};
use crate::ledger::models::*;
use crate::ledger::payees::{delete_payee_tx, list_payees_tx};
use crate::ledger::reconcile::{
    get_reconcile_preview_tx, reconcile_account_tx, unreconcile_tx, ReconcileOutcome,
    ReconcilePreview,
};
use crate::ledger::transactions::{
    create_transaction_tx, create_transfer_tx, delete_transaction_tx, get_transaction_tx,
    list_transactions as list_transactions_pool, set_cleared_tx, update_transaction_tx,
};
use crate::ledger::LedgerError;
use crate::state::AppState;

use super::core::CommandError;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPairResult {
    pub from_leg: TransactionRow,
    pub to_leg: TransactionRow,
}

// ---------------------------------------------------------------------------
// Inner testable functions (no Tauri runtime needed)
// ---------------------------------------------------------------------------

pub async fn list_accounts_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<Vec<AccountWithBalance>, CommandError> {
    Ok(list_accounts_pool(state.db.pool(), budget_id).await?)
}

pub async fn create_account_inner(
    state: &AppState,
    input: &CreateAccountInput,
) -> Result<Account, CommandError> {
    let budget_id = input.budget_id.clone();
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let acct = create_account_tx(&mut tx, input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &budget_id,
        &format!("Create account {}", acct.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(acct)
}

pub async fn update_account_inner(
    state: &AppState,
    account_id: &str,
    input: &UpdateAccountInput,
) -> Result<Account, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let acct = update_account_tx(&mut tx, account_id, input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &acct.budget_id,
        &format!("Update account {}", acct.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(acct)
}

pub async fn set_account_closed_inner(
    state: &AppState,
    account_id: &str,
    is_closed: bool,
) -> Result<Account, CommandError> {
    update_account_inner(
        state,
        account_id,
        &UpdateAccountInput {
            name: None,
            mask: None,
            is_closed: Some(is_closed),
            include_in_budget: None,
            sort_order: None,
            starting_balance_minor: None,
            starting_balance_date: None,
        },
    )
    .await
}

pub async fn delete_account_inner(state: &AppState, account_id: &str) -> Result<(), CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let bid = get_account_tx(&mut tx, account_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("account {account_id}")))?
        .budget_id;
    delete_account_tx(&mut tx, account_id, &mut rec).await?;
    finish_budget_mutation_tx(&mut tx, &bid, "Delete account", "user", rec).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn list_category_tree_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<CategoryTree, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let tree = list_category_tree_tx(&mut tx, budget_id).await?;
    tx.commit().await?;
    Ok(tree)
}

pub async fn create_category_group_inner(
    state: &AppState,
    input: &CreateGroupInput,
) -> Result<CategoryGroup, CommandError> {
    let bid = input.budget_id.clone();
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let g = create_group_tx(&mut tx, input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &bid,
        &format!("Create group {}", g.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(g)
}

pub async fn update_category_group_inner(
    state: &AppState,
    group_id: &str,
    name: Option<String>,
    sort_order: Option<i64>,
    is_archived: Option<bool>,
) -> Result<CategoryGroup, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let g = update_group_tx(&mut tx, group_id, name, sort_order, is_archived, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &g.budget_id,
        &format!("Update group {}", g.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(g)
}

pub async fn create_category_inner(
    state: &AppState,
    input: &CreateCategoryInput,
) -> Result<Category, CommandError> {
    let bid = input.budget_id.clone();
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let c = create_category_tx(&mut tx, input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &bid,
        &format!("Create category {}", c.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(c)
}

pub async fn update_category_inner(
    state: &AppState,
    category_id: &str,
    name: Option<String>,
    group_id: Option<String>,
    sort_order: Option<i64>,
    is_archived: Option<bool>,
) -> Result<Category, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let c = update_category_tx(
        &mut tx,
        category_id,
        name,
        group_id,
        sort_order,
        is_archived,
        &mut rec,
    )
    .await?;
    finish_budget_mutation_tx(
        &mut tx,
        &c.budget_id,
        &format!("Update category {}", c.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(c)
}

pub async fn delete_category_inner(
    state: &AppState,
    category_id: &str,
) -> Result<(), CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let cat = get_category_tx(&mut tx, category_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("category {category_id}")))?;
    delete_category_tx(&mut tx, category_id, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &cat.budget_id,
        &format!("Delete category {}", cat.name),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn list_payees_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<Vec<Payee>, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let list = list_payees_tx(&mut tx, budget_id).await?;
    tx.commit().await?;
    Ok(list)
}

pub async fn delete_payee_inner(state: &AppState, payee_id: &str) -> Result<(), CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let budget_id: String = sqlx::query_scalar("SELECT budget_id FROM payees WHERE id = ?1")
        .bind(payee_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("payee {payee_id}")))?;
    delete_payee_tx(&mut tx, payee_id, &mut rec).await?;
    finish_budget_mutation_tx(&mut tx, &budget_id, "Delete payee", "user", rec).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn list_transactions_inner(
    state: &AppState,
    budget_id: &str,
    filter: &TransactionFilter,
) -> Result<TransactionPage, CommandError> {
    Ok(list_transactions_pool(state.db.pool(), budget_id, filter).await?)
}

pub async fn create_transaction_inner(
    state: &AppState,
    input: &CreateTransactionInput,
) -> Result<TransactionRow, CommandError> {
    let bid = input.budget_id.clone();
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let row = create_transaction_tx(&mut tx, input, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &bid,
        &format!("Add transaction on {}", row.posted_date),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn update_transaction_inner(
    state: &AppState,
    transaction_id: &str,
    input: &UpdateTransactionInput,
) -> Result<TransactionRow, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let row = update_transaction_tx(&mut tx, transaction_id, input, true, &mut rec).await?;
    finish_budget_mutation_tx(&mut tx, &row.budget_id, "Edit transaction", "user", rec).await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn delete_transaction_inner(
    state: &AppState,
    transaction_id: &str,
) -> Result<Vec<String>, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let bid = get_transaction_tx(&mut tx, transaction_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction {transaction_id}")))?
        .budget_id;
    let mut rec = Recorder::new();
    let deleted = delete_transaction_tx(&mut tx, transaction_id, &mut rec).await?;
    finish_budget_mutation_tx(&mut tx, &bid, "Delete transaction", "user", rec).await?;
    tx.commit().await?;
    Ok(deleted)
}

pub async fn set_transaction_cleared_inner(
    state: &AppState,
    transaction_id: &str,
    is_cleared: bool,
) -> Result<(), CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let bid = get_transaction_tx(&mut tx, transaction_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction {transaction_id}")))?
        .budget_id;
    let mut rec = Recorder::new();
    set_cleared_tx(&mut tx, transaction_id, is_cleared, &mut rec).await?;
    finish_budget_mutation_tx(&mut tx, &bid, "Toggle cleared", "user", rec).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn create_transfer_inner(
    state: &AppState,
    input: &CreateTransferInput,
) -> Result<TransferPairResult, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let (from_leg, to_leg) = create_transfer_tx(&mut tx, input, &mut rec).await?;
    finish_budget_mutation_tx(&mut tx, &input.budget_id, "Create transfer", "user", rec).await?;
    tx.commit().await?;
    Ok(TransferPairResult { from_leg, to_leg })
}

pub async fn get_reconcile_preview_inner(
    state: &AppState,
    account_id: &str,
    statement_date: &str,
    statement_balance_minor: i64,
) -> Result<ReconcilePreview, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let p = get_reconcile_preview_tx(&mut tx, account_id, statement_date, statement_balance_minor)
        .await?;
    tx.commit().await?;
    Ok(p)
}

pub async fn reconcile_account_inner(
    state: &AppState,
    account_id: &str,
    statement_date: &str,
    statement_balance_minor: i64,
    create_adjustment: bool,
) -> Result<ReconcileOutcome, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let bid = get_account_tx(&mut tx, account_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("account {account_id}")))?
        .budget_id;
    let mut rec = Recorder::new();
    let out = reconcile_account_tx(
        &mut tx,
        account_id,
        statement_date,
        statement_balance_minor,
        create_adjustment,
        &mut rec,
    )
    .await?;
    if out.completed {
        finish_budget_mutation_tx(&mut tx, &bid, "Reconcile account", "user", rec).await?;
    }
    tx.commit().await?;
    Ok(out)
}

pub async fn unreconcile_account_inner(
    state: &AppState,
    account_id: &str,
    from_date: Option<&str>,
) -> Result<i64, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let bid = get_account_tx(&mut tx, account_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("account {account_id}")))?
        .budget_id;
    let mut rec = Recorder::new();
    let n = unreconcile_tx(&mut tx, account_id, from_date, None, &mut rec).await?;
    if n > 0 {
        finish_budget_mutation_tx(
            &mut tx,
            &bid,
            "Unreconcile account transactions",
            "user",
            rec,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n)
}

pub async fn unreconcile_transaction_inner(
    state: &AppState,
    transaction_id: &str,
) -> Result<(), CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let t = get_transaction_tx(&mut tx, transaction_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction {transaction_id}")))?;
    let mut rec = Recorder::new();
    unreconcile_tx(&mut tx, &t.account_id, None, Some(transaction_id), &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        &t.budget_id,
        "Unreconcile transaction",
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn get_budget_month_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
) -> Result<BudgetMonthSummary, CommandError> {
    Ok(get_budget_month_pool(state.db.pool(), budget_id, month).await?)
}

pub async fn get_budget_month_tx_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let s = get_budget_month_tx(&mut tx, budget_id, month).await?;
    tx.commit().await?;
    Ok(s)
}

pub async fn set_allocation_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
    category_id: &str,
    budgeted_minor: i64,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let out = set_allocation_tx(
        &mut tx,
        budget_id,
        month,
        category_id,
        budgeted_minor,
        &mut rec,
    )
    .await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Set budgeted amount in {month}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn move_budget_money_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
    from_category_id: Option<&str>,
    to_category_id: Option<&str>,
    amount_minor: i64,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let out = move_budget_money_tx(
        &mut tx,
        budget_id,
        month,
        from_category_id.map(str::to_string),
        to_category_id.map(str::to_string),
        amount_minor,
        &mut rec,
    )
    .await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Move money in {month}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn assign_ready_to_assign_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
    strategy: &str,
    category_ids: Option<Vec<String>>,
    amounts: Option<Vec<AllocationAmountInput>>,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let out = assign_ready_to_assign_tx(
        &mut tx,
        budget_id,
        month,
        strategy,
        category_ids,
        amounts,
        &mut rec,
    )
    .await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Auto-assign RTA in {month}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn hold_for_next_month_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
    amount_minor: i64,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let out = hold_for_next_month_tx(&mut tx, budget_id, month, amount_minor, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Hold/release in {month}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn set_hold_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
    held_minor: i64,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let out = set_hold_tx(&mut tx, budget_id, month, held_minor, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Set hold reserve in {month}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn copy_last_month_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let out = copy_last_month_tx(&mut tx, budget_id, month, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Copy last month's budget in {month}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn quick_fill_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
    mode: &str,
    category_ids: Option<Vec<String>>,
) -> Result<BudgetMonthSummary, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    let out = quick_fill_tx(&mut tx, budget_id, month, mode, category_ids, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Quick-fill budget in {month}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn set_overspending_policy_inner(
    state: &AppState,
    budget_id: &str,
    policy: &str,
    current_month: Option<&str>,
) -> Result<OverspendingPolicyInfo, CommandError> {
    let mut tx = state.db.pool().begin().await?;
    let mut rec = Recorder::new();
    set_overspending_policy_tx(&mut tx, budget_id, policy, current_month, &mut rec).await?;
    finish_budget_mutation_tx(
        &mut tx,
        budget_id,
        &format!("Change overspending policy to {policy}"),
        "user",
        rec,
    )
    .await?;
    tx.commit().await?;
    Ok(get_overspending_policy_info(state.db.pool(), budget_id).await?)
}

pub async fn get_overspending_policy_inner(
    state: &AppState,
    budget_id: &str,
) -> Result<OverspendingPolicyInfo, CommandError> {
    Ok(get_overspending_policy_info(state.db.pool(), budget_id).await?)
}

pub async fn get_cash_flow_report_inner(
    state: &AppState,
    budget_id: &str,
    end_month: &str,
    months: u32,
) -> Result<Vec<CashFlowMonthPoint>, CommandError> {
    Ok(get_cash_flow_report_pool(state.db.pool(), budget_id, end_month, months).await?)
}

pub async fn get_spending_by_category_inner(
    state: &AppState,
    budget_id: &str,
    month: &str,
) -> Result<Vec<CategorySpendingRow>, CommandError> {
    Ok(get_spending_by_category_pool(state.db.pool(), budget_id, month).await?)
}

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
