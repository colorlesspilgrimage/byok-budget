//! Shared account-mapping helpers used by Plaid and SimpleFIN confirmation flows.

use crate::connectors::ingest::today_utc_date;
use crate::ledger::accounts::{get_account_tx, ACCOUNT_TYPES};
use crate::ledger::models::{Account, CreateAccountInput};
use crate::ledger::LedgerError;

/// Load a local account only when it belongs to `budget_id`.
pub async fn local_account_in_budget_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    local_account_id: &str,
    budget_id: &str,
) -> Result<Option<Account>, LedgerError> {
    Ok(get_account_tx(tx, local_account_id)
        .await?
        .filter(|a| a.budget_id == budget_id))
}

/// True when `account_type` is one of the app's supported local account types.
pub fn valid_account_type(account_type: &str) -> bool {
    ACCOUNT_TYPES.contains(&account_type)
}

/// Zero-opening-balance local account input created for a newly mapped connector account.
pub fn new_bank_account_input(
    budget_id: &str,
    account_type: &str,
    name: String,
    mask: Option<String>,
    include_in_budget: bool,
) -> CreateAccountInput {
    CreateAccountInput {
        budget_id: budget_id.to_string(),
        account_type: account_type.to_string(),
        name,
        mask,
        starting_balance_minor: Some(0),
        starting_balance_date: Some(today_utc_date()),
        include_in_budget: Some(include_in_budget),
        sort_order: None,
    }
}

/// Set a Plaid account's local link + tracking mode.
pub async fn set_plaid_account_link_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    plaid_account_id: &str,
    linked_local_account_id: Option<&str>,
    tracking_mode: &str,
    now: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE plaid_accounts SET linked_local_account_id = ?2, tracking_mode = ?3, \
         updated_at = ?4 WHERE plaid_account_id = ?1",
    )
    .bind(plaid_account_id)
    .bind(linked_local_account_id)
    .bind(tracking_mode)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Set a SimpleFIN account's local link + tracking mode.
pub async fn set_simplefin_account_link_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    connection_id: &str,
    simplefin_account_id: &str,
    linked_local_account_id: Option<&str>,
    tracking_mode: &str,
    now: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE simplefin_accounts SET linked_local_account_id = ?2, tracking_mode = ?3, \
         updated_at = ?4 WHERE connection_id = ?1 AND simplefin_account_id = ?5",
    )
    .bind(connection_id)
    .bind(linked_local_account_id)
    .bind(tracking_mode)
    .bind(now)
    .bind(simplefin_account_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
