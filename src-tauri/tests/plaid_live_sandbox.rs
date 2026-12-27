//! Live Plaid Sandbox smoke test.
//!
//! Run explicitly with real sandbox credentials:
//!   PLAID_CLIENT_ID=... PLAID_SECRET=... \
//!   cargo test --manifest-path src-tauri/Cargo.toml --test plaid_live_sandbox -- --ignored --nocapture
//!
//! When credentials are absent (CI / default dev machines), each ignored test returns Ok(())
//! immediately with a skip message — missing credentials NEVER fail a test.

use std::sync::Arc;

use byok_budget_lib::plaid::client::StaticPlaidCredentials;
use byok_budget_lib::plaid::{PlaidApi, PlaidClient, PlaidEnvironment, RetryPolicy};

fn live_creds() -> Option<(String, String)> {
    let cid = std::env::var("PLAID_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let sec = std::env::var("PLAID_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty());
    match (cid, sec) {
        (Some(c), Some(s)) => Some((c, s)),
        _ => None,
    }
}

#[tokio::test]
#[ignore = "requires live Plaid Sandbox credentials (PLAID_CLIENT_ID / PLAID_SECRET)"]
async fn live_sandbox_institutions_and_test_item_sync() -> anyhow::Result<()> {
    let Some((client_id, secret)) = live_creds() else {
        eprintln!(
            "SKIP live_sandbox_institutions_and_test_item_sync: set PLAID_CLIENT_ID and PLAID_SECRET to run live Plaid sandbox checks"
        );
        return Ok(());
    };

    let creds = Arc::new(StaticPlaidCredentials { client_id, secret });
    let client = PlaidClient::new(
        PlaidEnvironment::Sandbox,
        creds,
        RetryPolicy {
            max_attempts: 4,
            base_delay_ms: 500,
            max_delay_ms: 5000,
            max_mutation_restarts: 3,
        },
    )?;

    let inst = client.institutions_get_sample().await?;
    assert!(
        !inst.institutions.is_empty(),
        "live /institutions/get returned sample institution"
    );

    let sb = client.sandbox_create_public_token("ins_109508").await?;
    let exch = client.exchange_public_token(&sb.public_token).await?;
    let access_token = exch.access_token;
    let item_id = exch.item_id;

    let item = client.get_item(&access_token).await?;
    assert_eq!(item.item.item_id, item_id);

    let accounts = client.get_accounts(&access_token).await?;
    assert!(!accounts.accounts.is_empty());

    // First cursor-less sync fetches initial history (may paginate / PRODUCT_NOT_READY on rare tenants).
    match client.transactions_sync(&access_token, None, 250).await {
        Ok(page) => {
            println!(
                "Live sandbox sync ok: added={}, next_cursor set={}, update_status={:?}, request_id={:?}",
                page.added.len(),
                !page.next_cursor.is_empty(),
                page.transactions_update_status,
                page.request_id
            );
        }
        Err(e) => {
            println!("Initial /transactions/sync returned expected async state (not failing teardown): {e}");
        }
    }

    // Cleanup: remove Item from Plaid so sandbox access_token is invalidated.
    client.remove_item(&access_token).await?;
    println!("Live sandbox item {item_id} removed cleanly.");
    Ok(())
}
