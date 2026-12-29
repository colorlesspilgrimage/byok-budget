use std::sync::Arc;

use byok_budget_lib::commands::ledger::create_account_inner;
use byok_budget_lib::commands::plaid::*;
use byok_budget_lib::db::budgets::{create_budget, Budget};
use byok_budget_lib::db::undo::undo_batch_tx;
use byok_budget_lib::db::Db;
use byok_budget_lib::ledger::models::CreateAccountInput;
use byok_budget_lib::ledger::LedgerError;
use byok_budget_lib::plaid::client::HttpPlaidClientFactory;
use byok_budget_lib::plaid::types::*;
use byok_budget_lib::plaid::*;
use byok_budget_lib::secrets::{MemorySecretStore, SecretBackend, SecretsState};
use byok_budget_lib::state::AppState;
use chrono::Utc;
use serde_json::json;
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct StaticCreds;

#[async_trait::async_trait]
impl PlaidCredentials for StaticCreds {
    async fn credentials(&self, _env: PlaidEnvironment) -> Result<(String, String), PlaidError> {
        Ok(("client-test-123".into(), "secret-test-9876".into()))
    }
}

struct Ctx {
    _tmp: TempDir,
    server: MockServer,
    state: AppState,
    budget: Budget,
}

async fn make_ctx() -> Ctx {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let db = Db::open_at(&tmp.path().join("plaid.db")).await.unwrap();
    let budget = create_budget(db.pool(), "Plaid Undo Budget", "USD")
        .await
        .unwrap();
    let secrets_mem = Arc::new(MemorySecretStore::new());
    let secrets = SecretsState::with_store(secrets_mem, SecretBackend::Keyring);
    let jobs = byok_budget_lib::jobs::JobRunner::new(db.pool().clone(), secrets.shared_store());
    let opener = Arc::new(RecordingBrowserOpener::new());
    let factory = Arc::new(HttpPlaidClientFactory::with_base_url_for_tests(
        Arc::new(StaticCreds),
        RetryPolicy::no_delay(),
        &server.uri(),
    ));
    let plaid_runtime = PlaidRuntime::with_factory(factory, opener, RetryPolicy::no_delay());
    let simplefin_runtime = byok_budget_lib::simplefin::SimplefinRuntime::production();
    let state = AppState {
        db,
        secrets,
        jobs,
        version: "test".to_string(),
        chat_cancels: Default::default(),
        plaid_runtime,
        simplefin_runtime,
        minimize_to_tray_on_close: Default::default(),
    };
    Ctx {
        _tmp: tmp,
        server,
        state,
        budget,
    }
}

async fn seed_item(ctx: &Ctx, item_id: &str) {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO plaid_items (item_id, environment, institution_id, institution_name, status, created_at, updated_at) \
         VALUES (?1, 'sandbox', 'ins_test', 'Test Bank', 'active', ?2, ?2)",
    )
    .bind(item_id)
    .bind(&now)
    .execute(ctx.state.db.pool())
    .await
    .unwrap();
    ctx.state
        .secrets
        .shared_store()
        .set_secret(
            &access_token_key(PlaidEnvironment::Sandbox, item_id),
            &format!("access-sandbox-{item_id}"),
        )
        .unwrap();
}

#[allow(clippy::too_many_arguments)]
async fn seed_plaid_account(
    ctx: &Ctx,
    item_id: &str,
    plaid_account_id: &str,
    name: &str,
    mask: &str,
    ptype: &str,
    subtype: &str,
    current_balance_minor: i64,
) {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO plaid_accounts (plaid_account_id, item_id, name, official_name, mask, type, subtype, \
         current_balance_minor, available_balance_minor, iso_currency_code, linked_local_account_id, tracking_mode, updated_at) \
         VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6, ?7, ?7, 'USD', NULL, 'budget', ?8)",
    )
    .bind(plaid_account_id)
    .bind(item_id)
    .bind(name)
    .bind(mask)
    .bind(ptype)
    .bind(subtype)
    .bind(current_balance_minor)
    .bind(&now)
    .execute(ctx.state.db.pool())
    .await
    .unwrap();
}

async fn mount_empty_sync(ctx: &Ctx, item_id: &str) {
    Mock::given(method("POST"))
        .and(path("/item/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "item": {
                "item_id": item_id,
                "institution_id": "ins_test",
                "consent_expiration_time": null,
                "error": null,
                "status": { "transactions": { "last_successful_update": null } }
            },
            "request_id": "req_item"
        })))
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/transactions/sync"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "added": [],
            "modified": [],
            "removed": [],
            "next_cursor": "cursor-empty",
            "has_more": false,
            "transactions_update_status": "HISTORICAL_UPDATE"
        })))
        .mount(&ctx.server)
        .await;
}

async fn revision(ctx: &Ctx) -> i64 {
    sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(&ctx.budget.id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap()
}

async fn plaid_sync_batches(ctx: &Ctx) -> Vec<(String, String, String)> {
    sqlx::query_as(
        "SELECT id, description, source FROM change_batches WHERE budget_id = ?1 AND source = 'plaid_sync' ORDER BY applied_revision DESC, rowid DESC",
    )
    .bind(&ctx.budget.id)
    .fetch_all(ctx.state.db.pool())
    .await
    .unwrap()
}

async fn undo_batch(ctx: &Ctx, batch_id: &str) {
    let mut tx = ctx.state.db.pool().begin().await.unwrap();
    undo_batch_tx(&mut tx, batch_id).await.unwrap();
    tx.commit().await.unwrap();
}

async fn seed_local_account(
    ctx: &Ctx,
    name: &str,
    include_in_budget: bool,
) -> byok_budget_lib::ledger::models::Account {
    create_account_inner(
        &ctx.state,
        &CreateAccountInput {
            budget_id: ctx.budget.id.clone(),
            account_type: "checking".to_string(),
            name: name.to_string(),
            mask: None,
            starting_balance_minor: Some(0),
            starting_balance_date: Some("2027-01-01".to_string()),
            include_in_budget: Some(include_in_budget),
            sort_order: None,
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn create_new_mapping_records_batch_bumps_revision_and_undo_unlinks() {
    let ctx = make_ctx().await;
    seed_item(&ctx, "item-create").await;
    seed_plaid_account(
        &ctx,
        "item-create",
        "pa_create",
        "Checking",
        "1234",
        "depository",
        "checking",
        12345,
    )
    .await;
    mount_empty_sync(&ctx, "item-create").await;

    let rev_before = revision(&ctx).await;
    plaid_confirm_account_mapping_inner(
        &ctx.state,
        "item-create",
        vec![PlaidMappingDecision {
            plaid_account_id: "pa_create".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let batches = plaid_sync_batches(&ctx).await;
    assert_eq!(
        batches.len(),
        1,
        "mapping must record one plaid_sync change batch"
    );
    assert_eq!(batches[0].1, "Update bank account mappings");
    assert_eq!(
        revision(&ctx).await,
        rev_before + 1,
        "mapping must bump budget revision exactly once (empty sync does not bump)"
    );

    let inverse_json: String =
        sqlx::query_scalar("SELECT inverse_json FROM change_batches WHERE id = ?1")
            .bind(&batches[0].0)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert!(!inverse_json.is_empty());
    assert!(
        inverse_json.contains("plaidAccounts"),
        "inverse ops should include the PlaidAccounts update: {inverse_json}"
    );

    let account_id: String =
        sqlx::query_scalar("SELECT id FROM accounts WHERE plaid_account_id = 'pa_create'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    let linked: Option<String> = sqlx::query_scalar(
        "SELECT linked_local_account_id FROM plaid_accounts WHERE plaid_account_id = 'pa_create'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(linked.as_deref(), Some(account_id.as_str()));

    undo_batch(&ctx, &batches[0].0).await;

    let remaining_accounts: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE plaid_account_id = 'pa_create'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(
        remaining_accounts, 0,
        "undo must delete the account created by the mapping"
    );
    let linked_after: Option<String> = sqlx::query_scalar(
        "SELECT linked_local_account_id FROM plaid_accounts WHERE plaid_account_id = 'pa_create'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(linked_after, None, "undo must restore plaid link to NULL");
    let remaining_txns: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transactions WHERE budget_id = ?1")
            .bind(&ctx.budget.id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(
        remaining_txns, 0,
        "undo must remove the opening-balance transaction recorded with the account"
    );
}

#[tokio::test]
async fn link_existing_mapping_records_before_and_undo_restores_unlinked_state() {
    let ctx = make_ctx().await;
    seed_item(&ctx, "item-link").await;
    seed_plaid_account(
        &ctx,
        "item-link",
        "pa_link",
        "Checking",
        "2222",
        "depository",
        "checking",
        5000,
    )
    .await;
    mount_empty_sync(&ctx, "item-link").await;

    let local = seed_local_account(&ctx, "Local Checking", false).await;
    let before: (Option<String>, Option<String>, i64, Option<i64>, Option<String>, String) =
        sqlx::query_as(
            "SELECT plaid_account_id, plaid_item_id, include_in_budget, plaid_balance_current_minor, plaid_balance_updated_at, updated_at \
             FROM accounts WHERE id = ?1",
        )
        .bind(&local.id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(before.0, None);
    assert_eq!(before.2, 0);

    let rev_before = revision(&ctx).await;
    plaid_confirm_account_mapping_inner(
        &ctx.state,
        "item-link",
        vec![PlaidMappingDecision {
            plaid_account_id: "pa_link".into(),
            action: "link_existing".into(),
            local_account_id: Some(local.id.clone()),
            account_type: None,
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let batches = plaid_sync_batches(&ctx).await;
    assert_eq!(batches.len(), 1);
    assert_eq!(revision(&ctx).await, rev_before + 1);

    let linked_row: (Option<String>, Option<String>, i64) = sqlx::query_as(
        "SELECT plaid_account_id, plaid_item_id, include_in_budget FROM accounts WHERE id = ?1",
    )
    .bind(&local.id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(linked_row.0.as_deref(), Some("pa_link"));
    assert_eq!(linked_row.1.as_deref(), Some("item-link"));
    assert_eq!(linked_row.2, 1);
    let plaid_linked: Option<String> = sqlx::query_scalar(
        "SELECT linked_local_account_id FROM plaid_accounts WHERE plaid_account_id = 'pa_link'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(plaid_linked.as_deref(), Some(local.id.as_str()));

    undo_batch(&ctx, &batches[0].0).await;

    let after: (Option<String>, Option<String>, i64, Option<i64>, Option<String>, String) =
        sqlx::query_as(
            "SELECT plaid_account_id, plaid_item_id, include_in_budget, plaid_balance_current_minor, plaid_balance_updated_at, updated_at \
             FROM accounts WHERE id = ?1",
        )
        .bind(&local.id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(
        after, before,
        "undo must restore the complete pre-link account row"
    );
    let plaid_state: (Option<String>, String) = sqlx::query_as(
        "SELECT linked_local_account_id, tracking_mode FROM plaid_accounts WHERE plaid_account_id = 'pa_link'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(plaid_state.0, None);
    assert_eq!(plaid_state.1, "budget");
}

#[tokio::test]
async fn ignore_mapping_unlinks_and_undo_relinks() {
    let ctx = make_ctx().await;
    seed_item(&ctx, "item-ignore").await;
    seed_plaid_account(
        &ctx,
        "item-ignore",
        "pa_ignore",
        "Savings",
        "3333",
        "depository",
        "savings",
        7000,
    )
    .await;
    mount_empty_sync(&ctx, "item-ignore").await;

    let local = seed_local_account(&ctx, "Local Savings", true).await;
    sqlx::query(
        "UPDATE accounts SET plaid_account_id = 'pa_ignore', plaid_item_id = 'item-ignore' WHERE id = ?1",
    )
    .bind(&local.id)
    .execute(ctx.state.db.pool())
    .await
    .unwrap();
    sqlx::query(
        "UPDATE plaid_accounts SET linked_local_account_id = ?2, tracking_mode = 'budget' WHERE plaid_account_id = 'pa_ignore'",
    )
    .bind(&local.id)
    .bind(&local.id)
    .execute(ctx.state.db.pool())
    .await
    .unwrap();

    let rev_before = revision(&ctx).await;
    plaid_confirm_account_mapping_inner(
        &ctx.state,
        "item-ignore",
        vec![PlaidMappingDecision {
            plaid_account_id: "pa_ignore".into(),
            action: "ignore".into(),
            local_account_id: None,
            account_type: None,
            tracking_mode: None,
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let batches = plaid_sync_batches(&ctx).await;
    assert_eq!(batches.len(), 1);
    assert_eq!(revision(&ctx).await, rev_before + 1);

    let unlinked: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT plaid_account_id, plaid_item_id FROM accounts WHERE id = ?1")
            .bind(&local.id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(unlinked, (None, None));
    let plaid_state: (Option<String>, String) = sqlx::query_as(
        "SELECT linked_local_account_id, tracking_mode FROM plaid_accounts WHERE plaid_account_id = 'pa_ignore'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(plaid_state.0, None);
    assert_eq!(plaid_state.1, "ignored");

    undo_batch(&ctx, &batches[0].0).await;

    let relinked: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT plaid_account_id, plaid_item_id FROM accounts WHERE id = ?1")
            .bind(&local.id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(
        relinked,
        (
            Some("pa_ignore".to_string()),
            Some("item-ignore".to_string())
        )
    );
    let plaid_state: (Option<String>, String) = sqlx::query_as(
        "SELECT linked_local_account_id, tracking_mode FROM plaid_accounts WHERE plaid_account_id = 'pa_ignore'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(plaid_state.0.as_deref(), Some(local.id.as_str()));
    assert_eq!(plaid_state.1, "budget");
}

#[tokio::test]
async fn undo_conflicts_when_new_transaction_exists_on_mapped_account() {
    let ctx = make_ctx().await;
    seed_item(&ctx, "item-guard").await;
    seed_plaid_account(
        &ctx,
        "item-guard",
        "pa_guard",
        "Checking",
        "4444",
        "depository",
        "checking",
        9000,
    )
    .await;
    mount_empty_sync(&ctx, "item-guard").await;

    plaid_confirm_account_mapping_inner(
        &ctx.state,
        "item-guard",
        vec![PlaidMappingDecision {
            plaid_account_id: "pa_guard".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let batches = plaid_sync_batches(&ctx).await;
    assert_eq!(batches.len(), 1);
    let account_id: String =
        sqlx::query_scalar("SELECT id FROM accounts WHERE plaid_account_id = 'pa_guard'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, source, created_at, updated_at) \
         VALUES ('tx_after_mapping', ?1, ?2, '2027-02-01', -1234, 'Coffee Shop', 'manual', '2027-02-01', '2027-02-01')",
    )
    .bind(&ctx.budget.id)
    .bind(&account_id)
    .execute(ctx.state.db.pool())
    .await
    .unwrap();

    let mut tx = ctx.state.db.pool().begin().await.unwrap();
    let err = undo_batch_tx(&mut tx, &batches[0].0).await.unwrap_err();
    tx.rollback().await.unwrap();
    assert!(
        matches!(err, LedgerError::UndoConflict(_)),
        "expected UndoConflict, got {err:?}"
    );

    let account_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE id = ?1")
        .bind(&account_id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(
        account_count, 1,
        "failed undo must keep the mapped account intact"
    );
    let txn_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transactions WHERE id = 'tx_after_mapping'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(
        txn_count, 1,
        "failed undo must not cascade-delete the unrecorded transaction"
    );
    let linked: Option<String> = sqlx::query_scalar(
        "SELECT linked_local_account_id FROM plaid_accounts WHERE plaid_account_id = 'pa_guard'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(linked.as_deref(), Some(account_id.as_str()));
}
