use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use byok_budget_lib::budget::engine::get_budget_month;
use byok_budget_lib::commands::goals::{
    archive_savings_goal_inner, create_savings_goal_inner, delete_savings_goal_inner,
    get_savings_goals_inner, update_savings_goal_inner,
};
use byok_budget_lib::commands::ledger::{list_transactions_inner, update_transaction_inner};
use byok_budget_lib::commands::plaid::*;
use byok_budget_lib::db::budgets::{create_budget, Budget};
use byok_budget_lib::db::undo::undo_batch_tx;
use byok_budget_lib::db::Db;
use byok_budget_lib::ledger::models::{TransactionFilter, UpdateTransactionInput};
use byok_budget_lib::plaid::client::HttpPlaidClientFactory;
use byok_budget_lib::plaid::types::*;
use byok_budget_lib::plaid::*;
use byok_budget_lib::secrets::{MemorySecretStore, SecretBackend, SecretStore, SecretsState};
use byok_budget_lib::state::AppState;
use chrono::Utc;
use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use sqlx::Row;
use std::str::FromStr;
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

struct StaticCreds;

#[async_trait::async_trait]
impl PlaidCredentials for StaticCreds {
    async fn credentials(&self, _env: PlaidEnvironment) -> Result<(String, String), PlaidError> {
        Ok((
            "client-test-123".into(),
            "secret-super-sensitive-9876".into(),
        ))
    }
}

/// Scripted responder returning queued responses in order (last repeats when exhausted).
struct ScriptedResponder {
    queue: Mutex<VecDeque<(u16, Value)>>,
    last: Mutex<Option<(u16, Value)>>,
}

impl ScriptedResponder {
    fn new(items: Vec<(u16, Value)>) -> Self {
        let last = items.last().cloned();
        Self {
            queue: Mutex::new(VecDeque::from(items)),
            last: Mutex::new(last),
        }
    }
}

impl Respond for ScriptedResponder {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let next = {
            let mut q = self.queue.lock().unwrap();
            q.pop_front()
        };
        let item = match next {
            Some(item) => {
                *self.last.lock().unwrap() = Some(item.clone());
                item
            }
            None => self
                .last
                .lock()
                .unwrap()
                .clone()
                .unwrap_or((200, json!({}))),
        };
        ResponseTemplate::new(item.0).set_body_json(item.1)
    }
}

struct PlaidCtx {
    _tmp: TempDir,
    server: MockServer,
    state: AppState,
    budget: Budget,
    secrets_mem: Arc<MemorySecretStore>,
    opener: Arc<RecordingBrowserOpener>,
}

async fn make_ctx() -> PlaidCtx {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let db = Db::open_at(&tmp.path().join("plaid.db")).await.unwrap();
    let budget = create_budget(db.pool(), "Plaid Budget", "USD")
        .await
        .unwrap();
    let secrets_mem = Arc::new(MemorySecretStore::new());
    let secrets = SecretsState::with_store(secrets_mem.clone(), SecretBackend::Keyring);
    let jobs = byok_budget_lib::jobs::JobRunner::new(db.pool().clone(), secrets.shared_store());
    let opener = Arc::new(RecordingBrowserOpener::new());
    let factory = Arc::new(HttpPlaidClientFactory::with_base_url_for_tests(
        Arc::new(StaticCreds),
        RetryPolicy::no_delay(),
        &server.uri(),
    ));
    let plaid_runtime =
        PlaidRuntime::with_factory(factory, opener.clone(), RetryPolicy::no_delay());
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
    PlaidCtx {
        _tmp: tmp,
        server,
        state,
        budget,
        secrets_mem,
        opener,
    }
}

async fn configure_sandbox(ctx: &PlaidCtx) {
    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            environment: Some("sandbox".into()),
            client_id: Some("client-test-123".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    plaid_save_secret_inner(&ctx.state, "secret-super-sensitive-9876".into())
        .await
        .unwrap();
}

async fn mount_institution_by_id(ctx: &PlaidCtx) {
    Mock::given(method("POST"))
        .and(path("/institutions/get_by_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "institution": { "institution_id": "ins_109508", "name": "First Platypus Bank" },
            "request_id": "req_inst_1"
        })))
        .mount(&ctx.server)
        .await;
}

fn item_get_body(
    item_id: &str,
    error_code: Option<&str>,
    consent_days_from_now: Option<i64>,
) -> Value {
    let consent = consent_days_from_now.map(|d| {
        (Utc::now() + chrono::Duration::days(d)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    });
    let err = error_code.map(|code| {
        json!({
            "error_code": code,
            "error_message": format!("{code} occurred"),
            "display_message": "Please re-authenticate your bank login"
        })
    });
    json!({
        "item": {
            "item_id": item_id,
            "institution_id": "ins_109508",
            "consent_expiration_time": consent,
            "error": err,
            "status": { "transactions": { "last_successful_update": Utc::now().to_rfc3339() } }
        },
        "request_id": "req_item_1"
    })
}

fn plaid_acct(id: &str, mask: &str, ty: &str, subtype: &str, current: f64) -> Value {
    json!({
        "account_id": id,
        "name": format!("Account {mask}"),
        "official_name": format!("Official {mask}"),
        "mask": mask,
        "type": ty,
        "subtype": subtype,
        "balances": {
            "current": current,
            "available": current,
            "iso_currency_code": "USD"
        }
    })
}

fn plaid_txn(
    id: &str,
    account_id: &str,
    date: &str,
    amount: Value,
    pending: bool,
    pfc_primary: &str,
    pfc_detailed: &str,
) -> Value {
    json!({
        "transaction_id": id,
        "account_id": account_id,
        "amount": amount,
        "date": date,
        "name": format!("Merchant {id}"),
        "merchant_name": format!("Merchant {id}"),
        "pending": pending,
        "iso_currency_code": "USD",
        "personal_finance_category": { "primary": pfc_primary, "detailed": pfc_detailed }
    })
}

async fn mount_accounts(ctx: &PlaidCtx, accounts: Vec<Value>) {
    Mock::given(method("POST"))
        .and(path("/accounts/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "accounts": accounts,
            "item": { "institution_id": "ins_109508" },
            "request_id": "req_accts"
        })))
        .mount(&ctx.server)
        .await;
}

async fn mount_item_health(ctx: &PlaidCtx, body: Value) {
    Mock::given(method("POST"))
        .and(path("/item/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&ctx.server)
        .await;
}

/// Fetch item via Hosted Link mock completion, returning item_id.
async fn complete_hosted_link_item(ctx: &PlaidCtx, item_id: &str, accounts: Vec<Value>) -> String {
    mount_institution_by_id(ctx).await;
    mount_item_health(ctx, item_get_body(item_id, None, Some(300))).await;
    mount_accounts(ctx, accounts).await;

    Mock::given(method("POST"))
        .and(path("/link/token/create"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "link_token": "link-sandbox-secret-token-xyz",
            "hosted_link_url": "https://my.plaid.com/link/session-abc",
            "expiration": (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339(),
            "request_id": "req_lt"
        })))
        .mount(&ctx.server)
        .await;

    Mock::given(method("POST"))
        .and(path("/link/token/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "link_sessions": [{
                "finished_at": Utc::now().to_rfc3339(),
                "results": { "item_add_results": [{ "public_token": "public-sandbox-tok-1", "item_id": item_id }] }
            }],
            "request_id": "req_lget"
        })))
        .mount(&ctx.server)
        .await;

    Mock::given(method("POST"))
        .and(path("/item/public_token/exchange"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": format!("access-sandbox-{item_id}-tok"),
            "item_id": item_id,
            "request_id": "req_exch"
        })))
        .mount(&ctx.server)
        .await;

    let start = plaid_start_link_inner(&ctx.state).await.unwrap();
    let st = plaid_get_link_session_inner(&ctx.state, &start.session_id)
        .await
        .unwrap();
    assert_eq!(st.status, "completed", "link session should complete");
    assert_eq!(st.items.len(), 1);
    item_id.to_string()
}

async fn sync_bodies(ctx: &PlaidCtx) -> Vec<Value> {
    let reqs = ctx.server.received_requests().await.unwrap();
    reqs.into_iter()
        .filter(|r| r.url.path() == "/transactions/sync")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

trait IntoSyncPage {
    fn into_sync_page(self) -> (u16, Value);
}
impl IntoSyncPage for Value {
    fn into_sync_page(self) -> (u16, Value) {
        (200, self)
    }
}
impl IntoSyncPage for (u16, Value) {
    fn into_sync_page(self) -> (u16, Value) {
        self
    }
}

async fn reset_sync_phase<P: IntoSyncPage>(
    ctx: &PlaidCtx,
    item_id: &str,
    accounts: Vec<Value>,
    sync_pages: Vec<P>,
) {
    ctx.server.reset().await;
    mount_institution_by_id(ctx).await;
    mount_item_health(ctx, item_get_body(item_id, None, Some(300))).await;
    mount_accounts(ctx, accounts).await;
    Mock::given(method("POST"))
        .and(path("/transactions/sync"))
        .respond_with(ScriptedResponder::new(
            sync_pages
                .into_iter()
                .map(IntoSyncPage::into_sync_page)
                .collect(),
        ))
        .mount(&ctx.server)
        .await;
}

// ===========================================================================
// HTTP Client & security tests
// ===========================================================================

#[tokio::test]
async fn client_auth_in_json_body_retry_429_and_sanitized_errors() {
    let server = MockServer::start().await;
    let policy = RetryPolicy {
        max_attempts: 3,
        base_delay_ms: 0,
        max_delay_ms: 0,
        max_mutation_restarts: 3,
    };
    let client = PlaidClient::with_base_url_for_tests(
        PlaidEnvironment::Sandbox,
        &server.uri(),
        Arc::new(StaticCreds),
        policy,
    )
    .unwrap();

    // 1. 429 twice then success on /institutions/get.
    Mock::given(method("POST"))
        .and(path("/institutions/get"))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({
            "error_type": "RATE_LIMIT_EXCEEDED",
            "error_code": "RATE_LIMIT_EXCEEDED",
            "error_message": "Rate limit exceeded, retry after 99 seconds",
            "request_id": "req_rl"
        })))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/institutions/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "institutions": [{ "institution_id": "ins_109508", "name": "Platypus" }],
            "request_id": "req_ok_1"
        })))
        .mount(&server)
        .await;

    let resp = client.institutions_get_sample().await.unwrap();
    assert_eq!(resp.institutions.len(), 1);
    let reqs = server.received_requests().await.unwrap();
    let hits = reqs
        .iter()
        .filter(|r| r.url.path() == "/institutions/get")
        .count();
    assert_eq!(hits, 3, "2 rate-limit responses + 1 success");
    for r in reqs.iter().filter(|r| r.url.path() == "/institutions/get") {
        let body: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(body["client_id"], "client-test-123");
        assert_eq!(body["secret"], "secret-super-sensitive-9876");
        // Auth must be in JSON body, never Authorization header.
        assert!(r.headers.get("authorization").is_none());
    }

    // 2. Error body containing secrets and >300 chars gets sanitized & request_id captured.
    let long_leak = format!(
        "Invalid credentials secret=secret-super-sensitive-9876 access_token=access-abcdef {} ",
        "z".repeat(400)
    );
    Mock::given(method("POST"))
        .and(path("/item/get"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error_type": "ITEM_ERROR",
            "error_code": "ITEM_LOGIN_REQUIRED",
            "error_message": long_leak,
            "display_message": null,
            "request_id": "req_secret_err"
        })))
        .mount(&server)
        .await;
    let err = client.get_item("access-abcdef").await.unwrap_err();
    match &err {
        PlaidError::Api(api) => {
            assert_eq!(api.request_id.as_deref(), Some("req_secret_err"));
            assert!(
                api.error_message.len() <= 300,
                "len={}",
                api.error_message.len()
            );
            assert!(!api.error_message.contains("secret-super-sensitive-9876"));
            assert!(!api.error_message.contains("access-abcdef"));
        }
        other => panic!("expected Api error, got {other}"),
    }
}

#[tokio::test]
async fn client_transactions_sync_omits_cursor_when_none_and_sandbox_guard_before_http() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/transactions/sync"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "added": [], "modified": [], "removed": [],
            "next_cursor": "cursor-1", "has_more": false,
            "transactions_update_status": "UPDATED",
            "request_id": "req_sync"
        })))
        .mount(&server)
        .await;
    let sandbox_client = PlaidClient::with_base_url_for_tests(
        PlaidEnvironment::Sandbox,
        &server.uri(),
        Arc::new(StaticCreds),
        RetryPolicy::no_delay(),
    )
    .unwrap();
    sandbox_client
        .transactions_sync("access-sandbox-1", None, 250)
        .await
        .unwrap();
    let bodies: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    assert_eq!(bodies.len(), 1);
    assert!(
        bodies[0].get("cursor").is_none(),
        "cursor omitted when None"
    );
    assert_eq!(bodies[0]["count"], 250);

    // Production environment rejects sandbox endpoints BEFORE any HTTP request is sent.
    let prod_client = PlaidClient::with_base_url_for_tests(
        PlaidEnvironment::Production,
        &server.uri(),
        Arc::new(StaticCreds),
        RetryPolicy::no_delay(),
    )
    .unwrap();
    assert!(matches!(
        prod_client.sandbox_create_public_token("ins_109508").await,
        Err(PlaidError::SandboxOnly)
    ));
    assert!(matches!(
        prod_client.sandbox_reset_login("access-prod-1").await,
        Err(PlaidError::SandboxOnly)
    ));
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "only the single prior sandbox transactions/sync hit occurred"
    );
}

#[test]
fn amount_conversion_decimal_midpoint_and_credit_card_sign() {
    use byok_budget_lib::plaid::sync::plaid_amount_to_minor;
    assert_eq!(
        plaid_amount_to_minor(json!(12.34).as_number().unwrap()),
        Some(-1234)
    );
    assert_eq!(
        plaid_amount_to_minor(json!(-50.0).as_number().unwrap()),
        Some(5000)
    );
    assert_eq!(
        plaid_amount_to_minor(json!(25.0).as_number().unwrap()),
        Some(-2500)
    ); // CC purchase negative too
}

// Verify exact Decimal rounding behavior explicitly so expectation is exact.
#[test]
fn amount_rounding_midpoint_away_from_zero_exact() {
    use byok_budget_lib::plaid::sync::plaid_amount_to_minor;
    let d = Decimal::from_str("10.005").unwrap() * Decimal::from(100);
    let rounded = d.round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero);
    let expected = -(rounded.to_string().parse::<i64>().unwrap());
    assert_eq!(
        plaid_amount_to_minor(json!(10.005).as_number().unwrap()),
        Some(expected)
    );
    // CC purchase is also negative minor units.
    assert_eq!(
        plaid_amount_to_minor(json!(25.0).as_number().unwrap()),
        Some(-2500)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn plaid_amount_sign_inverts_and_is_bounded(cents in -10_000_000i64..10_000_000i64) {
        use byok_budget_lib::plaid::sync::plaid_amount_to_minor;
        let dollars = Decimal::new(cents, 2);
        let num: serde_json::Number = dollars.to_string().parse::<serde_json::Number>().unwrap();
        prop_assert_eq!(plaid_amount_to_minor(&num), Some(-cents));
    }
}

// ===========================================================================
// Hosted Link, Update Mode, recovery, URL opener
// ===========================================================================

#[tokio::test]
async fn hosted_link_flow_stores_tokens_only_in_secret_store_and_never_exposes_them() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let item_id = complete_hosted_link_item(
        &ctx,
        "item-100",
        vec![plaid_acct("pa_1", "4321", "depository", "checking", 1250.0)],
    )
    .await;

    // Opener called with hosted https URL (never system browser popped in tests).
    assert_eq!(
        ctx.opener.opened_urls(),
        vec!["https://my.plaid.com/link/session-abc".to_string()]
    );

    // Access token stored in SecretStore at namespaced key; secret in keychain.
    let stored_token = ctx
        .secrets_mem
        .get_secret(&access_token_key(PlaidEnvironment::Sandbox, &item_id))
        .unwrap();
    assert_eq!(stored_token.as_deref(), Some("access-sandbox-item-100-tok"));

    // Secrets never persisted in SQLite (scan all text-ish columns of plaid tables).
    let dumps: Vec<String> = sqlx::query_scalar(
        "SELECT link_token || '|' || hosted_link_url || '|' || COALESCE(status_message, '') FROM plaid_link_sessions",
    )
    .fetch_all(ctx.state.db.pool())
    .await
    .unwrap()
    .into_iter()
    .chain(
        sqlx::query_scalar::<_, String>(
            "SELECT item_id || '|' || COALESCE(institution_name, '') || '|' || COALESCE(last_error_message, '') || '|' || COALESCE(transactions_cursor, '') FROM plaid_items",
        )
        .fetch_all(ctx.state.db.pool())
        .await
        .unwrap(),
    )
    .collect();
    for dump in dumps {
        assert!(
            !dump.contains("access-sandbox-item-100-tok"),
            "token leaked"
        );
        assert!(
            !dump.contains("secret-super-sensitive-9876"),
            "secret leaked"
        );
        assert!(
            !dump.contains("public-sandbox-tok-1"),
            "public_token leaked"
        );
    }

    // IPC session view never leaks link_token or public_token; request body had products + hosted_link.
    let link_create_reqs: Vec<Value> = ctx
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/link/token/create")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    assert_eq!(link_create_reqs[0]["products"], json!(["transactions"]));
    assert_eq!(link_create_reqs[0]["transactions"]["days_requested"], 365);
    assert!(link_create_reqs[0].get("access_token").is_none());

    // Config view returns has_secret / last4 without raw secret.
    let cfg = plaid_get_config_inner(&ctx.state).await.unwrap();
    assert!(cfg.has_secret);
    assert_eq!(cfg.secret_last4.as_deref(), Some("9876"));
    assert!(cfg.configured);

    // Per-env client_id map survives environment switching.
    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            environment: Some("production".into()),
            client_id: Some("prod-client-999".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let prod_cfg = plaid_get_config_inner(&ctx.state).await.unwrap();
    assert_eq!(prod_cfg.client_id.as_deref(), Some("prod-client-999"));
    assert!(!prod_cfg.has_secret); // prod secret is separate from sandbox secret!

    let sb_cfg = plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            environment: Some("sandbox".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sb_cfg.client_id.as_deref(), Some("client-test-123"));
    assert!(sb_cfg.has_secret);

    // Validation bounds on settings.
    assert!(plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            days_requested: Some(10),
            ..Default::default()
        }
    )
    .await
    .is_err());
    assert!(plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            sync_interval_minutes: Some(5),
            ..Default::default()
        }
    )
    .await
    .is_err());

    // Clear secret removes from SecretStore.
    plaid_clear_secret_inner(&ctx.state).await.unwrap();
    assert!(!plaid_get_config_inner(&ctx.state).await.unwrap().has_secret);

    // URL opener allowlist: https plaid only.
    assert!(open_external_https_url_inner(&ctx.state, "https://my.plaid.com/ok").is_ok());
    assert!(open_external_https_url_inner(&ctx.state, "http://plaid.com/insecure").is_err());
    assert!(open_external_https_url_inner(&ctx.state, "https://evil.com/phish").is_err());
    assert!(open_external_https_url_inner(&ctx.state, "javascript:alert(1)").is_err());
    assert_eq!(
        ctx.opener.opened_urls().last().unwrap(),
        "https://my.plaid.com/ok"
    );
}

#[tokio::test]
async fn hosted_link_poll_waiting_then_completion_and_legacy_public_token_and_exit() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    mount_institution_by_id(&ctx).await;
    mount_item_health(&ctx, item_get_body("item-legacy", None, None)).await;
    mount_accounts(
        &ctx,
        vec![plaid_acct("pa_l", "1111", "credit", "credit card", 200.0)],
    )
    .await;

    Mock::given(method("POST"))
        .and(path("/link/token/create"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "link_token": "link-tok-legacy",
            "hosted_link_url": "https://hosted.plaid.com/legacy",
            "expiration": (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339()
        })))
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/link/token/get"))
        .respond_with(ScriptedResponder::new(vec![
            (200, json!({ "link_sessions": [{ "events": [{ "event_name": "SELECT_INSTITUTION" }] }] })),
            (200, json!({
                "link_sessions": [{ "finished_at": Utc::now().to_rfc3339(), "public_token": "public-legacy-9" }],
                "public_token": "public-legacy-9"
            }))
        ]))
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/item/public_token/exchange"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access-legacy-item",
            "item_id": "item-legacy",
            "request_id": "r1"
        })))
        .mount(&ctx.server)
        .await;

    // Use service start_link directly (no background poller) for deterministic manual polling.
    let start = ctx.state.plaid_service().start_link().await.unwrap();
    let s1 = ctx
        .state
        .plaid_service()
        .poll_link_session_once(&start.session_id)
        .await
        .unwrap();
    assert_eq!(s1.status, "waiting");
    assert!(s1.items.is_empty());
    let s2 = ctx
        .state
        .plaid_service()
        .poll_link_session_once(&start.session_id)
        .await
        .unwrap();
    assert_eq!(s2.status, "completed");
    assert_eq!(s2.items[0].accounts[0].plaid_account_id, "pa_l");

    // Reset server then mount exit scenario on a brand-new link session.
    ctx.server.reset().await;
    Mock::given(method("POST"))
        .and(path("/link/token/create"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "link_token": "link-tok-exit",
            "hosted_link_url": "https://hosted.plaid.com/exit",
            "expiration": (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339()
        })))
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/link/token/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "link_sessions": [{
                "finished_at": Utc::now().to_rfc3339(),
                "events": [{
                    "event_name": "EXIT",
                    "error_code": "ITEM_LOGIN_REQUIRED",
                    "error_message": "User cancelled secret=secret-super-sensitive-9876"
                }]
            }]
        })))
        .mount(&ctx.server)
        .await;
    let st3 = ctx.state.plaid_service().start_link().await.unwrap();
    let v3 = ctx
        .state
        .plaid_service()
        .poll_link_session_once(&st3.session_id)
        .await
        .unwrap();
    assert_eq!(v3.status, "exited");
    assert!(!v3
        .status_message
        .unwrap()
        .contains("secret-super-sensitive-9876"));
}

#[tokio::test]
async fn update_mode_clears_needs_reauth_syncs_cursor_and_never_exchanges_public_token() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let item_id = complete_hosted_link_item(
        &ctx,
        "item-upd",
        vec![plaid_acct(
            "pa_chk",
            "1000",
            "depository",
            "checking",
            500.0,
        )],
    )
    .await;

    // Set item into needs_reauth and establish a cursor.
    sqlx::query("UPDATE plaid_items SET status = 'needs_reauth', last_error_code = 'ITEM_LOGIN_REQUIRED', transactions_cursor = 'cursor-existing' WHERE item_id = ?1")
        .bind(&item_id)
        .execute(ctx.state.db.pool())
        .await
        .unwrap();

    Mock::given(method("POST"))
        .and(path("/link/token/create"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "link_token": "link-update-mode-token",
            "hosted_link_url": "https://hosted.plaid.com/update",
            "expiration": (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339()
        })))
        .mount(&ctx.server)
        .await;
    // Update mode completion has finished_at set and EMPTY item_add_results.
    Mock::given(method("POST"))
        .and(path("/link/token/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "link_sessions": [{
                "finished_at": Utc::now().to_rfc3339(),
                "results": { "item_add_results": [] }
            }]
        })))
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/transactions/sync"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "added": [plaid_txn("txn_after_upd", "pa_chk", &Utc::now().format("%Y-%m-%d").to_string(), json!(10.0), false, "FOOD_AND_DRINK", "FOOD_AND_DRINK_RESTAURANT")],
            "modified": [], "removed": [],
            "next_cursor": "cursor-after-update", "has_more": false
        })))
        .mount(&ctx.server)
        .await;

    // Map account first so sync links transactions.
    plaid_confirm_account_mapping_inner(
        &ctx.state,
        &item_id,
        vec![PlaidMappingDecision {
            plaid_account_id: "pa_chk".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();
    // Force item back to needs_reauth to test update mode recovery.
    sqlx::query("UPDATE plaid_items SET status = 'needs_reauth', last_error_code = 'ITEM_LOGIN_REQUIRED', transactions_cursor = 'cursor-existing' WHERE item_id = ?1")
        .bind(&item_id)
        .execute(ctx.state.db.pool())
        .await
        .unwrap();

    let before_exchanges = ctx
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/item/public_token/exchange")
        .count();

    let start_upd = plaid_start_update_mode_inner(&ctx.state, &item_id)
        .await
        .unwrap();
    let upd_status = plaid_get_link_session_inner(&ctx.state, &start_upd.session_id)
        .await
        .unwrap();
    assert_eq!(upd_status.status, "completed");

    // Verify update-mode /link/token/create omitted products and included access_token in body.
    let reqs = ctx.server.received_requests().await.unwrap();
    let create_bodies: Vec<Value> = reqs
        .iter()
        .filter(|r| r.url.path() == "/link/token/create")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    let upd_body = create_bodies.last().unwrap();
    assert_eq!(
        upd_body["access_token"],
        format!("access-sandbox-{item_id}-tok")
    );
    assert!(
        upd_body.get("products").is_none(),
        "update mode omits products"
    );
    assert!(upd_body.get("redirect_uri").is_none());
    // Update-mode poll used link_token, and never re-exchanged a public_token.
    let after_exchanges = reqs
        .iter()
        .filter(|r| r.url.path() == "/item/public_token/exchange")
        .count();
    assert_eq!(before_exchanges, after_exchanges);

    // Item cleared to active and sync ran from cursor-existing to cursor-after-update.
    let items = plaid_list_items_inner(&ctx.state).await.unwrap();
    assert_eq!(items[0].status, "active");
    assert_eq!(items[0].last_error_code, None);
    let cursor: Option<String> =
        sqlx::query_scalar("SELECT transactions_cursor FROM plaid_items WHERE item_id = ?1")
            .bind(&item_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(cursor.as_deref(), Some("cursor-after-update"));

    // Confirm last transactions/sync before cursor-after-update carried cursor-existing.
    let sync_reqs: Vec<Value> = reqs
        .iter()
        .filter(|r| r.url.path() == "/transactions/sync")
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    assert!(sync_reqs.iter().any(|b| b["cursor"] == "cursor-existing"));
}

#[tokio::test]
async fn startup_recovery_and_cancel_and_tombstone_session_poll_resume() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let svc = ctx.state.plaid_service();
    let start = {
        Mock::given(method("POST"))
            .and(path("/link/token/create"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "link_token": "link-recover-1",
                "hosted_link_url": "https://hosted.plaid.com/r1",
                "expiration": (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339()
            })))
            .mount(&ctx.server)
            .await;
        // Override cancel-safe poll: cancel directly via service to avoid background poller racing.
        let s = ctx.state.plaid_service();
        s.start_link().await.unwrap()
    };
    // Cancel without spawning background poller race.
    let cancelled = plaid_cancel_link_session_inner(&ctx.state, &start.session_id)
        .await
        .unwrap();
    assert_eq!(cancelled.status, "cancelled");

    // Insert fresh waiting session + one older than 6h; recovery only resumes recent waiting.
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO plaid_link_sessions (id, link_token, kind, environment, hosted_link_url, status, expires_at, created_at, updated_at) VALUES \
         ('sess_recent', 'lt_r', 'new', 'sandbox', 'https://hosted.plaid.com/r', 'waiting', ?1, ?2, ?2), \
         ('sess_old', 'lt_o', 'new', 'sandbox', 'https://hosted.plaid.com/o', 'waiting', ?3, ?4, ?4)",
    )
    .bind((now + chrono::Duration::minutes(20)).to_rfc3339())
    .bind(now.to_rfc3339())
    .bind((now + chrono::Duration::minutes(20)).to_rfc3339())
    .bind((now - chrono::Duration::hours(8)).to_rfc3339())
    .execute(ctx.state.db.pool())
    .await
    .unwrap();
    Mock::given(method("POST"))
        .and(path("/link/token/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "link_sessions": [] })))
        .mount(&ctx.server)
        .await;
    let resumed = svc.resume_waiting_link_sessions().await;
    assert_eq!(resumed, 1);
    tokio::time::sleep(Duration::from_millis(50)).await;
}

// ===========================================================================
// Cursor sync atomicity, pagination restart, application rules
// ===========================================================================

async fn linked_item_ready(ctx: &PlaidCtx, item_id: &str, accounts: Vec<Value>) -> String {
    let id = complete_hosted_link_item(ctx, item_id, accounts).await;
    // Map all plaid accounts: credit -> credit_card, depository -> checking.
    let mappings = plaid_list_account_mapping_inner(&ctx.state, &id, Some(&ctx.budget.id))
        .await
        .unwrap();
    let decisions: Vec<PlaidMappingDecision> = mappings
        .into_iter()
        .map(|m| PlaidMappingDecision {
            plaid_account_id: m.plaid_account_id,
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some(m.suggested_account_type),
            tracking_mode: Some(m.suggested_tracking_mode),
        })
        .collect();
    // Mount empty sync for mapping's initial kick (tests override with mocks later).
    Mock::given(method("POST"))
        .and(path("/transactions/sync"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "added": [], "modified": [], "removed": [],
            "next_cursor": "cursor-init", "has_more": false
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&ctx.server)
        .await;
    plaid_confirm_account_mapping_inner(&ctx.state, &id, decisions, Some(&ctx.budget.id))
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn mutation_during_pagination_restarts_from_starting_cursor_and_applies_atomically() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let accounts = vec![plaid_acct("pa_a", "1001", "depository", "checking", 1000.0)];
    let item_id = linked_item_ready(&ctx, "item-restart", accounts.clone()).await;

    let added_p1 = vec![
        plaid_txn(
            "t_p1",
            "pa_a",
            &today,
            json!(12.50),
            false,
            "FOOD_AND_DRINK",
            "FOOD_AND_DRINK_COFFEE",
        ),
        plaid_txn(
            "pend_1",
            "pa_a",
            &today,
            json!(5.0),
            true,
            "SHOPS",
            "SHOPS_SUPERMARKETS",
        ),
    ];
    let mut page2_added = vec![plaid_txn(
        "t_p2",
        "pa_a",
        &today,
        json!(8.25),
        false,
        "FOOD_AND_DRINK",
        "FOOD_AND_DRINK_COFFEE",
    )];
    let mut posted_from_pend = plaid_txn(
        "t_posted_from_pend",
        "pa_a",
        &today,
        json!(5.0),
        false,
        "SHOPS",
        "SHOPS_SUPERMARKETS",
    );
    posted_from_pend["pending_transaction_id"] = json!("pend_1");
    page2_added.push(posted_from_pend);

    // Exact 4-request sequence: page1, mutation error on page2, full restart page1, page2 ok.
    reset_sync_phase(&ctx, &item_id, accounts, vec![
        (200, json!({ "added": added_p1, "modified": [], "removed": [], "next_cursor": "c-page2", "has_more": true })),
        (400, json!({ "error_type": "TRANSACTIONS_SYNC_ERROR", "error_code": "TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION", "error_message": "Data mutated while paginating", "request_id": "req_mut" })),
        (200, json!({ "added": added_p1, "modified": [], "removed": [], "next_cursor": "c-page2", "has_more": true })),
        (200, json!({ "added": page2_added, "modified": [], "removed": [], "next_cursor": "cursor-final", "has_more": false, "transactions_update_status": "UPDATED" })),
    ]).await;

    let summary = plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        summary.added_count, 3,
        "t_p1 + pend_1 inserted on first pass, t_p2 + posted inserted on restart (deduped)"
    );
    assert_eq!(summary.merged_pending_count, 1);

    let cursor: Option<String> =
        sqlx::query_scalar("SELECT transactions_cursor FROM plaid_items WHERE item_id = ?1")
            .bind(&item_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(cursor.as_deref(), Some("cursor-final"));

    let bodies = sync_bodies(&ctx).await;
    let cursors: Vec<Option<&str>> = bodies
        .iter()
        .map(|b| b.get("cursor").and_then(|c| c.as_str()))
        .collect();
    assert_eq!(
        cursors,
        vec![
            Some("cursor-init"),
            Some("c-page2"),
            Some("cursor-init"),
            Some("c-page2")
        ],
        "mutation restart restarts from original starting_cursor"
    );

    // Pending row merged in place into t_posted_from_pend, no leftover pend_1 row.
    let rows = sqlx::query("SELECT external_id, pending, amount_minor FROM transactions WHERE external_id IN ('pend_1', 't_posted_from_pend')")
        .fetch_all(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].try_get::<String, _>("external_id").unwrap(),
        "t_posted_from_pend"
    );
    assert_eq!(rows[0].try_get::<i64, _>("pending").unwrap(), 0);

    // Also verify partial DB rollback when sync fails persistently: cursor does NOT advance and no partial rows commit.
    let before_cursor = cursor;
    reset_sync_phase(&ctx, &item_id, vec![plaid_acct("pa_a", "1001", "depository", "checking", 1000.0)], vec![
        (200, json!({ "added": [plaid_txn("t_partial_never_commit", "pa_a", &today, json!(3.0), false, "SHOPS", "SHOPS_OTHER")], "modified": [], "removed": [], "next_cursor": "c-never", "has_more": true })),
        (500, json!({ "error_code": "INTERNAL_SERVER_ERROR", "error_message": "server down" })),
    ]).await;
    assert!(plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .is_err());
    let after_cursor: Option<String> =
        sqlx::query_scalar("SELECT transactions_cursor FROM plaid_items WHERE item_id = ?1")
            .bind(&item_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(
        after_cursor, before_cursor,
        "failed sync never advances cursor"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM transactions WHERE external_id = 't_partial_never_commit'"
        )
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap(),
        0,
        "failed sync applies zero partial rows"
    );
}

#[tokio::test]
async fn category_priority_pfc_fallback_learn_unmapped_null_and_currency_skip() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let accounts = vec![
        plaid_acct("pa_chk", "1000", "depository", "checking", 500.0),
        plaid_acct("pa_ign", "3000", "depository", "savings", 100.0),
    ];
    let item_id = complete_hosted_link_item(&ctx, "item-cat", accounts.clone()).await;
    let mappings = plaid_list_account_mapping_inner(&ctx.state, &item_id, Some(&ctx.budget.id))
        .await
        .unwrap();
    let decisions: Vec<PlaidMappingDecision> = mappings
        .iter()
        .map(|m| PlaidMappingDecision {
            plaid_account_id: m.plaid_account_id.clone(),
            action: if m.plaid_account_id == "pa_ign" {
                "ignore".into()
            } else {
                "create_new".into()
            },
            local_account_id: None,
            account_type: Some(m.suggested_account_type.clone()),
            tracking_mode: Some("budget".into()),
        })
        .collect();
    reset_sync_phase(
        &ctx,
        &item_id,
        accounts.clone(),
        vec![(
            200,
            json!({"added":[], "modified":[], "removed":[], "next_cursor":"cur0","has_more":false}),
        )],
    )
    .await;
    plaid_confirm_account_mapping_inner(&ctx.state, &item_id, decisions, Some(&ctx.budget.id))
        .await
        .unwrap();

    let cats: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, name FROM categories WHERE budget_id = ?1 AND is_income = 0 AND is_credit_card_payment = 0 ORDER BY name LIMIT 30",
    )
    .bind(&ctx.budget.id)
    .fetch_all(ctx.state.db.pool())
    .await
    .unwrap();
    assert!(cats.len() >= 2);
    let grocery_cat = cats
        .iter()
        .find(|c| c.1 == "Groceries")
        .map(|c| c.0.clone())
        .unwrap_or_else(|| cats[0].0.clone());
    let rule_cat = cats.iter().find(|c| c.0 != grocery_cat).unwrap().0.clone();

    plaid_set_pfc_mapping_inner(&ctx.state, "FOOD_AND_DRINK", None, &grocery_cat)
        .await
        .unwrap();
    let rule_input = byok_budget_lib::rules::CreateRuleInput {
        budget_id: ctx.budget.id.clone(),
        name: Some("Cafe rule".into()),
        priority: Some(1),
        conditions: json!({ "match": "all", "conditions": [{ "field": "payee", "op": "contains", "value": "Special Rule" }] }),
        actions: json!({ "category_id": rule_cat }),
        enabled: Some(true),
        source: Some("user".into()),
    };
    byok_budget_lib::commands::rules::create_rule_inner(&ctx.state, &rule_input)
        .await
        .unwrap();

    let today = Utc::now().format("%Y-%m-%d").to_string();
    let mut unmapped_txn = plaid_txn(
        "tx_unmapped",
        "pa_chk",
        &today,
        json!(15.0),
        false,
        "UNMAPPED_STUFF",
        "UNMAPPED_DETAIL",
    );
    unmapped_txn["name"] = json!("Random Unknown Shop");
    unmapped_txn["merchant_name"] = json!("Random Unknown Shop");
    let mut rule_txn = plaid_txn(
        "tx_rule",
        "pa_chk",
        &today,
        json!(20.0),
        false,
        "FOOD_AND_DRINK",
        "FOOD_AND_DRINK_COFFEE",
    );
    rule_txn["name"] = json!("Special Rule Cafe");
    rule_txn["merchant_name"] = json!("Special Rule Cafe");
    let mut pfc_txn = plaid_txn(
        "tx_pfc",
        "pa_chk",
        &today,
        json!(30.0),
        false,
        "FOOD_AND_DRINK",
        "FOOD_AND_DRINK_GROCERIES",
    );
    pfc_txn["name"] = json!("Plain Supermarket");
    pfc_txn["merchant_name"] = json!("Plain Supermarket");
    let mut fx_txn = plaid_txn(
        "tx_eur",
        "pa_chk",
        &today,
        json!(10.0),
        false,
        "SHOPS",
        "SHOPS_OTHER",
    );
    fx_txn["iso_currency_code"] = json!("EUR");

    reset_sync_phase(&ctx, &item_id, accounts.clone(), vec![
        (200, json!({
            "added": [unmapped_txn, rule_txn, pfc_txn, fx_txn, plaid_txn("tx_ign", "pa_ign", &today, json!(9.0), false, "SHOPS", "SHOPS_OTHER")],
            "modified": [], "removed": [], "next_cursor": "cur1", "has_more": false
        }))
    ]).await;

    let summary = plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(summary.skipped_currency_count, 1, "{summary:?}");
    assert_eq!(summary.skipped_account_count, 1);
    assert_eq!(summary.added_count, 3);

    let unmapped: (Option<String>, String, Option<String>) = sqlx::query_as(
        "SELECT category_id, review_status, plaid_pfc_primary FROM transactions WHERE external_id = 'tx_unmapped'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    let uncat_id: String = sqlx::query_scalar(
        "SELECT id FROM categories WHERE budget_id = ?1 AND name = 'Uncategorized'",
    )
    .bind(&ctx.budget.id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(unmapped.0.as_deref(), Some(uncat_id.as_str()));
    assert_eq!(unmapped.1, "needs_review");
    assert_eq!(unmapped.2.as_deref(), Some("UNMAPPED_STUFF"));
    let month_sum = get_budget_month(ctx.state.db.pool(), &ctx.budget.id, &today[..7])
        .await
        .unwrap();
    assert!(month_sum.master_identity_ok, "{month_sum:?}");
    assert!(month_sum.uncategorized_activity_minor != 0);

    let rule_row: (Option<String>, String) = sqlx::query_as(
        "SELECT category_id, review_status FROM transactions WHERE external_id = 'tx_rule'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(rule_row.0.as_deref(), Some(rule_cat.as_str()));
    assert_eq!(rule_row.1, "ok");

    let pfc_row: (Option<String>, String) = sqlx::query_as(
        "SELECT category_id, review_status FROM transactions WHERE external_id = 'tx_pfc'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(pfc_row.0.as_deref(), Some(grocery_cat.as_str()));
    assert_eq!(pfc_row.1, "ok");

    // Non-user source mapping NOT auto-applied.
    sqlx::query("INSERT INTO plaid_category_mappings (pfc_primary, pfc_detailed, category_id, source, updated_at) VALUES ('SEED_ONLY', 'SEED_ONLY_DETAIL', ?1, 'seed', '2026-01-01')")
        .bind(&rule_cat).execute(ctx.state.db.pool()).await.unwrap();
    reset_sync_phase(&ctx, &item_id, accounts, vec![
        (200, json!({ "added": [plaid_txn("tx_seed_only", "pa_chk", &today, json!(7.0), false, "SEED_ONLY", "SEED_ONLY_DETAIL")], "modified": [], "removed": [], "next_cursor": "cur2", "has_more": false }))
    ]).await;
    plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap();
    let seed_cat: Option<String> = sqlx::query_scalar(
        "SELECT category_id FROM transactions WHERE external_id = 'tx_seed_only'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(seed_cat.as_deref(), Some(uncat_id.as_str()));

    // Categorize tx_pfc via update_transaction_inner -> learn_pfc_mappings auto-learns explicit mapping.
    let pfc_local_id: String =
        sqlx::query_scalar("SELECT id FROM transactions WHERE external_id = 'tx_pfc'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    update_transaction_inner(
        &ctx.state,
        &pfc_local_id,
        &UpdateTransactionInput {
            posted_date: None,
            amount_minor: None,
            payee_name: None,
            payee_id: None,
            memo: None,
            category_id: Some(rule_cat.clone()),
            clear_category: None,
            is_cleared: None,
            review_status: None,
            splits: None,
            clear_splits: None,
        },
    )
    .await
    .unwrap();

    let overview = plaid_list_pfc_mappings_inner(&ctx.state, &ctx.budget.id)
        .await
        .unwrap();
    let learned = overview.mappings.iter().find(|m| {
        m.pfc_primary == "FOOD_AND_DRINK" && m.pfc_detailed == "FOOD_AND_DRINK_GROCERIES"
    });
    assert!(learned.is_some(), "learned mapping created");
    assert_eq!(learned.unwrap().category_id, rule_cat);
    assert!(overview
        .seen_pairs
        .iter()
        .any(|p| p.pfc_primary == "FOOD_AND_DRINK"));

    plaid_delete_pfc_mapping_inner(&ctx.state, "FOOD_AND_DRINK", None)
        .await
        .unwrap();
    let after_del = plaid_list_pfc_mappings_inner(&ctx.state, &ctx.budget.id)
        .await
        .unwrap();
    assert!(!after_del
        .mappings
        .iter()
        .any(|m| m.pfc_primary == "FOOD_AND_DRINK" && m.pfc_detailed.is_empty()));
}

#[tokio::test]
async fn modified_respects_user_edits_never_clears_category_and_flags_conflicts() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let accounts = vec![plaid_acct("pa_cc", "5555", "credit", "credit card", 300.0)];
    let item_id = complete_hosted_link_item(&ctx, "item-mod", accounts.clone()).await;
    let mappings = plaid_list_account_mapping_inner(&ctx.state, &item_id, Some(&ctx.budget.id))
        .await
        .unwrap();
    reset_sync_phase(
        &ctx,
        &item_id,
        accounts.clone(),
        vec![(
            200,
            json!({"added":[], "modified":[], "removed":[], "next_cursor":"m0","has_more":false}),
        )],
    )
    .await;
    plaid_confirm_account_mapping_inner(
        &ctx.state,
        &item_id,
        vec![PlaidMappingDecision {
            plaid_account_id: mappings[0].plaid_account_id.clone(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("credit_card".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let cats: Vec<String> = sqlx::query_scalar("SELECT id FROM categories WHERE budget_id = ?1 AND is_income = 0 AND is_credit_card_payment = 0 ORDER BY name LIMIT 2")
        .bind(&ctx.budget.id).fetch_all(ctx.state.db.pool()).await.unwrap();
    plaid_set_pfc_mapping_inner(&ctx.state, "FOOD_AND_DRINK", None, &cats[0])
        .await
        .unwrap();

    let d0 = Utc::now().format("%Y-%m-%d").to_string();
    reset_sync_phase(&ctx, &item_id, accounts.clone(), vec![
        (200, json!({
            "added": [
                plaid_txn("mod_a", "pa_cc", &d0, json!(10.0), false, "FOOD_AND_DRINK", "FOOD_AND_DRINK_RESTAURANT"),
                plaid_txn("mod_b", "pa_cc", &d0, json!(20.0), false, "FOOD_AND_DRINK", "FOOD_AND_DRINK_RESTAURANT")
            ], "modified": [], "removed": [], "next_cursor": "m1", "has_more": false
        }))
    ]).await;
    plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap();

    let id_a: String =
        sqlx::query_scalar("SELECT id FROM transactions WHERE external_id = 'mod_a'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    update_transaction_inner(
        &ctx.state,
        &id_a,
        &UpdateTransactionInput {
            posted_date: None,
            amount_minor: Some(-900),
            payee_name: None,
            payee_id: None,
            memo: None,
            category_id: Some(cats[1].clone()),
            clear_category: None,
            is_cleared: None,
            review_status: None,
            splits: None,
            clear_splits: None,
        },
    )
    .await
    .unwrap();

    reset_sync_phase(&ctx, &item_id, accounts.clone(), vec![
        (200, json!({
            "added": [], "modified": [
                plaid_txn("mod_a", "pa_cc", &d0, json!(99.0), false, "OTHER_UNMAPPED", "OTHER_UNMAPPED_DETAIL"),
                plaid_txn("mod_b", "pa_cc", &d0, json!(50.0), false, "OTHER_UNMAPPED", "OTHER_UNMAPPED_DETAIL")
            ], "removed": [], "next_cursor": "m2", "has_more": false
        }))
    ]).await;
    plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap();

    let amt_a: i64 = sqlx::query_scalar("SELECT amount_minor FROM transactions WHERE id = ?1")
        .bind(&id_a)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(amt_a, -900);
    let cat_a: Option<String> =
        sqlx::query_scalar("SELECT category_id FROM transactions WHERE id = ?1")
            .bind(&id_a)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    let cat_b: Option<String> =
        sqlx::query_scalar("SELECT category_id FROM transactions WHERE external_id = 'mod_b'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(cat_a.as_deref(), Some(cats[1].as_str()));
    assert_eq!(cat_b.as_deref(), Some(cats[0].as_str()));

    let amt_b: i64 =
        sqlx::query_scalar("SELECT amount_minor FROM transactions WHERE external_id = 'mod_b'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(amt_b, -5000);

    // Splits conflict: add a split row -> subsequent Plaid amount mismatch preserves local amount and flags needs_review.
    let id_b: String =
        sqlx::query_scalar("SELECT id FROM transactions WHERE external_id = 'mod_b'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    sqlx::query("INSERT INTO transaction_splits (id, transaction_id, category_id, amount_minor, memo, sort_order) VALUES ('sp1', ?1, ?2, -5000, '', 0)").bind(&id_b).bind(&cats[0]).execute(ctx.state.db.pool()).await.unwrap();
    reset_sync_phase(&ctx, &item_id, accounts, vec![
        (200, json!({
            "added": [], "modified": [plaid_txn("mod_b", "pa_cc", &d0, json!(77.0), false, "OTHER_UNMAPPED", "OTHER_UNMAPPED_DETAIL")], "removed": [], "next_cursor": "m3", "has_more": false
        }))
    ]).await;
    plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap();
    let (amt_b2, rs_b2): (i64, String) =
        sqlx::query_as("SELECT amount_minor, review_status FROM transactions WHERE id = ?1")
            .bind(&id_b)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(amt_b2, -5000);
    assert_eq!(rs_b2, "needs_review");
}

#[tokio::test]
async fn removed_tombstone_keep_confirm_remove_undo_and_manual_duplicate_flag() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let accounts = vec![plaid_acct(
        "pa_chk",
        "4242",
        "depository",
        "checking",
        1000.0,
    )];
    let item_id = complete_hosted_link_item(&ctx, "item-rem", accounts.clone()).await;
    let mappings = plaid_list_account_mapping_inner(&ctx.state, &item_id, Some(&ctx.budget.id))
        .await
        .unwrap();
    reset_sync_phase(
        &ctx,
        &item_id,
        accounts.clone(),
        vec![(
            200,
            json!({"added":[],"modified":[],"removed":[],"next_cursor":"r0","has_more":false}),
        )],
    )
    .await;
    plaid_confirm_account_mapping_inner(
        &ctx.state,
        &item_id,
        vec![PlaidMappingDecision {
            plaid_account_id: mappings[0].plaid_account_id.clone(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let local_acct: String =
        sqlx::query_scalar("SELECT id FROM accounts WHERE plaid_account_id = 'pa_chk'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    let today = Utc::now();
    let d_today = today.format("%Y-%m-%d").to_string();
    let d_manual = (today - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();

    sqlx::query("INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, source, created_at, updated_at) VALUES ('man_dup1', ?1, ?2, ?3, -1234, 'Manual Coffee', 'manual', '2026-01-01', '2026-01-01')")
        .bind(&ctx.budget.id).bind(&local_acct).bind(&d_manual).execute(ctx.state.db.pool()).await.unwrap();

    reset_sync_phase(&ctx, &item_id, accounts.clone(), vec![
        (200, json!({
            "added": [
                plaid_txn("pl_dup", "pa_chk", &d_today, json!(12.34), false, "FOOD_AND_DRINK", "FOOD_AND_DRINK_COFFEE"),
                plaid_txn("pl_keep", "pa_chk", &d_today, json!(40.0), false, "SHOPS", "SHOPS_OTHER")
            ], "modified": [], "removed": [], "next_cursor": "r1", "has_more": false
        }))
    ]).await;
    let s1 = plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(s1.possible_manual_duplicates, 1);
    let rs_dup: String =
        sqlx::query_scalar("SELECT review_status FROM transactions WHERE external_id = 'pl_dup'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(rs_dup, "needs_review");

    let ym = d_today[..7].to_string();
    let before_rem = get_budget_month(ctx.state.db.pool(), &ctx.budget.id, &ym)
        .await
        .unwrap();

    reset_sync_phase(&ctx, &item_id, accounts, vec![
        (200, json!({"added": [], "modified": [], "removed": [{ "transaction_id": "pl_keep", "extra_field": 123 }], "next_cursor": "r2", "has_more": false}))
    ]).await;
    let s2 = plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(s2.removed_count, 1);
    assert_eq!(s2.tombstoned_count, 1);

    let tpage = list_transactions_inner(
        &ctx.state,
        &ctx.budget.id,
        &TransactionFilter {
            source: Some("plaid".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(tpage
        .items
        .iter()
        .all(|t| t.txn.external_id.as_deref() != Some("pl_keep")));
    assert!(tpage.items.iter().all(|t| t.txn.source == "plaid"));

    let removed_list = plaid_list_removed_transactions_inner(&ctx.state, &ctx.budget.id)
        .await
        .unwrap();
    assert_eq!(removed_list.len(), 1);
    let tomb_id = removed_list[0].id.clone();

    let after_rem = get_budget_month(ctx.state.db.pool(), &ctx.budget.id, &ym)
        .await
        .unwrap();
    assert_ne!(after_rem.cash_total_minor, before_rem.cash_total_minor);

    assert_eq!(
        plaid_keep_removed_transactions_inner(&ctx.state, std::slice::from_ref(&tomb_id))
            .await
            .unwrap(),
        1
    );
    let kept_visible: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE id = ?1 AND source_deleted_at IS NULL",
    )
    .bind(&tomb_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(kept_visible, 1);
    let restored_month = get_budget_month(ctx.state.db.pool(), &ctx.budget.id, &ym)
        .await
        .unwrap();
    assert_eq!(restored_month.cash_total_minor, before_rem.cash_total_minor);

    sqlx::query("UPDATE transactions SET source_deleted_at = '2026-01-02' WHERE id = ?1")
        .bind(&tomb_id)
        .execute(ctx.state.db.pool())
        .await
        .unwrap();
    let conf = plaid_confirm_remove_transactions_inner(
        &ctx.state,
        &ctx.budget.id,
        std::slice::from_ref(&tomb_id),
    )
    .await
    .unwrap();
    assert_eq!(conf.deleted_transaction_count, 1);
    let batch_id = conf.undo_batch_id.expect("undo batch created");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM transactions WHERE id = ?1")
            .bind(&tomb_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap(),
        0
    );

    {
        let mut tx = ctx.state.db.pool().begin().await.unwrap();
        undo_batch_tx(&mut tx, &batch_id).await.unwrap();
        tx.commit().await.unwrap();
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM transactions WHERE id = ?1")
            .bind(&tomb_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn item_health_reauth_transient_errors_consent_warning_and_force_refresh_opt_in() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let item_id = complete_hosted_link_item(
        &ctx,
        "item-health",
        vec![plaid_acct("pa_h", "8888", "depository", "checking", 100.0)],
    )
    .await;

    reset_sync_phase(&ctx, &item_id, vec![plaid_acct("pa_h", "8888", "depository", "checking", 100.0)], vec![
        (503, json!({ "error_type": "ITEM_ERROR", "error_code": "INSTITUTION_UNAVAILABLE", "error_message": "Institution temporarily unavailable", "request_id": "req_503" }))
    ]).await;
    // Replace item/get mock with 5-day consent (priority 1 beats default 5).
    Mock::given(method("POST"))
        .and(path("/item/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(item_get_body(
            &item_id,
            None,
            Some(5),
        )))
        .with_priority(1)
        .mount(&ctx.server)
        .await;

    for _ in 0..3 {
        let _ = plaid_sync_now_inner(&ctx.state, Some(&item_id)).await;
    }
    let items = plaid_list_items_inner(&ctx.state).await.unwrap();
    let v = &items[0];
    assert_eq!(v.status, "active");
    assert!(v.consecutive_errors >= 3);
    assert_eq!(
        v.last_error_code.as_deref(),
        Some("INSTITUTION_UNAVAILABLE")
    );
    assert!(
        v.consent_warning,
        "consent_days={:?}",
        v.consent_expires_in_days
    );

    // ITEM_LOGIN_REQUIRED from /item/get flips to needs_reauth without calling transactions/sync.
    ctx.server.reset().await;
    mount_item_health(
        &ctx,
        item_get_body(&item_id, Some("ITEM_LOGIN_REQUIRED"), Some(200)),
    )
    .await;
    plaid_sync_now_inner(&ctx.state, Some(&item_id))
        .await
        .unwrap();
    assert!(
        sync_bodies(&ctx).await.is_empty(),
        "reauth check skips transactions/sync"
    );
    assert_eq!(
        plaid_list_items_inner(&ctx.state).await.unwrap()[0].status,
        "needs_reauth"
    );

    // Force refresh calls /transactions/refresh once.
    Mock::given(method("POST"))
        .and(path("/transactions/refresh"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"request_id": "req_refresh_1"})),
        )
        .mount(&ctx.server)
        .await;
    mount_item_health(&ctx, item_get_body(&item_id, None, Some(200))).await;
    Mock::given(method("POST"))
        .and(path("/transactions/sync"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"added":[],"modified":[],"removed":[],"next_cursor":"hc1","has_more":false}),
        ))
        .mount(&ctx.server)
        .await;
    let msg = plaid_force_refresh_inner(&ctx.state, &item_id)
        .await
        .unwrap();
    assert!(msg.contains("req_refresh_1"));
    let refresh_hits = ctx
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/transactions/refresh")
        .count();
    assert_eq!(refresh_hits, 1);

    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            auto_sync_enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(ctx
        .state
        .plaid_service()
        .run_due_sync_pass()
        .await
        .unwrap()
        .is_empty());
    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            auto_sync_enabled: Some(true),
            sync_interval_minutes: Some(15),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let _ = ctx.state.plaid_service().run_due_sync_pass().await.unwrap();
    let refresh_after = ctx
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/transactions/refresh")
        .count();
    assert_eq!(refresh_after, 1);
}

#[tokio::test]
async fn disconnect_modes_sandbox_tools_and_undo_deleted_history() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;

    mount_institution_by_id(&ctx).await;
    mount_item_health(&ctx, item_get_body("item-sb", None, Some(200))).await;
    mount_accounts(
        &ctx,
        vec![plaid_acct(
            "pa_sb_chk",
            "7777",
            "depository",
            "checking",
            400.0,
        )],
    )
    .await;
    Mock::given(method("POST")).and(path("/sandbox/public_token/create"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "public_token": "public-sandbox-created-1", "institution_id": "ins_109508", "request_id": "r_sbpt"
        })))
        .mount(&ctx.server).await;
    Mock::given(method("POST"))
        .and(path("/item/public_token/exchange"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access-sandbox-item-sb", "item_id": "item-sb", "request_id": "r_sbexch"
        })))
        .mount(&ctx.server)
        .await;

    let sb_item = plaid_sandbox_create_test_item_inner(&ctx.state)
        .await
        .unwrap();
    assert_eq!(sb_item.item_id, "item-sb");

    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            environment: Some("production".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let prod_err = plaid_sandbox_create_test_item_inner(&ctx.state)
        .await
        .unwrap_err();
    assert_eq!(prod_err.code, "sandbox_only");
    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            environment: Some("sandbox".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    reset_sync_phase(&ctx, "item-sb", vec![plaid_acct("pa_sb_chk", "7777", "depository", "checking", 400.0)], vec![
        (200, json!({
            "added": [plaid_txn("sb_tx1", "pa_sb_chk", &Utc::now().format("%Y-%m-%d").to_string(), json!(10.0), false, "SHOPS", "SHOPS_OTHER")],
            "modified": [], "removed": [], "next_cursor": "sb_c1", "has_more": false
        }))
    ]).await;
    plaid_confirm_account_mapping_inner(
        &ctx.state,
        "item-sb",
        vec![PlaidMappingDecision {
            plaid_account_id: "pa_sb_chk".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let local_id: String =
        sqlx::query_scalar("SELECT id FROM accounts WHERE plaid_account_id = 'pa_sb_chk'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    sqlx::query("INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, source, created_at, updated_at) VALUES ('man_survive', ?1, ?2, '2026-01-15', -777, 'Keep me', 'manual', '2026-01-15', '2026-01-15')")
        .bind(&ctx.budget.id).bind(&local_id).execute(ctx.state.db.pool()).await.unwrap();

    Mock::given(method("POST"))
        .and(path("/sandbox/item/reset_login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"request_id": "r_reset"})))
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/item/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(item_get_body(
            "item-sb",
            Some("ITEM_LOGIN_REQUIRED"),
            Some(200),
        )))
        .with_priority(1)
        .mount(&ctx.server)
        .await;
    plaid_sandbox_reset_login_inner(&ctx.state, "item-sb")
        .await
        .unwrap();
    assert_eq!(
        plaid_list_items_inner(&ctx.state).await.unwrap()[0].status,
        "needs_reauth"
    );

    Mock::given(method("POST"))
        .and(path("/item/remove"))
        .respond_with(
            ResponseTemplate::new(500).set_body_json(
                json!({"error_code": "INTERNAL_SERVER_ERROR", "error_message": "boom"}),
            ),
        )
        .mount(&ctx.server)
        .await;
    let disc = plaid_disconnect_item_inner(&ctx.state, "item-sb", "keep_history")
        .await
        .unwrap();
    assert_eq!(disc.mode, "keep_history");
    assert!(disc.warning_if_plaid_remove_failed.is_some());
    assert!(plaid_list_items_inner(&ctx.state).await.unwrap().is_empty());
    assert!(ctx
        .secrets_mem
        .get_secret(&access_token_key(PlaidEnvironment::Sandbox, "item-sb"))
        .unwrap()
        .is_none());

    // Re-create sandbox item cleanly from fresh mock phase.
    ctx.server.reset().await;
    mount_institution_by_id(&ctx).await;
    Mock::given(method("POST"))
        .and(path("/item/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(item_get_body(
            "item-sb",
            None,
            Some(200),
        )))
        .mount(&ctx.server)
        .await;
    mount_accounts(
        &ctx,
        vec![plaid_acct(
            "pa_sb_chk",
            "7777",
            "depository",
            "checking",
            400.0,
        )],
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/sandbox/public_token/create"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"public_token": "public-sb-2", "institution_id": "ins_109508"}),
            ),
        )
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/item/public_token/exchange"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"access_token": "access-sandbox-item-sb", "item_id": "item-sb"}),
            ),
        )
        .mount(&ctx.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/item/remove"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"request_id": "rm_ok"})))
        .mount(&ctx.server)
        .await;

    plaid_sandbox_create_test_item_inner(&ctx.state)
        .await
        .unwrap();
    Mock::given(method("POST")).and(path("/transactions/sync"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "added": [plaid_txn("sb_tx2", "pa_sb_chk", &Utc::now().format("%Y-%m-%d").to_string(), json!(11.0), false, "SHOPS", "SHOPS_OTHER")],
            "modified": [], "removed": [], "next_cursor": "sb_c2", "has_more": false
        })))
        .with_priority(1).mount(&ctx.server).await;

    plaid_confirm_account_mapping_inner(
        &ctx.state,
        "item-sb",
        vec![PlaidMappingDecision {
            plaid_account_id: "pa_sb_chk".into(),
            action: "link_existing".into(),
            local_account_id: Some(local_id.clone()),
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    let before_plaid_cnt: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE account_id = ?1 AND source = 'plaid'",
    )
    .bind(&local_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert!(before_plaid_cnt >= 2);
    let disc2 = plaid_disconnect_item_inner(&ctx.state, "item-sb", "delete_imported_history")
        .await
        .unwrap();
    assert_eq!(disc2.deleted_transaction_count, before_plaid_cnt);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM transactions WHERE account_id = ?1 AND source = 'plaid'"
        )
        .bind(&local_id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM transactions WHERE id = 'man_survive'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap(),
        1
    );

    let bid = disc2.undo_batch_id.expect("undo batch for disconnect");
    {
        let mut tx = ctx.state.db.pool().begin().await.unwrap();
        undo_batch_tx(&mut tx, &bid).await.unwrap();
        tx.commit().await.unwrap();
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM transactions WHERE account_id = ?1 AND source = 'plaid'"
        )
        .bind(&local_id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap(),
        before_plaid_cnt
    );
}

#[tokio::test]
async fn failed_sync_reports_error_summary_throttles_due_pass_and_manual_retry_runs_immediately() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let accounts = vec![plaid_acct(
        "pa_err",
        "7777",
        "depository",
        "checking",
        100.0,
    )];
    let item_id = complete_hosted_link_item(&ctx, "item-sync-fail", accounts.clone()).await;

    reset_sync_phase(
        &ctx,
        &item_id,
        accounts,
        vec![(
            503,
            json!({
                "error_type": "INSTITUTION_ERROR",
                "error_code": "INSTITUTION_UNAVAILABLE",
                "error_message": "Institution temporarily unavailable",
                "request_id": "req_fail_1"
            }),
        )],
    )
    .await;

    let summaries = plaid_sync_now_inner(&ctx.state, None).await.unwrap();
    assert_eq!(summaries.len(), 1);
    let s = &summaries[0];
    assert_eq!(s.item_id, item_id);
    assert_eq!(s.added_count, 0);
    assert_eq!(s.error_code.as_deref(), Some("INSTITUTION_UNAVAILABLE"));
    let msg = s.error_message.as_deref().expect("error message populated");
    assert!(
        msg.contains("Institution temporarily unavailable"),
        "unexpected message: {msg}"
    );
    assert!(!msg.contains("access-sandbox-"), "leaked token: {msg}");
    assert!(
        !msg.contains("secret-super-sensitive"),
        "leaked secret: {msg}"
    );

    // Failure records last_sync_at so the scheduler throttles immediate retries.
    let (last_sync_at, last_error_code): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT last_sync_at, last_error_code FROM plaid_items WHERE item_id = ?1")
            .bind(&item_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert!(last_sync_at.is_some());
    assert_eq!(last_error_code.as_deref(), Some("INSTITUTION_UNAVAILABLE"));

    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            auto_sync_enabled: Some(true),
            sync_interval_minutes: Some(15),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let hits_before = sync_bodies(&ctx).await.len();
    let due = ctx.state.plaid_service().run_due_sync_pass().await.unwrap();
    assert!(
        due.is_empty(),
        "failed item should be throttled by due pass: {due:?}"
    );
    assert_eq!(
        sync_bodies(&ctx).await.len(),
        hits_before,
        "immediate due pass must not hammer a just-failed item"
    );

    // Manual sync still retries immediately regardless of last_sync_at.
    let manual = plaid_sync_now_inner(&ctx.state, Some(&item_id)).await;
    assert!(
        manual.is_err(),
        "manual single-item sync propagates the sync error: {manual:?}"
    );
    assert_eq!(manual.unwrap_err().code, "plaid_api_error");
    assert!(
        sync_bodies(&ctx).await.len() > hits_before,
        "manual sync_now(Some(item_id)) must retry immediately"
    );

    // auto_sync_enabled off still skips the due pass entirely.
    plaid_save_config_inner(
        &ctx.state,
        PlaidConfigPatch {
            auto_sync_enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let hits_off = sync_bodies(&ctx).await.len();
    let due_off = ctx.state.plaid_service().run_due_sync_pass().await.unwrap();
    assert!(due_off.is_empty());
    assert_eq!(sync_bodies(&ctx).await.len(), hits_off);
}

#[tokio::test]
async fn mixed_batch_sync_reports_failure_and_still_syncs_remaining_items() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let fail_accounts = vec![plaid_acct(
        "pa_mixed_fail",
        "5551",
        "depository",
        "checking",
        100.0,
    )];
    let ok_accounts = vec![plaid_acct(
        "pa_mixed_ok",
        "5552",
        "depository",
        "checking",
        200.0,
    )];

    let fail_id = complete_hosted_link_item(&ctx, "item-fail-first", fail_accounts).await;
    ctx.server.reset().await;
    let ok_id = complete_hosted_link_item(&ctx, "item-ok-second", ok_accounts).await;

    // Ensure deterministic batch order: failing item first.
    sqlx::query("UPDATE plaid_items SET created_at = ?2 WHERE item_id = ?1")
        .bind(&fail_id)
        .bind("2020-01-01T00:00:00Z")
        .execute(ctx.state.db.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE plaid_items SET created_at = ?2 WHERE item_id = ?1")
        .bind(&ok_id)
        .bind("2020-01-02T00:00:00Z")
        .execute(ctx.state.db.pool())
        .await
        .unwrap();

    ctx.server.reset().await;
    mount_item_health(&ctx, item_get_body("ignored", None, Some(300))).await;
    mount_accounts(
        &ctx,
        vec![plaid_acct(
            "pa_mixed",
            "5550",
            "depository",
            "checking",
            100.0,
        )],
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/transactions/sync"))
        .respond_with(ScriptedResponder::new(vec![
            (
                503,
                json!({
                    "error_type": "INSTITUTION_ERROR",
                    "error_code": "INSTITUTION_UNAVAILABLE",
                    "error_message": "Institution temporarily unavailable",
                    "request_id": "req_mixed_fail"
                }),
            ),
            (
                200,
                json!({
                    "added": [],
                    "modified": [],
                    "removed": [],
                    "next_cursor": "cursor-mixed-ok",
                    "has_more": false,
                    "transactions_update_status": "UPDATED"
                }),
            ),
        ]))
        .mount(&ctx.server)
        .await;

    let summaries = plaid_sync_now_inner(&ctx.state, None).await.unwrap();
    assert_eq!(
        summaries.len(),
        2,
        "batch must return a summary for every item: {summaries:?}"
    );
    assert_eq!(summaries[0].item_id, fail_id);
    assert_eq!(summaries[0].added_count, 0);
    assert_eq!(
        summaries[0].error_code.as_deref(),
        Some("INSTITUTION_UNAVAILABLE")
    );
    assert!(summaries[0].error_message.is_some());
    assert_eq!(summaries[1].item_id, ok_id);
    assert_eq!(summaries[1].error_code, None);
    assert_eq!(summaries[1].error_message, None);
}

#[tokio::test]
async fn confirm_account_mapping_reports_initial_sync_failure_in_summary() {
    let ctx = make_ctx().await;
    configure_sandbox(&ctx).await;
    let accounts = vec![plaid_acct(
        "pa_map_fail",
        "4444",
        "depository",
        "checking",
        50.0,
    )];
    let item_id = complete_hosted_link_item(&ctx, "item-map-fail", accounts.clone()).await;
    let mappings = plaid_list_account_mapping_inner(&ctx.state, &item_id, Some(&ctx.budget.id))
        .await
        .unwrap();
    let decisions: Vec<PlaidMappingDecision> = mappings
        .into_iter()
        .map(|m| PlaidMappingDecision {
            plaid_account_id: m.plaid_account_id,
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some(m.suggested_account_type),
            tracking_mode: Some(m.suggested_tracking_mode),
        })
        .collect();
    reset_sync_phase(
        &ctx,
        &item_id,
        accounts,
        vec![(
            503,
            json!({
                "error_type": "INSTITUTION_ERROR",
                "error_code": "INSTITUTION_UNAVAILABLE",
                "error_message": "Institution temporarily unavailable",
                "request_id": "req_map_fail"
            }),
        )],
    )
    .await;

    let summary =
        plaid_confirm_account_mapping_inner(&ctx.state, &item_id, decisions, Some(&ctx.budget.id))
            .await
            .unwrap();
    assert_eq!(summary.item_id, item_id);
    assert_eq!(summary.added_count, 0);
    assert_eq!(
        summary.error_code.as_deref(),
        Some("INSTITUTION_UNAVAILABLE")
    );
    assert!(summary.error_message.is_some());
}

#[tokio::test]
async fn goals_crud_and_recurring_bills_reuse_detector() {
    let ctx = make_ctx().await;
    // Seed a monthly recurring bill on an account.
    let acct = byok_budget_lib::commands::ledger::create_account_inner(
        &ctx.state,
        &byok_budget_lib::ledger::models::CreateAccountInput {
            budget_id: ctx.budget.id.clone(),
            account_type: "checking".into(),
            name: "Checking".into(),
            mask: None,
            starting_balance_minor: Some(500_000),
            starting_balance_date: Some("2026-01-01".into()),
            include_in_budget: Some(true),
            sort_order: None,
        },
    )
    .await
    .unwrap();
    let today = Utc::now().date_naive();
    for months_ago in [2, 1, 0] {
        let d = (today - chrono::Duration::days(30 * months_ago))
            .format("%Y-%m-%d")
            .to_string();
        sqlx::query("INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, source, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, -1599, 'Netflix Subscription', 'manual', '2026-01-01', '2026-01-01')")
            .bind(uuid::Uuid::new_v4().to_string()).bind(&ctx.budget.id).bind(&acct.id).bind(&d)
            .execute(ctx.state.db.pool()).await.unwrap();
    }
    let bills = get_recurring_bills_inner(&ctx.state, &ctx.budget.id, Some(60))
        .await
        .unwrap();
    assert!(
        bills
            .iter()
            .any(|b| b.payee.to_lowercase().contains("netflix")),
        "recurring bills detected: {:?}",
        bills.iter().map(|b| &b.payee).collect::<Vec<_>>()
    );

    let cat_id: String = sqlx::query_scalar("SELECT id FROM categories WHERE budget_id = ?1 AND is_income = 0 AND is_credit_card_payment = 0 ORDER BY name LIMIT 1")
        .bind(&ctx.budget.id).fetch_one(ctx.state.db.pool()).await.unwrap();
    let future_date = (today + chrono::Duration::days(95))
        .format("%Y-%m-%d")
        .to_string();
    let g = create_savings_goal_inner(
        &ctx.state,
        &CreateSavingsGoalInput {
            budget_id: ctx.budget.id.clone(),
            name: "New Bike".into(),
            category_id: cat_id.clone(),
            target_minor: 200_000,
            target_date: Some(future_date),
        },
    )
    .await
    .unwrap();
    assert_eq!(g.target_minor, 200_000);
    assert!(g.monthly_needed_minor.is_some());

    let g2 = update_savings_goal_inner(
        &ctx.state,
        &g.id,
        &UpdateSavingsGoalInput {
            name: Some("Dream Bike".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(g2.name, "Dream Bike");

    let archived = archive_savings_goal_inner(&ctx.state, &g.id, true)
        .await
        .unwrap();
    assert!(archived.is_archived);
    assert!(
        get_savings_goals_inner(&ctx.state, &ctx.budget.id, false, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        get_savings_goals_inner(&ctx.state, &ctx.budget.id, true, None)
            .await
            .unwrap()
            .len(),
        1
    );
    delete_savings_goal_inner(&ctx.state, &g.id).await.unwrap();
    assert!(
        get_savings_goals_inner(&ctx.state, &ctx.budget.id, true, None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn pfc_mappings_never_leak_cross_budget_category_names_or_tombstoned_counts() {
    let ctx = make_ctx().await;
    let acct = byok_budget_lib::commands::ledger::create_account_inner(
        &ctx.state,
        &byok_budget_lib::ledger::models::CreateAccountInput {
            budget_id: ctx.budget.id.clone(),
            account_type: "checking".into(),
            name: "PFC Acct".into(),
            mask: None,
            starting_balance_minor: Some(10_000),
            starting_balance_date: Some("2026-01-01".into()),
            include_in_budget: Some(true),
            sort_order: None,
        },
    )
    .await
    .unwrap();

    let other = create_budget(ctx.state.db.pool(), "Other Budget", "USD")
        .await
        .unwrap();
    let (other_cat_id, other_cat_name): (String, String) = sqlx::query_as(
        "SELECT id, name FROM categories WHERE budget_id = ?1 AND name != 'Uncategorized' LIMIT 1",
    )
    .bind(&other.id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();

    let now = Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO plaid_category_mappings (pfc_primary, pfc_detailed, category_id, source, updated_at) VALUES ('CROSS_BUDGET_PFC', '', ?1, 'user', ?2)")
        .bind(&other_cat_id)
        .bind(&now)
        .execute(ctx.state.db.pool())
        .await
        .unwrap();

    // Tombstoned transaction with a distinct PFC should not appear in seen_pairs counts.
    let tomb_t = byok_budget_lib::commands::ledger::create_transaction_inner(
        &ctx.state,
        &byok_budget_lib::ledger::models::CreateTransactionInput {
            budget_id: ctx.budget.id.clone(),
            account_id: acct.id.clone(),
            posted_date: "2026-01-10".into(),
            amount_minor: -500,
            payee_name: Some("Tomb".into()),
            payee_id: None,
            memo: None,
            category_id: None,
            is_cleared: Some(true),
            source: None,
            review_status: None,
            splits: None,
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE transactions SET plaid_pfc_primary = 'TOMBSTONE_ONLY_PFC', source_deleted_at = ?2 WHERE id = ?1")
        .bind(&tomb_t.id)
        .bind(&now)
        .execute(ctx.state.db.pool())
        .await
        .unwrap();

    let overview = plaid_list_pfc_mappings_inner(&ctx.state, &ctx.budget.id)
        .await
        .unwrap();
    let cross = overview
        .mappings
        .iter()
        .find(|m| m.pfc_primary == "CROSS_BUDGET_PFC")
        .expect("mapping row still listed");
    assert_eq!(
        cross.category_name, None,
        "cross-budget category name leaked: {cross:?}"
    );
    assert!(!overview
        .mappings
        .iter()
        .any(|m| m.category_name.as_deref() == Some(other_cat_name.as_str())));
    assert!(
        !overview
            .seen_pairs
            .iter()
            .any(|p| p.pfc_primary == "TOMBSTONE_ONLY_PFC"),
        "{:?}",
        overview.seen_pairs
    );
}
