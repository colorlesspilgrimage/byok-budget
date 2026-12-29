use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine;
use byok_budget_lib::commands::ledger::create_account_inner;
use byok_budget_lib::commands::rules::create_rule_inner;
use byok_budget_lib::commands::simplefin::*;
use byok_budget_lib::db::budgets::{create_budget, Budget};
use byok_budget_lib::db::undo::undo_batch_tx;
use byok_budget_lib::db::Db;
use byok_budget_lib::ledger::models::CreateAccountInput;
use byok_budget_lib::plaid::{PlaidRuntime, RecordingBrowserOpener};
use byok_budget_lib::rules::CreateRuleInput;
use byok_budget_lib::secrets::{MemorySecretStore, SecretBackend, SecretStore, SecretsState};
use byok_budget_lib::simplefin::types::*;
use byok_budget_lib::simplefin::{
    access_url_key, decode_setup_token, HttpSimplefinApi, SimplefinApi, SimplefinRuntime,
};
use byok_budget_lib::state::AppState;
use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct SfCtx {
    _tmp: TempDir,
    db_path: PathBuf,
    server: MockServer,
    state: AppState,
    budget: Budget,
    secrets_mem: Arc<MemorySecretStore>,
    opener: Arc<RecordingBrowserOpener>,
}

async fn make_ctx() -> SfCtx {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("simplefin.db");
    let db = Db::open_at(&db_path).await.unwrap();
    let budget = create_budget(db.pool(), "SimpleFIN Budget", "USD")
        .await
        .unwrap();
    let secrets_mem = Arc::new(MemorySecretStore::new());
    let secrets = SecretsState::with_store(secrets_mem.clone(), SecretBackend::Keyring);
    let jobs = byok_budget_lib::jobs::JobRunner::new(db.pool().clone(), secrets.shared_store());
    let plaid_runtime = PlaidRuntime::production(&db, secrets.shared_store());
    let opener = Arc::new(RecordingBrowserOpener::new());
    let api = Arc::new(HttpSimplefinApi::with_allow_http_for_tests(true));
    let mut simplefin_runtime = SimplefinRuntime::with_api(api);
    simplefin_runtime.opener = opener.clone();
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
    SfCtx {
        _tmp: tmp,
        db_path,
        server,
        state,
        budget,
        secrets_mem,
        opener,
    }
}

fn access_url(ctx: &SfCtx) -> String {
    ctx.server
        .uri()
        .replacen("http://", "http://sfuser:sfpass@", 1)
        + "/simplefin"
}

fn setup_token(ctx: &SfCtx, claim_path: &str) -> String {
    let claim_url = format!("{}{}", ctx.server.uri(), claim_path);
    base64::engine::general_purpose::STANDARD.encode(claim_url)
}

async fn mount_claim(server: &MockServer, claim_path: &str, access_url: &str) {
    Mock::given(method("POST"))
        .and(path(claim_path))
        .respond_with(ResponseTemplate::new(200).set_body_string(access_url))
        .mount(server)
        .await;
}

async fn mount_accounts(server: &MockServer, access_path: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(access_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

fn sfin_tx(
    id: &str,
    posted: i64,
    amount: &str,
    description: &str,
    pending: Option<bool>,
    transacted_at: Option<i64>,
) -> Value {
    json!({
        "id": id,
        "posted": posted,
        "amount": amount,
        "description": description,
        "pending": pending,
        "transacted_at": transacted_at,
    })
}

#[allow(clippy::too_many_arguments)]
fn sfin_account(
    id: &str,
    name: &str,
    conn_id: Option<&str>,
    conn_name: Option<&str>,
    currency: Option<&str>,
    balance: Option<&str>,
    transactions: Vec<Value>,
) -> Value {
    json!({
        "id": id,
        "name": name,
        "conn_id": conn_id,
        "conn_name": conn_name,
        "currency": currency,
        "balance": balance,
        "available-balance": balance,
        "balance-date": 1_767_225_600_i64,
        "transactions": transactions,
    })
}

fn account_set(accounts: Vec<Value>, connections: Value, errlist: Value) -> Value {
    json!({
        "errlist": errlist,
        "errors": Value::Null,
        "connections": connections,
        "accounts": accounts,
    })
}

fn ts_2026_01_15() -> i64 {
    Utc.with_ymd_and_hms(2026, 1, 15, 12, 0, 0)
        .unwrap()
        .timestamp()
}

// ===========================================================================
// 1. Migration upgrade preserves rows, FKs, constraints, and indexes
// ===========================================================================

#[tokio::test]
async fn migration_0011_preserves_rows_fks_constraints_and_indexes() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("pre.db");
    let options = SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true)
        .foreign_keys(true);
    let pool: SqlitePool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;

    let migrations_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let names = [
        "0001_init.sql",
        "0002_ledger.sql",
        "0003_import_rules_backup.sql",
        "0004_ai.sql",
        "0005_ai_planner_chat.sql",
        "0006_plaid.sql",
        "0007_perf_indexes.sql",
        "0008_core_ai.sql",
        "0009_oauth_auto_refresh.sql",
        "0010_codex_oauth_account_id.sql",
    ];
    for name in names {
        let sql = std::fs::read_to_string(migrations_dir.join(name))?;
        sqlx::raw_sql(&sql).execute(&pool).await?;
    }

    sqlx::query("INSERT INTO budgets (id, name, currency_code, created_at) VALUES ('b1', 'Budget', 'USD', '2026-01-01')")
        .execute(&pool)
        .await?;
    sqlx::query(
        "INSERT INTO accounts (id, budget_id, type, name, currency_code, starting_balance_date, created_at, updated_at) \
         VALUES ('a1', 'b1', 'checking', 'Checking', 'USD', '2026-01-01', '2026-01-01', '2026-01-01')",
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        "INSERT INTO import_batches (id, budget_id, created_at) VALUES ('ib1', 'b1', '2026-01-01')",
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, source, external_id, import_batch_id, created_at, updated_at) \
         VALUES ('t1', 'b1', 'a1', '2026-01-10', -1234, 'Coffee', 'plaid', 'ext1', 'ib1', '2026-01-10', '2026-01-10')",
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        "INSERT INTO transaction_splits (id, transaction_id, category_id, amount_minor, memo, sort_order) \
         VALUES ('s1', 't1', NULL, -1234, '', 0)",
    )
    .execute(&pool)
    .await?;

    let sql11 = std::fs::read_to_string(migrations_dir.join("0011_simplefin.sql"))?;
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(&sql11).execute(&mut *tx).await?;
    tx.commit().await?;

    // Row + split + FK metadata preserved.
    let row = sqlx::query(
        "SELECT account_id, posted_date, amount_minor, raw_payee, source, external_id, import_batch_id \
         FROM transactions WHERE id = 't1'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(row.try_get::<String, _>("account_id")?, "a1");
    assert_eq!(row.try_get::<i64, _>("amount_minor")?, -1234);
    assert_eq!(row.try_get::<String, _>("source")?, "plaid");
    assert_eq!(row.try_get::<String, _>("external_id")?, "ext1");
    assert_eq!(
        row.try_get::<Option<String>, _>("import_batch_id")?,
        Some("ib1".to_string())
    );
    let split_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transaction_splits WHERE transaction_id = 't1'")
            .fetch_one(&pool)
            .await?;
    assert_eq!(split_count, 1);

    let fk_violations: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pragma_foreign_key_check")
        .fetch_one(&pool)
        .await?;
    assert_eq!(fk_violations, 0);

    // The temporary split backup table must be gone and FK enforcement still on.
    let backup_tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_transaction_splits_backup'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(backup_tables, 0, "temp split backup table must be dropped");
    let fk_enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&pool)
        .await?;
    assert_eq!(
        fk_enabled, 1,
        "foreign_keys must stay enforced after migration"
    );

    // 'simplefin' source accepted; bogus source rejected by CHECK.
    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, source, created_at, updated_at) \
         VALUES ('t_sf', 'b1', 'a1', '2026-01-11', -100, 'simplefin', '2026-01-11', '2026-01-11')",
    )
    .execute(&pool)
    .await?;
    let bogus = sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, source, created_at, updated_at) \
         VALUES ('t_bad', 'b1', 'a1', '2026-01-11', -100, 'bogus', '2026-01-11', '2026-01-11')",
    )
    .execute(&pool)
    .await;
    assert!(bogus.is_err(), "bogus source must be rejected");

    // Foreign keys still enforced after the rebuild.
    let bad_split = sqlx::query(
        "INSERT INTO transaction_splits (id, transaction_id, category_id, amount_minor, memo, sort_order) \
         VALUES ('s_bad', 'missing_tx', NULL, -1, '', 0)",
    )
    .execute(&pool)
    .await;
    assert!(bad_split.is_err(), "split FK must be enforced");
    let bad_txn = sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, source, created_at, updated_at) \
         VALUES ('t_bad_fk', 'b1', 'missing_account', '2026-01-11', -100, 'simplefin', '2026-01-11', '2026-01-11')",
    )
    .execute(&pool)
    .await;
    assert!(bad_txn.is_err(), "transaction account FK must be enforced");

    let expected_indexes = [
        "ux_transactions_account_external",
        "idx_transactions_account_date",
        "idx_transactions_budget_date",
        "idx_transactions_import_hash",
        "idx_transactions_transfer_pair",
        "idx_transactions_category",
        "idx_transactions_account_import_hash",
        "idx_transactions_import_batch",
        "idx_transactions_budget_review",
        "idx_transactions_ai_suggestions",
        "ix_txn_ext",
        "ix_txn_pending_txn",
        "ix_txn_manual_amt",
        "ix_txn_b_date_id_live",
        "ix_txn_b_rev_live",
        "ix_txn_bal_cov",
    ];
    let index_names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'transactions'",
    )
    .fetch_all(&pool)
    .await?;
    for idx in expected_indexes {
        assert!(
            index_names.iter().any(|n| n == idx),
            "missing index {idx}; have {index_names:?}"
        );
    }
    let col_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM pragma_table_info('transactions')")
            .fetch_one(&pool)
            .await?;
    assert_eq!(col_count, 32);
    Ok(())
}

// ===========================================================================
// 2. Token claim + connect flow, secret isolation
// ===========================================================================

#[tokio::test]
async fn connect_claim_stores_secret_only_in_secret_store_and_never_leaks_it() {
    let ctx = make_ctx().await;
    let access = access_url(&ctx);
    let accounts_body = account_set(
        vec![
            sfin_account(
                "sf_chk",
                "Checking",
                Some("conn_1"),
                None,
                Some("USD"),
                Some("1250.00"),
                vec![sfin_tx(
                    "t_1",
                    ts_2026_01_15(),
                    "-45.00",
                    "Cafe",
                    Some(false),
                    None,
                )],
            ),
            sfin_account(
                "sf_card",
                "Credit Card",
                None,
                Some("Card Co"),
                Some("USD"),
                Some("-200.00"),
                vec![],
            ),
        ],
        json!([{ "conn_id": "conn_1", "name": "Test Bank", "org_name": "Test Org" }]),
        json!([]),
    );
    mount_claim(&ctx.server, "/claim/flow", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", accounts_body).await;
    let token = setup_token(&ctx, "/claim/flow");
    let res = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    assert_eq!(res.institution_name, "Test Bank");
    assert_eq!(res.account_count, 2);

    // Secret stored in SecretStore under the namespaced key.
    let stored = ctx
        .secrets_mem
        .get_secret(&access_url_key(&res.connection_id))
        .unwrap();
    assert_eq!(stored.as_deref(), Some(access.as_str()));

    // SQLite tables contain only the non-secret origin, never the Access URL or password.
    let conn_dump: String = sqlx::query_scalar(
        "SELECT connection_id || '|' || label || '|' || server_origin || '|' || COALESCE(last_error_message, '') \
         FROM simplefin_connections",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    let acct_dump: String = sqlx::query_scalar(
        "SELECT COALESCE(group_concat(COALESCE(name, '') || '|' || COALESCE(institution_name, '') || '|' || COALESCE(currency, ''), ';'), '') \
         FROM simplefin_accounts",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    for dump in [&conn_dump, &acct_dump] {
        assert!(!dump.contains("sfpass"), "password leaked: {dump}");
        assert!(!dump.contains(&access), "access URL leaked: {dump}");
    }
    let origin: String = sqlx::query_scalar(
        "SELECT server_origin FROM simplefin_connections WHERE connection_id = ?1",
    )
    .bind(&res.connection_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert!(
        !origin.contains("sfuser"),
        "origin must not embed credentials"
    );
    assert!(!origin.contains("sfpass"));

    // Raw DB file bytes also never contain the credential.
    for suffix in ["", "-wal"] {
        let mut p = ctx.db_path.clone().into_os_string();
        p.push(suffix);
        let p = PathBuf::from(p);
        if let Ok(bytes) = std::fs::read(&p) {
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("sfpass"), "password leaked into {p:?}");
            assert!(!text.contains(&access), "access URL leaked into {p:?}");
        }
    }

    // IPC view JSON never contains the secret.
    let views = simplefin_list_connections_inner(&ctx.state).await.unwrap();
    assert_eq!(views.len(), 1);
    let json_text = serde_json::to_string(&views).unwrap();
    assert!(!json_text.contains("sfpass"));
    assert!(!json_text.contains(&access));
    assert!(!json_text.contains("sfuser"));
    assert_eq!(views[0].linked_account_count, 0);
}

// ===========================================================================
// 3. Mapping + initial sync (create_new + link_existing, rules, currency)
// ===========================================================================

#[tokio::test]
async fn mapping_initial_sync_imports_signs_dates_categories_and_skips_ignored_currency() {
    let ctx = make_ctx().await;
    let ts = ts_2026_01_15();
    let accounts_body = account_set(
        vec![
            sfin_account(
                "sf_chk",
                "Main Checking",
                Some("conn_1"),
                None,
                Some("USD"),
                Some("1250.00"),
                vec![
                    sfin_tx(
                        "t_rule",
                        ts,
                        "-45.00",
                        "Special Rule Cafe",
                        Some(false),
                        None,
                    ),
                    sfin_tx(
                        "t_income",
                        ts,
                        "1250.00",
                        "Employer Payroll",
                        Some(false),
                        None,
                    ),
                    sfin_tx("t_round", ts, "10.005", "Rounding Test", Some(false), None),
                ],
            ),
            sfin_account(
                "sf_cc",
                "Visa Card",
                Some("conn_1"),
                None,
                Some("USD"),
                Some("-200.00"),
                vec![sfin_tx(
                    "t_cc",
                    ts,
                    "-50.00",
                    "Visa Purchase",
                    Some(false),
                    None,
                )],
            ),
            sfin_account(
                "sf_eur",
                "Euro Savings",
                Some("conn_1"),
                None,
                Some("EUR"),
                Some("100.00"),
                vec![sfin_tx(
                    "t_eur",
                    ts,
                    "-10.00",
                    "Euro Charge",
                    Some(false),
                    None,
                )],
            ),
            sfin_account(
                "sf_ign",
                "Old Loan",
                Some("conn_1"),
                None,
                Some("USD"),
                Some("-5000.00"),
                vec![sfin_tx(
                    "t_ign",
                    ts,
                    "-99.00",
                    "Ignored Loan Payment",
                    Some(false),
                    None,
                )],
            ),
        ],
        json!([{ "conn_id": "conn_1", "name": "Test Bank" }]),
        json!([]),
    );

    let access = access_url(&ctx);
    mount_claim(&ctx.server, "/claim/map", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", accounts_body).await;
    let token = setup_token(&ctx, "/claim/map");
    let conn = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    assert_eq!(conn.account_count, 4);

    // Existing local credit card account to exercise link_existing.
    let local_cc = create_account_inner(
        &ctx.state,
        &CreateAccountInput {
            budget_id: ctx.budget.id.clone(),
            account_type: "credit_card".to_string(),
            name: "Visa Card".to_string(),
            mask: None,
            starting_balance_minor: Some(0),
            starting_balance_date: Some("2026-01-01".to_string()),
            include_in_budget: Some(true),
            sort_order: None,
        },
    )
    .await
    .unwrap();

    let mapping =
        simplefin_list_account_mapping_inner(&ctx.state, &conn.connection_id, Some(&ctx.budget.id))
            .await
            .unwrap();
    let by_id = |id: &str| {
        mapping
            .iter()
            .find(|m| m.simplefin_account_id == id)
            .unwrap()
    };
    assert_eq!(by_id("sf_chk").suggested_account_type, "checking");
    assert_eq!(by_id("sf_chk").suggested_action, "create_new");
    assert_eq!(by_id("sf_cc").suggested_account_type, "credit_card");
    assert_eq!(by_id("sf_cc").suggested_action, "link_existing");
    assert_eq!(
        by_id("sf_cc").suggested_local_account_id.as_deref(),
        Some(local_cc.id.as_str())
    );
    assert_eq!(by_id("sf_eur").suggested_account_type, "savings");
    assert_eq!(by_id("sf_ign").suggested_account_type, "loan");

    // User rule: payee contains "Special Rule" -> first non-income/non-cc category.
    let rule_cat: String = sqlx::query_scalar(
        "SELECT id FROM categories WHERE budget_id = ?1 AND is_income = 0 AND is_credit_card_payment = 0 ORDER BY name LIMIT 1",
    )
    .bind(&ctx.budget.id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    create_rule_inner(
        &ctx.state,
        &CreateRuleInput {
            budget_id: ctx.budget.id.clone(),
            name: Some("Special Rule".into()),
            priority: Some(1),
            conditions: json!({
                "match": "all",
                "conditions": [{ "field": "payee", "op": "contains", "value": "Special Rule" }]
            }),
            actions: json!({ "category_id": rule_cat }),
            enabled: Some(true),
            source: Some("user".into()),
        },
    )
    .await
    .unwrap();

    let decisions = vec![
        SimplefinMappingDecision {
            simplefin_account_id: "sf_chk".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        },
        SimplefinMappingDecision {
            simplefin_account_id: "sf_cc".into(),
            action: "link_existing".into(),
            local_account_id: Some(local_cc.id.clone()),
            account_type: None,
            tracking_mode: Some("budget".into()),
        },
        SimplefinMappingDecision {
            simplefin_account_id: "sf_eur".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("savings".into()),
            tracking_mode: Some("budget".into()),
        },
        SimplefinMappingDecision {
            simplefin_account_id: "sf_ign".into(),
            action: "ignore".into(),
            local_account_id: None,
            account_type: None,
            tracking_mode: None,
        },
    ];
    let summary = simplefin_confirm_account_mapping_inner(
        &ctx.state,
        &conn.connection_id,
        decisions,
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();
    assert_eq!(summary.status, "ok");
    assert_eq!(summary.added_count, 4);
    assert_eq!(summary.skipped_currency_count, 1);

    let chk_local: String = sqlx::query_scalar(
        "SELECT linked_local_account_id FROM simplefin_accounts WHERE simplefin_account_id = 'sf_chk'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    let row = sqlx::query(
        "SELECT source, external_id, posted_date, amount_minor, category_id, review_status, account_id, raw_payee \
         FROM transactions WHERE external_id = 't_rule'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(row.try_get::<String, _>("source").unwrap(), "simplefin");
    assert_eq!(row.try_get::<String, _>("external_id").unwrap(), "t_rule");
    assert_eq!(
        row.try_get::<String, _>("posted_date").unwrap(),
        "2026-01-15"
    );
    assert_eq!(row.try_get::<i64, _>("amount_minor").unwrap(), -4500);
    assert_eq!(
        row.try_get::<Option<String>, _>("category_id")
            .unwrap()
            .as_deref(),
        Some(rule_cat.as_str())
    );
    assert_eq!(row.try_get::<String, _>("review_status").unwrap(), "ok");
    assert_eq!(row.try_get::<String, _>("account_id").unwrap(), chk_local);
    assert_eq!(
        row.try_get::<String, _>("raw_payee").unwrap(),
        "Special Rule Cafe"
    );

    // Positive amount stays positive (no Plaid sign flip).
    let income: (i64, Option<String>, String) = sqlx::query_as(
        "SELECT amount_minor, category_id, review_status FROM transactions WHERE external_id = 't_income'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(income.0, 125_000);
    let uncat_id: String = sqlx::query_scalar(
        "SELECT id FROM categories WHERE budget_id = ?1 AND name = 'Uncategorized'",
    )
    .bind(&ctx.budget.id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(income.1.as_deref(), Some(uncat_id.as_str()));
    assert_eq!(income.2, "needs_review");

    // Midpoint rounding away from zero, no sign flip.
    let round_amt: i64 =
        sqlx::query_scalar("SELECT amount_minor FROM transactions WHERE external_id = 't_round'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(round_amt, 1001);

    // Credit card mapped to the linked local account, sign preserved.
    let cc_row: (String, i64) = sqlx::query_as(
        "SELECT account_id, amount_minor FROM transactions WHERE external_id = 't_cc'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(cc_row.0, local_cc.id);
    assert_eq!(cc_row.1, -5000);

    // Ignored and currency-mismatched accounts imported nothing.
    let ign_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE external_id IN ('t_ign', 't_eur')",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(ign_count, 0);

    // Default category list; linked local balance reflects imported sum.
    let views = simplefin_list_connections_inner(&ctx.state).await.unwrap();
    assert_eq!(views[0].linked_account_count, 3);
    let chk_view = views[0]
        .accounts
        .iter()
        .find(|a| a.simplefin_account_id == "sf_chk")
        .unwrap();
    assert_eq!(chk_view.local_balance_minor, Some(-4500 + 125_000 + 1001));
    assert_eq!(views[0].last_sync_summary.as_ref().unwrap().added_count, 4);
}

// ===========================================================================
// 4. Idempotency + user edit protection + revision bump
// ===========================================================================

#[tokio::test]
async fn second_sync_is_idempotent_and_preserves_user_edited_fields() {
    let ctx = make_ctx().await;
    let ts = ts_2026_01_15();
    let body = account_set(
        vec![sfin_account(
            "sf_chk",
            "Checking",
            Some("conn_1"),
            None,
            Some("USD"),
            Some("100.00"),
            vec![sfin_tx(
                "idem_t1",
                ts,
                "-12.34",
                "Coffee Shop",
                Some(false),
                None,
            )],
        )],
        json!([{ "conn_id": "conn_1", "name": "Test Bank" }]),
        json!([]),
    );
    let access = access_url(&ctx);
    mount_claim(&ctx.server, "/claim/idem", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", body.clone()).await;
    let token = setup_token(&ctx, "/claim/idem");
    let conn = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    let decisions = vec![SimplefinMappingDecision {
        simplefin_account_id: "sf_chk".into(),
        action: "create_new".into(),
        local_account_id: None,
        account_type: Some("checking".into()),
        tracking_mode: Some("budget".into()),
    }];
    let first = simplefin_confirm_account_mapping_inner(
        &ctx.state,
        &conn.connection_id,
        decisions,
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();
    assert_eq!(first.added_count, 1);
    let rev1: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(&ctx.budget.id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert!(rev1 >= 1, "revision bumped on first import");

    let second = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(second.status, "ok");
    assert_eq!(second.added_count, 0);
    assert_eq!(second.modified_count, 0);
    let rev2: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(&ctx.budget.id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(rev2, rev1, "no-op sync must not bump revision");

    // Simulate a user edit to the amount; a re-sync must not overwrite it.
    sqlx::query(
        "UPDATE transactions SET amount_minor = -999, user_edited_fields_json = '[\"amount_minor\"]' \
         WHERE external_id = 'idem_t1'",
    )
    .execute(ctx.state.db.pool())
    .await
    .unwrap();
    let third = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(third.added_count, 0);
    assert_eq!(third.modified_count, 0);
    let amt: i64 =
        sqlx::query_scalar("SELECT amount_minor FROM transactions WHERE external_id = 'idem_t1'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(amt, -999, "user-edited amount preserved");
    let rev3: i64 = sqlx::query_scalar("SELECT revision FROM budgets WHERE id = ?1")
        .bind(&ctx.budget.id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(rev3, rev1);
}

// ===========================================================================
// 5. Pending handling and pending -> posted merge
// ===========================================================================

#[tokio::test]
async fn pending_skipped_by_default_and_merged_into_posted_when_enabled() {
    let ctx = make_ctx().await;
    let ts = ts_2026_01_15();
    let connections = json!([{ "conn_id": "conn_1", "name": "Test Bank" }]);
    let phase_a = account_set(
        vec![sfin_account(
            "sf_chk",
            "Checking",
            Some("conn_1"),
            None,
            Some("USD"),
            Some("100.00"),
            vec![
                sfin_tx("post1", ts, "-7.00", "Posted Lunch", Some(false), None),
                sfin_tx("p1", 0, "-5.00", "Pending Coffee", Some(true), Some(ts)),
            ],
        )],
        connections.clone(),
        json!([]),
    );
    let access = access_url(&ctx);
    mount_claim(&ctx.server, "/claim/pend", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", phase_a).await;
    let token = setup_token(&ctx, "/claim/pend");
    let conn = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    let decisions = vec![SimplefinMappingDecision {
        simplefin_account_id: "sf_chk".into(),
        action: "create_new".into(),
        local_account_id: None,
        account_type: Some("checking".into()),
        tracking_mode: Some("budget".into()),
    }];
    let first = simplefin_confirm_account_mapping_inner(
        &ctx.state,
        &conn.connection_id,
        decisions,
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();
    assert_eq!(first.added_count, 1, "pending skipped by default");
    let pending_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transactions WHERE external_id = 'p1'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(pending_count, 0);

    // Enable pending and re-sync the same fixture -> pending row inserted as pending=1.
    simplefin_save_config_inner(
        &ctx.state,
        SimplefinConfigPatch {
            include_pending: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let second = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(second.added_count, 1);
    let p_row: (i64, i64, String) = sqlx::query_as(
        "SELECT pending, is_cleared, posted_date FROM transactions WHERE external_id = 'p1'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(p_row.0, 1);
    assert_eq!(p_row.1, 0);
    assert_eq!(p_row.2, "2026-01-15");

    // Next response replaces p1 with a posted transaction (same amount, 1 day apart).
    ctx.server.reset().await;
    let phase_b = account_set(
        vec![sfin_account(
            "sf_chk",
            "Checking",
            Some("conn_1"),
            None,
            Some("USD"),
            Some("95.00"),
            vec![
                sfin_tx("post1", ts, "-7.00", "Posted Lunch", Some(false), None),
                sfin_tx(
                    "post_p1",
                    ts + 86_400,
                    "-5.00",
                    "Pending Coffee Posted",
                    Some(false),
                    None,
                ),
            ],
        )],
        connections,
        json!([]),
    );
    mount_accounts(&ctx.server, "/simplefin/accounts", phase_b).await;
    let third = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(third.status, "ok");
    assert_eq!(third.added_count, 0);
    assert_eq!(third.modified_count, 0);
    assert_eq!(third.merged_pending_count, 1);
    let rows = sqlx::query(
        "SELECT external_id, pending, is_cleared, amount_minor FROM transactions \
         WHERE external_id IN ('p1', 'post_p1')",
    )
    .fetch_all(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "pending row merged in place, no duplicate");
    assert_eq!(
        rows[0].try_get::<String, _>("external_id").unwrap(),
        "post_p1"
    );
    assert_eq!(rows[0].try_get::<i64, _>("pending").unwrap(), 0);
    assert_eq!(rows[0].try_get::<i64, _>("is_cleared").unwrap(), 1);
    assert_eq!(rows[0].try_get::<i64, _>("amount_minor").unwrap(), -500);
}

// ===========================================================================
// 6. Reauth (HTTP 403 and errlist con.auth) + reconnect
// ===========================================================================

#[tokio::test]
async fn reauth_on_http_403_and_errlist_and_reconnect_restores_active() {
    let ctx = make_ctx().await;
    let body = account_set(
        vec![sfin_account(
            "sf_chk",
            "Checking",
            Some("conn_1"),
            None,
            Some("USD"),
            Some("100.00"),
            vec![],
        )],
        json!([{ "conn_id": "conn_1", "name": "Test Bank" }]),
        json!([]),
    );
    let access = access_url(&ctx);
    mount_claim(&ctx.server, "/claim/reauth", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", body.clone()).await;
    let token = setup_token(&ctx, "/claim/reauth");
    let conn = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    simplefin_confirm_account_mapping_inner(
        &ctx.state,
        &conn.connection_id,
        vec![SimplefinMappingDecision {
            simplefin_account_id: "sf_chk".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();

    // HTTP 403 -> needs_reauth summary + status.
    ctx.server.reset().await;
    Mock::given(method("GET"))
        .and(path("/simplefin/accounts"))
        .respond_with(ResponseTemplate::new(403).set_body_string("Forbidden"))
        .mount(&ctx.server)
        .await;
    let s1 = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(s1.status, "needs_reauth");
    let (status, code): (String, Option<String>) = sqlx::query_as(
        "SELECT status, last_error_code FROM simplefin_connections WHERE connection_id = ?1",
    )
    .bind(&conn.connection_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(status, "needs_reauth");
    assert_eq!(code.as_deref(), Some("HTTP_403"));

    // errlist con.auth -> needs_reauth summary + code.
    ctx.server.reset().await;
    mount_accounts(
        &ctx.server,
        "/simplefin/accounts",
        account_set(
            vec![],
            json!([]),
            json!([{ "code": "con.auth", "msg": "Access denied" }]),
        ),
    )
    .await;
    let s2 = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(s2.status, "needs_reauth");
    let (status2, code2): (String, Option<String>) = sqlx::query_as(
        "SELECT status, last_error_code FROM simplefin_connections WHERE connection_id = ?1",
    )
    .bind(&conn.connection_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(status2, "needs_reauth");
    assert_eq!(code2.as_deref(), Some("con.auth"));

    // Reconnect with a new setup token restores active status and updates secret.
    ctx.server.reset().await;
    let new_access = format!(
        "{}/simplefin",
        ctx.server
            .uri()
            .replacen("http://", "http://newuser:newpass@", 1)
    );
    mount_claim(&ctx.server, "/claim/reconnect", &new_access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", body).await;
    let new_token = setup_token(&ctx, "/claim/reconnect");
    let reconnected = simplefin_reconnect_token_inner(&ctx.state, &conn.connection_id, &new_token)
        .await
        .unwrap();
    assert_eq!(reconnected.status, "ok");
    let (status3, code3): (String, Option<String>) = sqlx::query_as(
        "SELECT status, last_error_code FROM simplefin_connections WHERE connection_id = ?1",
    )
    .bind(&conn.connection_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(status3, "active");
    assert_eq!(code3, None);
    assert_eq!(
        ctx.secrets_mem
            .get_secret(&access_url_key(&conn.connection_id))
            .unwrap()
            .as_deref(),
        Some(new_access.as_str())
    );

    // Failed reconnect claim leaves the stored secret and status untouched.
    ctx.server.reset().await;
    Mock::given(method("POST"))
        .and(path("/claim/bad"))
        .respond_with(ResponseTemplate::new(403).set_body_string("used"))
        .mount(&ctx.server)
        .await;
    let bad_token = setup_token(&ctx, "/claim/bad");
    let err = simplefin_reconnect_token_inner(&ctx.state, &conn.connection_id, &bad_token)
        .await
        .unwrap_err();
    assert_eq!(err.code, "validation_error");
    assert_eq!(
        ctx.secrets_mem
            .get_secret(&access_url_key(&conn.connection_id))
            .unwrap()
            .as_deref(),
        Some(new_access.as_str())
    );
    let status4: String =
        sqlx::query_scalar("SELECT status FROM simplefin_connections WHERE connection_id = ?1")
            .bind(&conn.connection_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(status4, "active");
}

// ===========================================================================
// 7. Transient error: consecutive_errors bump, status active, data unchanged
// ===========================================================================

#[tokio::test]
async fn transient_http_500_bumps_consecutive_errors_and_keeps_status_active() {
    let ctx = make_ctx().await;
    let ts = ts_2026_01_15();
    let body = account_set(
        vec![sfin_account(
            "sf_chk",
            "Checking",
            Some("conn_1"),
            None,
            Some("USD"),
            Some("100.00"),
            vec![sfin_tx("t1", ts, "-10.00", "Shop", Some(false), None)],
        )],
        json!([{ "conn_id": "conn_1", "name": "Test Bank" }]),
        json!([]),
    );
    let access = access_url(&ctx);
    mount_claim(&ctx.server, "/claim/tr", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", body.clone()).await;
    let token = setup_token(&ctx, "/claim/tr");
    let conn = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    simplefin_confirm_account_mapping_inner(
        &ctx.state,
        &conn.connection_id,
        vec![SimplefinMappingDecision {
            simplefin_account_id: "sf_chk".into(),
            action: "create_new".into(),
            local_account_id: None,
            account_type: Some("checking".into()),
            tracking_mode: Some("budget".into()),
        }],
        Some(&ctx.budget.id),
    )
    .await
    .unwrap();
    let tx_count_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM transactions")
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();

    ctx.server.reset().await;
    Mock::given(method("GET"))
        .and(path("/simplefin/accounts"))
        .respond_with(ResponseTemplate::new(500).set_body_string("server error"))
        .mount(&ctx.server)
        .await;
    let err = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap_err();
    assert_eq!(err.code, "simplefin_api_error");
    let hits = ctx
        .server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/simplefin/accounts")
        .count();
    assert_eq!(hits, 3, "bounded retries before giving up");

    let (status, errors, code): (String, i64, Option<String>) = sqlx::query_as(
        "SELECT status, consecutive_errors, last_error_code FROM simplefin_connections WHERE connection_id = ?1",
    )
    .bind(&conn.connection_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(status, "active");
    assert!(errors >= 1);
    assert_eq!(code.as_deref(), Some("HTTP_500"));
    let tx_count_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM transactions")
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(tx_count_after, tx_count_before);

    // Recovery clears consecutive_errors.
    ctx.server.reset().await;
    mount_accounts(&ctx.server, "/simplefin/accounts", body).await;
    let ok = simplefin_sync_now_inner(&ctx.state, Some(&conn.connection_id))
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(ok.status, "ok");
    let (status2, errors2, code2): (String, i64, Option<String>) = sqlx::query_as(
        "SELECT status, consecutive_errors, last_error_code FROM simplefin_connections WHERE connection_id = ?1",
    )
    .bind(&conn.connection_id)
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(status2, "active");
    assert_eq!(errors2, 0);
    assert_eq!(code2, None);
}

// ===========================================================================
// 8. Disconnect keep_history and delete_imported_history + undo
// ===========================================================================

#[tokio::test]
async fn disconnect_keep_history_keeps_transactions_removes_connection_and_secret() {
    let ctx = make_ctx().await;
    let ts = ts_2026_01_15();
    let body = account_set(
        vec![sfin_account(
            "sf_chk",
            "Checking",
            Some("conn_1"),
            None,
            Some("USD"),
            Some("100.00"),
            vec![sfin_tx("t1", ts, "-10.00", "Shop", Some(false), None)],
        )],
        json!([{ "conn_id": "conn_1", "name": "Test Bank" }]),
        json!([]),
    );
    let access = access_url(&ctx);
    mount_claim(&ctx.server, "/claim/keep", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", body).await;
    let token = setup_token(&ctx, "/claim/keep");
    let conn = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    simplefin_confirm_account_mapping_inner(
        &ctx.state,
        &conn.connection_id,
        vec![SimplefinMappingDecision {
            simplefin_account_id: "sf_chk".into(),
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
        sqlx::query_scalar("SELECT linked_local_account_id FROM simplefin_accounts LIMIT 1")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    let res =
        simplefin_disconnect_connection_inner(&ctx.state, &conn.connection_id, "keep_history")
            .await
            .unwrap();
    assert_eq!(res.deleted_transaction_count, 0);
    assert!(res.undo_batch_id.is_none());
    assert!(res.note.is_some());
    let conn_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM simplefin_connections")
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(conn_count, 0);
    let acct_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM simplefin_accounts")
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(acct_count, 0);
    let tx_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE source = 'simplefin' AND external_id = 't1'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(tx_count, 1);
    let local_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE id = ?1")
        .bind(&local_id)
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(local_count, 1);
    assert!(ctx
        .secrets_mem
        .get_secret(&access_url_key(&conn.connection_id))
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn disconnect_delete_imported_history_only_removes_simplefin_rows_and_is_undoable() {
    let ctx = make_ctx().await;
    let ts = ts_2026_01_15();
    let body = account_set(
        vec![sfin_account(
            "sf_chk",
            "Checking",
            Some("conn_1"),
            None,
            Some("USD"),
            Some("100.00"),
            vec![
                sfin_tx("t1", ts, "-10.00", "Shop One", Some(false), None),
                sfin_tx("t2", ts, "-20.00", "Shop Two", Some(false), None),
            ],
        )],
        json!([{ "conn_id": "conn_1", "name": "Test Bank" }]),
        json!([]),
    );
    let access = access_url(&ctx);
    mount_claim(&ctx.server, "/claim/del", &access).await;
    mount_accounts(&ctx.server, "/simplefin/accounts", body).await;
    let token = setup_token(&ctx, "/claim/del");
    let conn = simplefin_connect_token_inner(&ctx.state, &token, Some(&ctx.budget.id))
        .await
        .unwrap();
    simplefin_confirm_account_mapping_inner(
        &ctx.state,
        &conn.connection_id,
        vec![SimplefinMappingDecision {
            simplefin_account_id: "sf_chk".into(),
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
        sqlx::query_scalar("SELECT linked_local_account_id FROM simplefin_accounts LIMIT 1")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    // Manual row on the same account must survive; add a split to one SimpleFIN row for undo.
    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, source, created_at, updated_at) \
         VALUES ('manual_keep', ?1, ?2, '2026-01-15', -500, 'Manual Row', 'manual', '2026-01-15', '2026-01-15')",
    )
    .bind(&ctx.budget.id)
    .bind(&local_id)
    .execute(ctx.state.db.pool())
    .await
    .unwrap();
    let t1_id: String = sqlx::query_scalar("SELECT id FROM transactions WHERE external_id = 't1'")
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO transaction_splits (id, transaction_id, category_id, amount_minor, memo, sort_order) \
         VALUES ('split1', ?1, NULL, -1000, '', 0)",
    )
    .bind(&t1_id)
    .execute(ctx.state.db.pool())
    .await
    .unwrap();

    let res = simplefin_disconnect_connection_inner(
        &ctx.state,
        &conn.connection_id,
        "delete_imported_history",
    )
    .await
    .unwrap();
    assert_eq!(res.deleted_transaction_count, 2);
    let batch_id = res.undo_batch_id.clone().expect("undo batch created");
    let remaining_sf: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transactions WHERE source = 'simplefin'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(remaining_sf, 0);
    let manual_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE id = 'manual_keep' AND source = 'manual'",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(manual_count, 1);
    let split_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM transaction_splits")
        .fetch_one(ctx.state.db.pool())
        .await
        .unwrap();
    assert_eq!(split_count, 0);
    let batch_source: String =
        sqlx::query_scalar("SELECT source FROM change_batches WHERE id = ?1")
            .bind(&batch_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(batch_source, "import");

    // Undo restores SimpleFIN transactions and split, leaving manual row intact.
    {
        let mut tx = ctx.state.db.pool().begin().await.unwrap();
        undo_batch_tx(&mut tx, &batch_id).await.unwrap();
        tx.commit().await.unwrap();
    }
    let restored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions WHERE source = 'simplefin' AND external_id IN ('t1', 't2')",
    )
    .fetch_one(ctx.state.db.pool())
    .await
    .unwrap();
    assert_eq!(restored, 2);
    let restored_split: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transaction_splits WHERE transaction_id = ?1")
            .bind(&t1_id)
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(restored_split, 1);
    let manual_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM transactions WHERE id = 'manual_keep'")
            .fetch_one(ctx.state.db.pool())
            .await
            .unwrap();
    assert_eq!(manual_after, 1);
}

// ===========================================================================
// 9. Config validation + external bridge opener
// ===========================================================================

#[tokio::test]
async fn config_validation_rejects_unsafe_intervals_windows_and_opens_bridge() {
    let ctx = make_ctx().await;
    let cfg = simplefin_get_config_inner(&ctx.state).await.unwrap();
    assert_eq!(cfg.history_days, 90);
    assert!(!cfg.include_pending);
    assert!(cfg.auto_sync_enabled);
    assert_eq!(cfg.sync_interval_minutes, 1440);

    for bad_interval in [0, 1, 59] {
        let err = simplefin_save_config_inner(
            &ctx.state,
            SimplefinConfigPatch {
                sync_interval_minutes: Some(bad_interval),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "validation_error", "interval {bad_interval}");
    }
    for bad_window in [0, -5, 91, 365] {
        let err = simplefin_save_config_inner(
            &ctx.state,
            SimplefinConfigPatch {
                history_days: Some(bad_window),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "validation_error", "history_days {bad_window}");
    }
    let saved = simplefin_save_config_inner(
        &ctx.state,
        SimplefinConfigPatch {
            history_days: Some(30),
            include_pending: Some(true),
            auto_sync_enabled: Some(false),
            sync_interval_minutes: Some(60),
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.history_days, 30);
    assert!(saved.include_pending);
    assert!(!saved.auto_sync_enabled);
    assert_eq!(saved.sync_interval_minutes, 60);
    let reloaded = simplefin_get_config_inner(&ctx.state).await.unwrap();
    assert_eq!(reloaded.history_days, 30);
    assert!(reloaded.include_pending);
    assert!(!reloaded.auto_sync_enabled);

    simplefin_open_bridge_inner(&ctx.state).await.unwrap();
    assert_eq!(
        ctx.opener.opened_urls(),
        vec!["https://beta-bridge.simplefin.org/".to_string()]
    );
}

// ===========================================================================
// 10. Setup token and claim URL validation (production defaults)
// ===========================================================================

#[test]
fn setup_token_and_production_claim_url_validation_rejects_unsafe_inputs() {
    let enc = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    assert!(decode_setup_token("not-valid-base64!!!").is_err());
    assert!(decode_setup_token(&enc("http://bridge.example/claim")).is_err());
    assert!(decode_setup_token(&enc("ftp://bridge.example/claim")).is_err());
    assert!(decode_setup_token(&enc("https://user:pass@bridge.example/claim")).is_err());
    assert!(decode_setup_token(&enc("https://127.0.0.1/claim")).is_err());
    assert!(decode_setup_token(&enc("https://10.0.0.5/claim")).is_err());
    assert!(decode_setup_token(&enc("https://192.168.1.10/claim")).is_err());
    assert!(decode_setup_token(&enc("https://169.254.1.1/claim")).is_err());
    assert!(decode_setup_token(&enc("https://0.0.0.0/claim")).is_err());
    assert!(decode_setup_token(&enc("https://[::1]/claim")).is_err());
    assert!(decode_setup_token(&enc("https://[fe80::1]/claim")).is_err());
    assert!(decode_setup_token(&enc("https://[fc00::1]/claim")).is_err());
    assert!(decode_setup_token(&enc("https://bridge.example/claim")).is_ok());
    // Whitespace around the token is trimmed before decoding.
    let padded = format!("  {}\n", enc("https://bridge.example/claim"));
    assert!(decode_setup_token(&padded).is_ok());
}

#[tokio::test]
async fn production_client_rejects_insecure_claim_urls_before_any_http() {
    let client = HttpSimplefinApi::production();
    for bad in [
        "http://bridge.example/claim",
        "https://user:pass@bridge.example/claim",
        "https://127.0.0.1/claim",
        "https://10.1.2.3/claim",
        "https://[::1]/claim",
        "not a url",
    ] {
        let err = client.claim_access_url(bad).await.unwrap_err();
        assert!(
            matches!(
                err,
                byok_budget_lib::simplefin::SimplefinError::InvalidInput(_)
            ),
            "expected InvalidInput for {bad}, got {err:?}"
        );
    }
}
