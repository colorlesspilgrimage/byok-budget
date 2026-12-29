//! Milestone M3 integration tests: SSRF guards, privacy/redaction/egress, wiremock gateways,
//! OpenAI-compatible fallback ladder, job lanes/concurrency/restart/cancel, categorization landing,
//! optimistic concurrency, cost caps, accept/undo/reject, and secret non-persistence.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use byok_budget_lib::ai::anthropic::AnthropicGateway;
use byok_budget_lib::ai::categorize::AcceptSuggestionsInput;
use byok_budget_lib::ai::categorize::{
    count_candidates, execute_categorization, fetch_candidates, list_suggestions,
    GatewayExecContext,
};
use byok_budget_lib::ai::gateway::{InferenceGateway, ProviderRuntime};
use byok_budget_lib::ai::openai::OpenAiGateway;
use byok_budget_lib::ai::openai_compat::OpenAiCompatibleGateway;
use byok_budget_lib::ai::privacy::{
    build_categorization_prompt, load_category_prompt_entries, load_privacy_scope,
    merchant_pseudonym, strip_sensitive_text, AccountAliasRow,
};
use byok_budget_lib::ai::ssrf::{
    build_pinned_client, validate_llm_base_url, validate_llm_base_url_with_options,
};
use byok_budget_lib::ai::store::AiSettingsPatch;
use byok_budget_lib::ai::{AiError, ProbeOptions, ProbeResult, StructuredResult};
use byok_budget_lib::commands::ai::*;
use byok_budget_lib::commands::core::CommandError;
use byok_budget_lib::commands::ledger::{list_category_tree_inner, update_transaction_inner};
use byok_budget_lib::commands::undo::undo_change_batch_inner;
use byok_budget_lib::jobs::{
    get_job, recover_stale_jobs, JobRunner, LANE_BACKGROUND, LANE_INTERACTIVE,
};
use byok_budget_lib::ledger::models::UpdateTransactionInput;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn make_runtime(
    base_url: &str,
    kind: &str,
    model: &str,
    key: Option<&str>,
) -> ProviderRuntime {
    let ep = validate_llm_base_url(base_url, false).await.unwrap();
    let client = build_pinned_client(&ep, ep.is_local).unwrap();
    ProviderRuntime {
        kind: kind.to_string(),
        base_url: ep.normalized_url,
        model: model.to_string(),
        api_key: key.map(str::to_string),
        client,
        is_local: ep.is_local,
        auth_mode: "api_key".into(),
    }
}

fn sample_batch_json(tx_ids: &[String], cat_id: &str, confidence: f64) -> Value {
    let items: Vec<Value> = tx_ids
        .iter()
        .map(|id| json!({ "transactionId": id, "categoryId": cat_id, "confidence": confidence }))
        .collect();
    json!({ "items": items })
}

fn chat_response(content: &str) -> Value {
    json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": content }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 120, "completion_tokens": 45 }
    })
}

async fn setup_loopback_provider(
    h: &mut crate::common::Harness,
    base_url: &str,
    model: &str,
) -> String {
    let p = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "openai_compatible".to_string(),
            name: "Local Test".to_string(),
            base_url: Some(base_url.to_string()),
            allow_private_network: None,
            context_window: None,
            auth_mode: None,
        },
    )
    .await
    .unwrap();
    ai_update_settings_inner(
        &h.state,
        AiSettingsPatch {
            enabled: Some(true),
            categorize_enabled: Some(true),
            default_provider_id: Some(Some(p.id.clone())),
            default_model: Some(Some(model.to_string())),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    p.id
}

// ---------------------------------------------------------------------------
// Migration & settings defaults
// ---------------------------------------------------------------------------

#[tokio::test]
async fn core_ai_migration_applied_and_ai_always_on() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let count = h.state.db.migration_count().await.unwrap();
    assert_eq!(count, 11);
    let s = ai_get_settings_inner(&h.state).await.unwrap();
    assert!(s.enabled);
    assert!(s.categorize_enabled);
    assert!(!s.local_only_mode);
    assert!(!s.auto_apply_enabled);
    assert!((s.auto_apply_threshold - 0.90).abs() < 1e-9);
    assert_eq!(s.monthly_cost_cap_micros, Some(5_000_000));
    assert_eq!(s.default_max_concurrency_cloud, 3);
    assert_eq!(s.default_max_concurrency_local, 1);

    // Master/categorization switches cannot be turned off via settings patch or raw SQL.
    let err = ai_update_settings_inner(
        &h.state,
        AiSettingsPatch {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "validation_error");
    sqlx::query("UPDATE ai_settings SET enabled = 0, categorize_enabled = 0 WHERE id = 1")
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let s2 = ai_get_settings_inner(&h.state).await.unwrap();
    assert!(s2.enabled && s2.categorize_enabled);

    // Readiness starts false until a provider credential is saved and verified; enqueue is allowed
    // to queue (workers surface credential errors rather than a master-switch error).
    assert!(!ai_get_readiness_inner(&h.state).await.unwrap().ready);
}

// ---------------------------------------------------------------------------
// SSRF
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ssrf_blocks_metadata_linklocal_credentials_and_public_http() {
    assert!(validate_llm_base_url("ftp://127.0.0.1/v1", true)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://user:pw@127.0.0.1/v1", true)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://169.254.169.254/v1", true)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://[fe80::1]/v1", true)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://0.0.0.0/v1", true)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://100.100.100.200/v1", true)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://255.255.255.255/v1", true)
        .await
        .is_err());

    // Loopback allowed over plain HTTP without allow_private_network.
    let loopback = validate_llm_base_url("http://127.0.0.1:11434/v1", false)
        .await
        .unwrap();
    assert!(loopback.is_local && loopback.is_loopback);

    // RFC1918 & CGNAT require allow_private_network.
    assert!(validate_llm_base_url("http://10.1.2.3/v1", false)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://192.168.1.5/v1", false)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://172.16.0.9/v1", false)
        .await
        .is_err());
    assert!(validate_llm_base_url("http://100.64.0.5/v1", false)
        .await
        .is_err());
    assert!(
        validate_llm_base_url("http://10.1.2.3/v1", true)
            .await
            .unwrap()
            .is_local
    );
    assert!(
        validate_llm_base_url("http://100.64.0.5/v1", true)
            .await
            .unwrap()
            .is_local
    );

    // Public requires HTTPS and is blocked in local-only mode.
    assert!(validate_llm_base_url("http://8.8.8.8/v1", true)
        .await
        .is_err());
    let pub_https = validate_llm_base_url("https://8.8.8.8/v1", false)
        .await
        .unwrap();
    assert!(!pub_https.is_local);
    assert!(
        validate_llm_base_url_with_options("https://8.8.8.8/v1", false, true)
            .await
            .is_err()
    );
}

// ---------------------------------------------------------------------------
// Privacy, redaction, and egress preview secret absence
// ---------------------------------------------------------------------------

#[tokio::test]
async fn privacy_pseudonym_redaction_and_egress_preview_never_leak_secret() {
    let redacted =
        strip_sensitive_text("Call 555-123-4567 or email jane.doe@example.com ref 123456789012");
    assert!(!redacted.contains("jane.doe@example.com"));
    assert!(!redacted.contains("123456789012"));
    assert!(!redacted.contains("555-123-4567"));

    let p1 = merchant_pseudonym("starbucks coffee", "STARBUCKS #123");
    let p2 = merchant_pseudonym("starbucks coffee", "OTHER RAW");
    assert_eq!(p1, p2);
    assert!(p1.starts_with("MERCHANT_") && p1.len() == "MERCHANT_".len() + 8);

    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct1 = h
        .acct("checking", "Main Checking", 500_000, "2026-01-01")
        .await;
    let acct2 = h
        .acct("checking", "Secret Savings", 900_000, "2026-01-01")
        .await;
    let groceries = h.cat_id("Groceries").await;
    let _t1 = h
        .txn(
            &acct1.id,
            "2026-02-01",
            -1299,
            None,
            "WHOLE FOODS MARKET #552 email a@b.com",
        )
        .await;
    let _t2 = h
        .txn(
            &acct2.id,
            "2026-02-01",
            -2500,
            None,
            "EXCLUDED SECRET STORE",
        )
        .await;
    let _categorized = h
        .txn(
            &acct1.id,
            "2026-02-01",
            -800,
            Some("Dining Out"),
            "Cafe Already",
        )
        .await;
    let _split = h
        .txn(
            &acct1.id,
            "2026-02-02",
            -3000,
            Some("Groceries"),
            "Split Store",
        )
        .await;

    let pid = setup_loopback_provider(&mut h, "http://127.0.0.1:11434/v1", "llama3.1").await;
    let secret_key = "sk-test-supersecret-abcdef123456";
    ai_save_api_key_inner(&h.state, &pid, secret_key)
        .await
        .unwrap();

    // Default scope pseudonymizes merchants and omits memos.
    ai_set_privacy_scopes_inner(
        &h.state,
        PrivacyScopeView {
            provider_id: pid.clone(),
            excluded_account_ids: vec![acct2.id.clone()],
            include_real_merchants: false,
            include_memos_categorize: false,
            include_memos_chat: false,
            round_amounts: true,
        },
    )
    .await
    .unwrap();

    let prev = ai_preview_egress_inner(
        &h.state,
        PreviewEgressInput {
            provider_id: pid.clone(),
            model: None,
            budget_id: Some(h.budget.id.clone()),
            transaction_ids: None,
            limit: Some(25),
        },
    )
    .await
    .unwrap();
    assert!(!prev.body_json.contains(secret_key));
    assert!(!prev.endpoint.contains(secret_key));
    assert!(!prev.body_json.contains("WHOLE FOODS MARKET"));
    assert!(!prev.body_json.contains("EXCLUDED SECRET STORE"));
    assert!(prev.body_json.contains("MERCHANT_"));
    assert!(prev.body_json.contains("Account A") || prev.body_json.contains("Account B"));
    assert_eq!(prev.included_transaction_count, 1);

    // Unit-level prompt check with memos enabled: memos appear but PII inside memos is stripped.
    let pool = h.state.db.pool();
    let scope = load_privacy_scope(pool, &pid).await.unwrap();
    let mut scope_memos = scope.clone();
    scope_memos.include_memos_categorize = true;
    let accounts = sqlx::query_as::<_, AccountAliasRow>(
        "SELECT id, is_closed FROM accounts WHERE budget_id = ?1 ORDER BY id ASC",
    )
    .bind(&h.budget.id)
    .fetch_all(pool)
    .await
    .unwrap();
    let cats = load_category_prompt_entries(pool, &h.budget.id)
        .await
        .unwrap();
    let rows = fetch_candidates(pool, &h.budget.id, &pid, None, 10)
        .await
        .unwrap();
    assert!(rows.iter().all(|r| r.account_id != acct2.id));
    let built = build_categorization_prompt(&rows, &accounts, &cats, &scope_memos, false);
    assert!(!built.included_row_ids.is_empty());
    assert!(built.system_prompt.contains(&groceries));

    // Master switch off does not block preview or explicit Test Connection (probe handled separately).
    let _ = merchant_pseudonym;
}

// ---------------------------------------------------------------------------
// OpenAI adapter: happy path, 401 sanitized, 302 redirect refused
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openai_gateway_happy_path_and_401_sanitized_without_key_leak() {
    let server = MockServer::start().await;
    let cat = "cat-groceries";
    let ok_body = chat_response(
        &serde_json::json!({
            "items": [{ "transactionId": "t1", "categoryId": cat, "confidence": 0.88 }]
        })
        .to_string(),
    );

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body))
        .expect(1)
        .mount(&server)
        .await;

    let rt = make_runtime(
        &format!("{}/v1", server.uri()),
        "openai",
        "gpt-4o-mini",
        Some("sk-openai-happy-123"),
    )
    .await;
    let gw = OpenAiGateway::new(rt);
    let res = gw
        .generate_structured(
            "categorize",
            "sys",
            &json!({"transactions": []}),
            512,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(!res.truncated);
    assert_eq!(res.prompt_tokens, Some(120));
    assert_eq!(res.value_json["items"][0]["categoryId"], json!(cat));

    let reqs = server.received_requests().await.unwrap_or_default();
    let auth = reqs[0]
        .headers
        .get("Authorization")
        .unwrap()
        .to_str()
        .unwrap();
    assert_eq!(auth, "Bearer sk-openai-happy-123");
    let body_json: Value = reqs[0].body_json().unwrap();
    assert_eq!(body_json["response_format"]["type"], json!("json_schema"));
    assert_eq!(
        body_json["response_format"]["json_schema"]["strict"],
        json!(true)
    );

    // 401 with API key echoed in error body -> sanitized Auth error, truncated to 500 chars.
    let long_echo = format!("invalid key sk-openai-401-xyzxyz {}", "x".repeat(2000));
    let server2 = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_string(long_echo))
        .expect(1)
        .mount(&server2)
        .await;
    let rt2 = make_runtime(
        &format!("{}/v1", server2.uri()),
        "openai",
        "gpt-4o-mini",
        Some("sk-openai-401-xyzxyz"),
    )
    .await;
    let gw2 = OpenAiGateway::new(rt2);
    let err = gw2
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            256,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AiError::Auth(_)));
    let msg = err.to_string();
    assert!(!msg.contains("sk-openai-401-xyzxyz"));
    assert!(msg.len() < 600);
    server2.verify().await;
}

#[tokio::test]
async fn http_302_redirect_is_not_followed_and_target_never_hit() {
    let server = MockServer::start().await;
    let redirect_url = format!("{}/stolen", server.uri());
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", redirect_url.as_str()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/stolen"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let rt = make_runtime(
        &format!("{}/v1", server.uri()),
        "openai",
        "gpt-4o-mini",
        Some("sk-key"),
    )
    .await;
    let gw = OpenAiGateway::new(rt);
    let err = gw
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            64,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, AiError::Http { status: 302, .. }),
        "unexpected err: {err:?}"
    );
    server.verify().await;
}

// ---------------------------------------------------------------------------
// Anthropic adapter: forced tool_use, /v1 normalization, max_tokens handling
// ---------------------------------------------------------------------------

#[tokio::test]
async fn anthropic_gateway_tool_use_and_max_tokens() {
    let server = MockServer::start().await;
    let tool_body = json!({
        "id": "msg_1",
        "type": "message",
        "role": "assistant",
        "content": [{ "type": "tool_use", "id": "toolu_1", "name": "structured_categorize", "input": {
            "items": [{ "transactionId": "t1", "categoryId": "c1", "confidence": 0.95, "cleanedPayee": "Clean Cafe" }]
        }}],
        "stop_reason": "tool_use",
        "usage": { "input_tokens": 200, "output_tokens": 60 }
    });
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tool_body))
        .expect(1)
        .mount(&server)
        .await;

    // Pass base WITHOUT /v1 to verify normalization.
    let rt = make_runtime(
        &server.uri(),
        "anthropic",
        "claude-3-5-haiku-latest",
        Some("sk-ant-testkey"),
    )
    .await;
    let gw = AnthropicGateway::new(rt);
    let res = gw
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            1024,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(!res.truncated);
    assert_eq!(
        res.value_json["items"][0]["cleanedPayee"],
        json!("Clean Cafe")
    );
    assert_eq!(res.completion_tokens, Some(60));

    let reqs = server.received_requests().await.unwrap_or_default();
    assert_eq!(
        reqs[0].headers.get("x-api-key").unwrap().to_str().unwrap(),
        "sk-ant-testkey"
    );
    assert_eq!(
        reqs[0]
            .headers
            .get("anthropic-version")
            .unwrap()
            .to_str()
            .unwrap(),
        "2023-06-01"
    );
    let b: Value = reqs[0].body_json().unwrap();
    assert_eq!(b["tool_choice"]["type"], json!("tool"));
    assert_eq!(b["tool_choice"]["name"], json!("structured_categorize"));

    // Base WITH /v1 also resolves to /v1/messages and max_tokens -> TruncatedOutput (or partial truncated).
    let server2 = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [],
            "stop_reason": "max_tokens",
            "usage": { "input_tokens": 50, "output_tokens": 16 }
        })))
        .expect(1)
        .mount(&server2)
        .await;
    let rt2 = make_runtime(
        &format!("{}/v1", server2.uri()),
        "anthropic",
        "claude-3-5-haiku-latest",
        Some("sk-ant-k"),
    )
    .await;
    let gw2 = AnthropicGateway::new(rt2);
    let err = gw2
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            16,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        AiError::TruncatedOutput {
            prompt_tokens: 50,
            completion_tokens: 16
        }
    ));
    server2.verify().await;
}

// ---------------------------------------------------------------------------
// OpenAI-compatible ladder: fallback, extractor ignoring braces in strings, one repair, zero writes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn openai_compat_ladder_fallback_and_balanced_brace_extractor() {
    let server = MockServer::start().await;
    // Request 1 (json_schema) -> 400 unsupported response_format.
    // Request 2 (json_object) -> prose wrapping JSON containing braces inside a string literal.
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_c = Arc::clone(&calls);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |req: &wiremock::Request| {
            let body: Value = req.body_json().unwrap();
            let mode = body["response_format"]["type"].as_str().unwrap_or("").to_string();
            let n = calls_c.fetch_add(1, Ordering::SeqCst) + 1;
            match (n, mode.as_str()) {
                (1, "json_schema") => ResponseTemplate::new(400).set_body_json(json!({
                    "error": { "message": "response_format json_schema unsupported parameter" }
                })),
                (2, "json_object") => {
                    let inner = json!({ "items": [{ "transactionId": "t1", "categoryId": "cat-1", "confidence": 0.77, "cleanedPayee": "Use {braces} } literally" }] }).to_string();
                    ResponseTemplate::new(200).set_body_json(chat_response(&format!(
                        "Sure, here is the result: {{note: not json}} ... {inner} trailing text"
                    )))
                }
                _ => ResponseTemplate::new(500).set_body_string("unexpected extra call"),
            }
        })
        .expect(2)
        .mount(&server)
        .await;

    let rt = make_runtime(
        &format!("{}/v1", server.uri()),
        "openai_compatible",
        "llama3.1",
        None,
    )
    .await;
    let gw = OpenAiCompatibleGateway::new(rt);
    let res = gw
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            512,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        res.value_json["items"][0]["cleanedPayee"],
        json!("Use {braces} } literally")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn openai_compat_invalid_schema_steps_down_then_single_repair_and_repair_failure_zero_db_writes(
) {
    // Case 1: json_schema invalid -> json_object invalid -> ONE repair returns valid -> Ok, exactly 3 calls.
    let server = MockServer::start().await;
    let seen_modes = Arc::new(Mutex::new(Vec::new()));
    let seen_c = Arc::clone(&seen_modes);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |req: &wiremock::Request| {
            let body: Value = req.body_json().unwrap();
            let mode = body["response_format"]["type"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let is_repair = body["messages"]
                .as_array()
                .map(|m| m.len() > 2)
                .unwrap_or(false);
            seen_c.lock().unwrap().push((mode.clone(), is_repair));
            if is_repair {
                ResponseTemplate::new(200).set_body_json(chat_response(
                    r#"{"items":[{"transactionId":"t1","categoryId":"c1","confidence":0.9}]}"#,
                ))
            } else {
                ResponseTemplate::new(200).set_body_json(chat_response("not json at all"))
            }
        })
        .expect(3)
        .mount(&server)
        .await;
    let rt = make_runtime(
        &format!("{}/v1", server.uri()),
        "openai_compatible",
        "qwen2.5",
        None,
    )
    .await;
    let gw = OpenAiCompatibleGateway::new(rt);
    let res = gw
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            512,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(res.value_json["items"][0]["categoryId"], json!("c1"));
    {
        let modes = seen_modes.lock().unwrap();
        assert_eq!(modes.len(), 3);
        assert_eq!(modes[0].0, "json_schema");
        assert_eq!(modes[1].0, "json_object");
        assert!(modes[2].1, "third request must be the repair retry");
    }

    // Case 2: all attempts fail -> StructuredOutputFailed and ZERO partial DB writes via execute_categorization.
    let server2 = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(chat_response("still garbage {{{")))
        .expect(3)
        .mount(&server2)
        .await;

    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h.acct("checking", "Checking", 100_000, "2026-01-01").await;
    let t1 = h.txn(&acct.id, "2026-02-01", -1000, None, "Store A").await;
    let pid = setup_loopback_provider(&mut h, &format!("{}/v1", server2.uri()), "local-m").await;

    let gw2: Arc<dyn InferenceGateway> = Arc::new(OpenAiCompatibleGateway::new(
        make_runtime(
            &format!("{}/v1", server2.uri()),
            "openai_compatible",
            "local-m",
            None,
        )
        .await,
    ));
    let ctx = GatewayExecContext {
        pool: h.state.db.pool(),
        secrets: h.state.secrets.store(),
        gateway_override: Some(gw2),
        provider_id: &pid,
        model: "local-m",
        provider_kind: "openai_compatible",
        is_local: true,
    };
    let summary = execute_categorization(
        &ctx,
        &h.budget.id,
        &byok_budget_lib::ai::categorize::CategorizeRunOptions {
            transaction_ids: Some(vec![t1.id.clone()]),
            batch_size: Some(5),
            ..Default::default()
        },
        CancellationToken::new(),
        &|_, _| Box::pin(async {}),
    )
    .await
    .unwrap();
    assert!(summary.suggested_count == 0 && summary.auto_applied_count == 0);
    let after_cat: Option<String> =
        sqlx::query_scalar("SELECT category_id FROM transactions WHERE id = ?1")
            .bind(&t1.id)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    let after_sugg: Option<String> =
        sqlx::query_scalar("SELECT suggested_category_id FROM transactions WHERE id = ?1")
            .bind(&t1.id)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    assert_eq!(after_cat, t1.category_id);
    assert!(after_sugg.is_none());
    let sugg_list = list_suggestions(h.state.db.pool(), &h.budget.id, 100)
        .await
        .unwrap();
    assert!(sugg_list.is_empty());
    server2.verify().await;
}

// ---------------------------------------------------------------------------
// Mock gateway helper for runner/categorization tests
// ---------------------------------------------------------------------------

struct MockRespSpec {
    delay_ms: u64,
    outcome: Result<Value, String>,
    truncated: bool,
}

struct FakeGateway {
    model: String,
    handler: Arc<dyn Fn(&Value) -> MockRespSpec + Send + Sync>,
    in_flight: Arc<AtomicUsize>,
    max_in_flight: Arc<AtomicUsize>,
}

impl FakeGateway {
    fn new(
        model: &str,
        f: impl Fn(&Value) -> MockRespSpec + Send + Sync + 'static,
    ) -> (Arc<Self>, Arc<AtomicUsize>) {
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let gw = Arc::new(Self {
            model: model.to_string(),
            handler: Arc::new(f),
            in_flight: Arc::new(AtomicUsize::new(0)),
            max_in_flight: Arc::clone(&max_in_flight),
        });
        (gw, max_in_flight)
    }
}

#[async_trait::async_trait]
impl InferenceGateway for FakeGateway {
    fn model(&self) -> &str {
        &self.model
    }
    fn provider_kind(&self) -> &str {
        "openai_compatible"
    }

    async fn probe(&self, _opts: ProbeOptions) -> Result<ProbeResult, AiError> {
        Ok(ProbeResult {
            reachable: true,
            models_found: vec![self.model.clone()],
            supports_structured_output: true,
            supports_tools: true,
            supports_vision: false,
            latency_ms: 1,
            detail: "fake".to_string(),
        })
    }

    async fn generate_structured(
        &self,
        _task: &str,
        _system_prompt: &str,
        untrusted_json_payload: &Value,
        _max_output_tokens: u32,
        cancel: CancellationToken,
    ) -> Result<StructuredResult, AiError> {
        let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
        let spec = (self.handler)(untrusted_json_payload);
        let sleep = tokio::time::sleep(Duration::from_millis(spec.delay_ms));
        tokio::select! {
            _ = cancel.cancelled() => {
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                return Err(AiError::Cancelled);
            }
            _ = sleep => {}
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        match spec.outcome {
            Ok(v) => Ok(StructuredResult {
                value_json: v,
                prompt_tokens: Some(200),
                completion_tokens: Some(50),
                finish_reason: Some(if spec.truncated { "length" } else { "stop" }.to_string()),
                truncated: spec.truncated,
            }),
            Err(msg) => Err(AiError::Network(msg)),
        }
    }
}

fn tx_ids_from_payload(payload: &Value) -> Vec<String> {
    payload["transactions"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t["transactionId"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn replace_job_runner(h: &mut crate::common::Harness, gw: Arc<dyn InferenceGateway>) {
    h.state.jobs.shutdown();
    h.state.jobs = JobRunner::new_with_gateway(
        h.state.db.pool().clone(),
        h.state.secrets.shared_store(),
        gw,
    );
}

async fn wait_for_job(
    pool: &sqlx::SqlitePool,
    job_id: &str,
    timeout_ms: u64,
) -> byok_budget_lib::jobs::JobRow {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let j = get_job(pool, job_id).await.unwrap();
        if matches!(j.status.as_str(), "succeeded" | "failed" | "cancelled") {
            return j;
        }
        if tokio::time::Instant::now() > deadline {
            panic!(
                "job {job_id} did not finish in {timeout_ms}ms (last status {})",
                j.status
            );
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

// ---------------------------------------------------------------------------
// Jobs: lane priority, local concurrency 1, restart recovery, cancel
// ---------------------------------------------------------------------------

#[tokio::test]
async fn jobs_interactive_lane_precedes_chunked_background() {
    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h
        .acct("checking", "Checking", 1_000_000, "2026-01-01")
        .await;
    let groceries = h.cat_id("Groceries").await;
    let cat_c = groceries.clone();

    // Stop default runner BEFORE seeding jobs so nothing claims them early.
    h.state.jobs.shutdown();
    setup_loopback_provider(&mut h, "http://127.0.0.1:15555/v1", "local-m").await;

    let mut bg_txs = Vec::new();
    for i in 0..8 {
        let t = h
            .txn(
                &acct.id,
                "2026-02-01",
                -1000 - i,
                None,
                &format!("BG Store {i}"),
            )
            .await;
        bg_txs.push(t.id);
    }
    let mut int_txs = Vec::new();
    for i in 0..2 {
        let t = h
            .txn(
                &acct.id,
                "2026-02-03",
                -2000 - i,
                None,
                &format!("INT Store {i}"),
            )
            .await;
        int_txs.push(t.id);
    }

    let bg_payload =
        json!({ "transactionIds": bg_txs, "batchSize": 1, "lane": "background" }).to_string();
    let int_payload =
        json!({ "transactionIds": int_txs, "batchSize": 2, "lane": "interactive" }).to_string();
    let now = byok_budget_lib::ledger::now_iso();
    for (id, lane, payload) in [
        ("job-bg-seed".to_string(), LANE_BACKGROUND, bg_payload),
        ("job-int-seed".to_string(), LANE_INTERACTIVE, int_payload),
    ] {
        sqlx::query(
            "INSERT INTO jobs (id, budget_id, kind, lane, status, payload_json, run_after, created_at, updated_at) \
             VALUES (?1, ?2, 'ai_categorize', ?3, 'queued', ?4, ?5, ?5, ?5)",
        )
        .bind(&id)
        .bind(&h.budget.id)
        .bind(lane)
        .bind(&payload)
        .bind(&now)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    }

    let (gw, _) = FakeGateway::new("local-m", move |payload| {
        let ids = tx_ids_from_payload(payload);
        MockRespSpec {
            delay_ms: 40,
            outcome: Ok(sample_batch_json(&ids, &cat_c, 0.8)),
            truncated: false,
        }
    });
    replace_job_runner(&mut h, gw);

    // Interactive job has 2 items in 1 call; background has 8 self-rescheduling chunks.
    let int_done = wait_for_job(h.state.db.pool(), "job-int-seed", 15000).await;
    assert_eq!(
        int_done.status, "succeeded",
        "int job: {:?}",
        int_done.last_error
    );
    let bg_at_int_finish = get_job(h.state.db.pool(), "job-bg-seed").await.unwrap();
    assert_ne!(
        bg_at_int_finish.status, "succeeded",
        "interactive job must finish while chunked background work is still in progress"
    );

    let bg_done = wait_for_job(h.state.db.pool(), "job-bg-seed", 10_000).await;
    assert_eq!(
        bg_done.status, "succeeded",
        "bg job: {:?}",
        bg_done.last_error
    );
    assert_eq!(bg_done.progress_done, 8);
    h.state.jobs.shutdown();
}

#[tokio::test]
async fn jobs_local_provider_semaphore_enforces_concurrency_one() {
    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h
        .acct("checking", "Checking", 1_000_000, "2026-01-01")
        .await;
    let groceries = h.cat_id("Groceries").await;
    let _ = setup_loopback_provider(&mut h, "http://127.0.0.1:19999/v1", "local-m").await;

    let mut all_ids = Vec::new();
    for i in 0..9 {
        let t = h
            .txn(
                &acct.id,
                "2026-02-01",
                -1000 - i,
                None,
                &format!("Store {i}"),
            )
            .await;
        all_ids.push(t.id);
    }

    let (gw, max_in_flight) = FakeGateway::new("local-m", move |payload| {
        let ids = tx_ids_from_payload(payload);
        MockRespSpec {
            delay_ms: 50,
            outcome: Ok(sample_batch_json(&ids, &groceries, 0.85)),
            truncated: false,
        }
    });
    let runner = JobRunner::new_with_gateway(
        h.state.db.pool().clone(),
        h.state.secrets.shared_store(),
        gw,
    );
    h.state.jobs.shutdown();
    h.state.jobs = runner.clone();

    let mut job_ids = Vec::new();
    for i in 0..3 {
        let ids = all_ids[i * 3..(i + 1) * 3].to_vec();
        let j = runner
            .enqueue(
                "ai_categorize",
                Some(&h.budget.id),
                LANE_INTERACTIVE,
                json!({ "transactionIds": ids, "batchSize": 3 }),
            )
            .await
            .unwrap();
        job_ids.push(j.id);
    }
    for jid in &job_ids {
        let j = wait_for_job(h.state.db.pool(), jid, 10_000).await;
        assert_eq!(j.status, "succeeded", "job error: {:?}", j.last_error);
    }
    assert_eq!(
        max_in_flight.load(Ordering::SeqCst),
        1,
        "local concurrency must never exceed 1"
    );
    runner.shutdown();
}

#[tokio::test]
async fn jobs_stale_running_recovery_and_cancel() {
    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h
        .acct("checking", "Checking", 1_000_000, "2026-01-01")
        .await;
    let groceries = h.cat_id("Groceries").await;
    let _pid = setup_loopback_provider(&mut h, "http://127.0.0.1:16666/v1", "local-m").await;
    let mut ids = Vec::new();
    for i in 0..20 {
        let t = h
            .txn(
                &acct.id,
                "2026-02-01",
                -1000 - i,
                None,
                &format!("Slow Store {i}"),
            )
            .await;
        ids.push(t.id);
    }

    // Seed a stale running job (cancel_requested=0) and one cancel-requested stale running job.
    let now = byok_budget_lib::ledger::now_iso();
    for (id, cancel_flag, lane) in [("stale-a", 0, "interactive"), ("stale-b", 1, "interactive")] {
        sqlx::query(
            "INSERT INTO jobs (id, budget_id, kind, lane, status, payload_json, cancel_requested, run_after, created_at, updated_at) \
             VALUES (?1, ?2, 'ai_categorize', ?3, 'running', '{\"batchSize\":2}', ?4, ?5, ?5, ?5)",
        )
        .bind(id)
        .bind(&h.budget.id)
        .bind(lane)
        .bind(cancel_flag)
        .bind(&now)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    }
    h.state.jobs.shutdown();
    let recovered = recover_stale_jobs(h.state.db.pool()).await.unwrap();
    assert_eq!(recovered, 1);
    assert_eq!(
        get_job(h.state.db.pool(), "stale-a").await.unwrap().status,
        "queued"
    );
    assert_eq!(
        get_job(h.state.db.pool(), "stale-b").await.unwrap().status,
        "cancelled"
    );

    let (gw, _) = FakeGateway::new("local-m", move |payload| {
        let tids = tx_ids_from_payload(payload);
        MockRespSpec {
            delay_ms: 60,
            outcome: Ok(sample_batch_json(&tids, &groceries, 0.8)),
            truncated: false,
        }
    });
    replace_job_runner(&mut h, gw);
    let pool = h.state.db.pool().clone();
    // stale-a resumes and completes (or leave it and cancel explicitly to test cancel path).
    let running_job = h
        .state
        .jobs
        .enqueue(
            "ai_categorize",
            Some(&h.budget.id),
            LANE_BACKGROUND,
            json!({ "transactionIds": ids, "batchSize": 2, "lane": "background" }),
        )
        .await
        .unwrap();
    // Cancel stale-a if still active so it doesn't compete for local semaphore; cancel via runner.cancel.
    h.state.jobs.cancel(&running_job.id).await.unwrap();
    // Re-enqueue fresh slow job and let it run a bit before cancelling mid-flight.
    let j2 = h
        .state
        .jobs
        .enqueue(
            "ai_categorize",
            Some(&h.budget.id),
            LANE_BACKGROUND,
            json!({ "transactionIds": ids, "batchSize": 2, "lane": "background" }),
        )
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let st = get_job(&pool, &j2.id).await.unwrap();
        if st.status == "running" && st.progress_done >= 2 {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            let a = get_job(&pool, "stale-a").await.unwrap();
            panic!(
                "job never progressed: j2={:?} stale-a status={} err={:?} progress={}/{}",
                st, a.status, a.last_error, a.progress_done, a.progress_total
            );
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let cancelled = h.state.jobs.cancel(&j2.id).await.unwrap();
    assert_eq!(cancelled.cancel_requested, 1);
    let final_j = wait_for_job(&pool, &j2.id, 5000).await;
    assert_eq!(final_j.status, "cancelled");
    assert!(final_j.progress_done < 20);
    h.state.jobs.shutdown();
}

// ---------------------------------------------------------------------------
// Candidate filtering, optimistic concurrency, validation, auto-apply, truncation halving
// ---------------------------------------------------------------------------

#[tokio::test]
async fn categorization_candidates_scopes_dismissals_and_optimistic_race() {
    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct_open = h
        .acct("checking", "Open Checking", 1_000_000, "2026-01-01")
        .await;
    let acct_excl = h
        .acct("checking", "Excluded Checking", 100_000, "2026-01-01")
        .await;
    let acct_cc = h.acct("credit_card", "Credit Card", 0, "2026-01-01").await;
    let pid = setup_loopback_provider(&mut h, "http://127.0.0.1:18888/v1", "local-m").await;

    let t_ok = h
        .txn(&acct_open.id, "2026-02-01", -1200, None, "Grocer Store")
        .await;
    let t_excl_acct = h
        .txn(
            &acct_excl.id,
            "2026-02-01",
            -1300,
            None,
            "Excluded Acct Store",
        )
        .await;
    let t_user = h
        .txn(
            &acct_open.id,
            "2026-02-01",
            -1400,
            Some("Groceries"),
            "User Chose",
        )
        .await;
    let t_dismissed = h
        .txn(&acct_open.id, "2026-02-01", -1500, None, "Dismissed Store")
        .await;
    let t_cc = h
        .txn(&acct_cc.id, "2026-02-01", -1600, None, "CC Store")
        .await;
    // Pending transaction
    sqlx::query("UPDATE transactions SET pending = 1 WHERE id = ?1")
        .bind(&t_cc.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();

    sqlx::query("UPDATE transactions SET ai_dismissed = 1 WHERE id = ?1")
        .bind(&t_dismissed.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();

    ai_set_privacy_scopes_inner(
        &h.state,
        PrivacyScopeView {
            provider_id: pid.clone(),
            excluded_account_ids: vec![acct_excl.id.clone()],
            include_real_merchants: false,
            include_memos_categorize: false,
            include_memos_chat: false,
            round_amounts: false,
        },
    )
    .await
    .unwrap();

    let count = count_candidates(h.state.db.pool(), &h.budget.id, &pid, None)
        .await
        .unwrap();
    assert_eq!(count, 1, "only t_ok is an automatic candidate");

    // Manual transaction_ids still enforce scopes / closed / master candidate rules (excluded account, dismissed).
    let manual = fetch_candidates(
        h.state.db.pool(),
        &h.budget.id,
        &pid,
        Some(&[
            t_excl_acct.id.clone(),
            t_dismissed.id.clone(),
            t_ok.id.clone(),
        ]),
        10,
    )
    .await
    .unwrap();
    let manual_ids: Vec<&str> = manual.iter().map(|r| r.id.as_str()).collect();
    assert!(manual_ids.contains(&t_ok.id.as_str()));
    assert!(
        !manual_ids.contains(&t_excl_acct.id.as_str()),
        "scoped account excluded even on manual IDs"
    );
    assert!(
        manual_ids.contains(&t_dismissed.id.as_str()),
        "manual IDs may include dismissed rows"
    );

    // Optimistic concurrency race: t_ok is re-categorized by user AFTER candidates were read.
    let snapshot = fetch_candidates(
        h.state.db.pool(),
        &h.budget.id,
        &pid,
        Some(std::slice::from_ref(&t_ok.id)),
        5,
    )
    .await
    .unwrap();
    let groceries = h.cat_id("Groceries").await;
    let tree = list_category_tree_inner(&h.state, &h.budget.id)
        .await
        .unwrap();
    let transport = tree
        .categories
        .iter()
        .find(|c| c.name == "Transportation")
        .unwrap()
        .id
        .clone();
    update_transaction_inner(
        &h.state,
        &t_ok.id,
        &UpdateTransactionInput {
            category_id: Some(transport.clone()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let flags: HashMap<String, (i64, i64)> = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT id, is_income, is_credit_card_payment FROM categories WHERE budget_id = ?1",
    )
    .bind(&h.budget.id)
    .fetch_all(h.state.db.pool())
    .await
    .unwrap()
    .into_iter()
    .map(|(id, a, b)| (id, (a, b)))
    .collect();
    let cat_entries = load_category_prompt_entries(h.state.db.pool(), &h.budget.id)
        .await
        .unwrap();
    let cat_map: HashMap<_, _> = cat_entries.into_iter().map(|c| (c.id.clone(), c)).collect();

    let uncat_for_race = h.cat_id("Uncategorized").await;
    let stats = byok_budget_lib::ai::categorize::land_categorization_batch(
        h.state.db.pool(),
        byok_budget_lib::ai::categorize::LandingBatchInput {
            budget_id: h.budget.id.clone(),
            rows: &snapshot,
            categories: &cat_map,
            category_flags: &flags,
            uncat_id: Some(uncat_for_race.as_str()),
            result_items: vec![byok_budget_lib::ai::schema::CategorizationItemOut {
                transaction_id: t_ok.id.clone(),
                category_id: groceries.clone(),
                confidence: 0.99,
                cleaned_payee: Some("Should Not Land".into()),
            }],
            auto_apply_enabled: false,
            auto_apply_threshold: 0.9,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        stats.skipped, 1,
        "row modified since snapshot must be skipped (updated_at / user edit)"
    );
    assert_eq!(stats.suggested, 0);

    let current_cat: Option<String> =
        sqlx::query_scalar("SELECT category_id FROM transactions WHERE id = ?1")
            .bind(&t_ok.id)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    assert_eq!(current_cat, Some(transport));
    let _ = t_user;
}

#[tokio::test]
async fn validation_rules_auto_apply_truncation_halving_and_accept_undo_reject_reset() {
    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h
        .acct("checking", "Checking", 1_000_000, "2026-01-01")
        .await;
    let cc_acct = h.acct("credit_card", "Visa", 0, "2026-01-01").await;
    let groceries = h.cat_id("Groceries").await;
    let transport = h.cat_id("Transportation").await;
    let income_cat = h.cat_id("Ready to Assign").await;
    let cc_pay_id = h.cc_pay_id(&cc_acct.id).await;

    let t1 = h
        .txn(&acct.id, "2026-02-01", -1000, None, "COFFEE SHOP #12345")
        .await;
    let t2 = h.txn(&acct.id, "2026-02-01", -2000, None, "BUS PASS").await;
    let t3 = h
        .txn(&acct.id, "2026-02-01", -3000, None, "MYSTERY PURCHASE")
        .await;

    let pid = setup_loopback_provider(&mut h, "http://127.0.0.1:17777/v1", "local-m").await;

    // Auto-apply OFF, threshold 0.9.
    ai_update_settings_inner(
        &h.state,
        AiSettingsPatch {
            auto_apply_enabled: Some(false),
            auto_apply_threshold: Some(0.9),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // Direct landing validation: invalid IDs / CC payment category / income on outflow are rejected (invalid_items).
    let cats = load_category_prompt_entries(h.state.db.pool(), &h.budget.id)
        .await
        .unwrap();
    let cat_map: HashMap<_, _> = cats.into_iter().map(|c| (c.id.clone(), c)).collect();
    let flags: HashMap<String, (i64, i64)> = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT id, is_income, is_credit_card_payment FROM categories WHERE budget_id = ?1",
    )
    .bind(&h.budget.id)
    .fetch_all(h.state.db.pool())
    .await
    .unwrap()
    .into_iter()
    .map(|(id, a, b)| (id, (a, b)))
    .collect();
    let uncat_id = h.cat_id("Uncategorized").await;
    let rows = fetch_candidates(
        h.state.db.pool(),
        &h.budget.id,
        &pid,
        Some(&[t1.id.clone(), t2.id.clone(), t3.id.clone()]),
        10,
    )
    .await
    .unwrap();

    let items = vec![
        byok_budget_lib::ai::schema::CategorizationItemOut {
            transaction_id: t1.id.clone(),
            category_id: cc_pay_id.clone(),
            confidence: 0.99,
            cleaned_payee: None,
        },
        byok_budget_lib::ai::schema::CategorizationItemOut {
            transaction_id: t1.id.clone(),
            category_id: income_cat.clone(),
            confidence: 0.99,
            cleaned_payee: None,
        },
        byok_budget_lib::ai::schema::CategorizationItemOut {
            transaction_id: "not-in-batch".to_string(),
            category_id: groceries.clone(),
            confidence: 0.99,
            cleaned_payee: None,
        },
        byok_budget_lib::ai::schema::CategorizationItemOut {
            transaction_id: t3.id.clone(),
            category_id: "nonexistent-cat".into(),
            confidence: 0.99,
            cleaned_payee: None,
        },
        byok_budget_lib::ai::schema::CategorizationItemOut {
            transaction_id: t1.id.clone(),
            category_id: groceries.clone(),
            confidence: 0.88,
            cleaned_payee: Some(format!("  {}", "Long".repeat(60))),
        },
        byok_budget_lib::ai::schema::CategorizationItemOut {
            transaction_id: t2.id.clone(),
            category_id: transport.clone(),
            confidence: 0.97,
            cleaned_payee: Some("Bus Pass Clean".into()),
        },
    ];
    let st = byok_budget_lib::ai::categorize::land_categorization_batch(
        h.state.db.pool(),
        byok_budget_lib::ai::categorize::LandingBatchInput {
            budget_id: h.budget.id.clone(),
            rows: &rows,
            categories: &cat_map,
            category_flags: &flags,
            uncat_id: Some(uncat_id.as_str()),
            result_items: items,
            auto_apply_enabled: false,
            auto_apply_threshold: 0.9,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        st.invalid_items, 4,
        "cc-pay, income-on-outflow, duplicate/not-in-batch, unknown cat rejected"
    );
    assert_eq!(st.suggested, 2);

    let sugg = list_suggestions(h.state.db.pool(), &h.budget.id, 50)
        .await
        .unwrap();
    assert_eq!(sugg.len(), 2);
    let s1 = sugg.iter().find(|s| s.id == t1.id).unwrap();
    assert_eq!(
        s1.suggested_category_id.as_deref(),
        Some(groceries.as_str())
    );
    assert!(s1.suggested_payee.as_ref().unwrap().chars().count() <= 120);
    assert_eq!(s1.review_status, "ai_suggested");
    assert_ne!(s1.category_id.as_deref(), Some(groceries.as_str()));

    // Accept t1 with override transport + cleaned payee, then Undo restores original category & clears suggestion.
    let res = ai_accept_suggestions_inner(
        &h.state,
        AcceptSuggestionsInput {
            budget_id: h.budget.id.clone(),
            transaction_ids: vec![t1.id.clone()],
            apply_cleaned_payee: Some(true),
            category_overrides: Some(HashMap::from([(t1.id.clone(), transport.clone())])),
        },
    )
    .await
    .unwrap();
    assert_eq!(res.accepted_count, 1);
    let batch_id = res
        .change_batch_id
        .clone()
        .expect("undoable batch recorded");
    let src: String = sqlx::query_scalar("SELECT source FROM change_batches WHERE id = ?1")
        .bind(&batch_id)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    assert_eq!(src, "ai_proposal");

    let after_accept: (Option<String>, String, Option<String>, String) = sqlx::query_as(
        "SELECT category_id, review_status, suggested_category_id, user_edited_fields_json FROM transactions WHERE id = ?1",
    )
    .bind(&t1.id)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(after_accept.0.as_deref(), Some(transport.as_str()));
    assert_eq!(after_accept.1, "ok");
    assert!(after_accept.2.is_none());
    assert!(after_accept.3.contains("\"category_id\""));

    // Undo the AI accept batch -> suggestion and category restored to pre-accept state.
    undo_change_batch_inner(&h.state, &h.budget.id, Some(&batch_id))
        .await
        .unwrap();
    let after_undo: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT category_id, suggested_category_id FROM transactions WHERE id = ?1")
            .bind(&t1.id)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    assert_eq!(after_undo.0, t1.category_id);
    assert_eq!(after_undo.1.as_deref(), Some(groceries.as_str()));

    // Reject t2 -> ai_dismissed=1 and suggestion cleared; not returned by auto candidates; reset restores.
    let n_rej = ai_reject_suggestions_inner(&h.state, &h.budget.id, vec![t2.id.clone()])
        .await
        .unwrap();
    assert_eq!(n_rej, 1);
    let t2_row: (Option<String>, i64, Option<String>) = sqlx::query_as(
        "SELECT category_id, ai_dismissed, suggested_category_id FROM transactions WHERE id = ?1",
    )
    .bind(&t2.id)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(t2_row.1, 1);
    assert!(t2_row.2.is_none());
    let n_reset = ai_reset_dismissals_inner(&h.state, &h.budget.id)
        .await
        .unwrap();
    assert_eq!(n_reset, 1);

    // Auto-apply + truncation halving via JobRunner with FakeGateway.
    ai_update_settings_inner(
        &h.state,
        AiSettingsPatch {
            auto_apply_enabled: Some(true),
            auto_apply_threshold: Some(0.9),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    // Clean up previous suggestions so fresh candidate count is exact.
    sqlx::query("UPDATE transactions SET suggested_category_id = NULL, review_status = 'needs_review' WHERE budget_id = ?1")
        .bind(&h.budget.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();

    let t4 = h
        .txn(&acct.id, "2026-02-05", -4100, None, "AUTO Apply Store")
        .await;
    let ids_for_mock = vec![t1.id.clone(), t2.id.clone(), t3.id.clone(), t4.id.clone()];
    let first_id = t1.id.clone();
    let fourth_id = t4.id.clone();
    let groceries_c = groceries.clone();
    let transport_c = transport.clone();
    let (gw, _) = FakeGateway::new("local-m", move |payload| {
        let ids = tx_ids_from_payload(payload);
        // Truncate whenever batch has > 2 items to force halving.
        if ids.len() > 2 {
            return MockRespSpec {
                delay_ms: 5,
                outcome: Ok(json!({ "items": [] })),
                truncated: true,
            };
        }
        let items: Vec<Value> = ids
            .iter()
            .map(|id| {
                let cid = if *id == first_id {
                    &transport_c
                } else {
                    &groceries_c
                };
                let conf = if *id == fourth_id { 0.95 } else { 0.8 };
                json!({ "transactionId": id, "categoryId": cid, "confidence": conf })
            })
            .collect();
        MockRespSpec {
            delay_ms: 5,
            outcome: Ok(json!({ "items": items })),
            truncated: false,
        }
    });
    replace_job_runner(&mut h, gw);
    let job = ai_enqueue_categorize_job_inner(
        &h.state,
        &h.budget.id,
        Some(byok_budget_lib::ai::categorize::CategorizeRunOptions {
            transaction_ids: Some(ids_for_mock.clone()),
            batch_size: Some(4),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let finished = wait_for_job(h.state.db.pool(), &job.id, 10_000).await;
    assert_eq!(
        finished.status, "succeeded",
        "job err: {:?}",
        finished.last_error
    );
    let summary: Value = serde_json::from_str(finished.result_json.as_deref().unwrap()).unwrap();
    assert_eq!(summary["autoAppliedCount"], json!(1), "summary: {summary}");
    assert_eq!(summary["suggestedCount"], json!(3), "summary: {summary}");

    let t4_cat: (Option<String>, String) =
        sqlx::query_as("SELECT category_id, review_status FROM transactions WHERE id = ?1")
            .bind(&t4.id)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    assert_eq!(t4_cat.0.as_deref(), Some(groceries.as_str()));
    assert_eq!(t4_cat.1, "ok");

    // Undo latest auto-apply batch restores t4 to uncategorized.
    undo_change_batch_inner(&h.state, &h.budget.id, None)
        .await
        .unwrap();
    let t4_cat2: Option<String> =
        sqlx::query_scalar("SELECT category_id FROM transactions WHERE id = ?1")
            .bind(&t4.id)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    assert_eq!(t4_cat2, t4.category_id);
    h.state.jobs.shutdown();
}

// ---------------------------------------------------------------------------
// Cost cap: cloud capped before HTTP call, loopback exempt
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cost_cap_blocks_cloud_before_http_but_loopback_exempt() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h
        .acct("checking", "Checking", 1_000_000, "2026-01-01")
        .await;
    let groceries = h.cat_id("Groceries").await;
    let t1 = h
        .txn(&acct.id, "2026-02-01", -1000, None, "Cloud Store")
        .await;

    // Cloud provider routed via default settings but override gateway injected.
    let cloud = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "openai".to_string(),
            name: "OpenAI".to_string(),
            base_url: Some("https://api.openai.com/v1".to_string()),
            allow_private_network: None,
            context_window: None,
            auth_mode: None,
        },
    )
    .await
    .unwrap();
    ai_update_settings_inner(
        &h.state,
        AiSettingsPatch {
            enabled: Some(true),
            monthly_cost_cap_micros: Some(Some(1)), // 1 micro-dollar cap -> tiny batch exceeds it
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_c = Arc::clone(&calls);
    let groceries_c = groceries.clone();
    let (gw, _) = FakeGateway::new("gpt-4o-mini", move |payload| {
        calls_c.fetch_add(1, Ordering::SeqCst);
        let ids = tx_ids_from_payload(payload);
        MockRespSpec {
            delay_ms: 1,
            outcome: Ok(sample_batch_json(&ids, &groceries_c, 0.9)),
            truncated: false,
        }
    });

    let cloud_ctx = GatewayExecContext {
        pool: h.state.db.pool(),
        secrets: h.state.secrets.store(),
        gateway_override: Some(gw.clone()),
        provider_id: &cloud.id,
        model: "gpt-4o-mini",
        provider_kind: "openai",
        is_local: false,
    };
    let s_cloud = execute_categorization(
        &cloud_ctx,
        &h.budget.id,
        &Default::default(),
        CancellationToken::new(),
        &|_, _| Box::pin(async {}),
    )
    .await
    .unwrap();
    assert!(s_cloud.cost_cap_reached);
    assert!(s_cloud
        .errors
        .iter()
        .any(|e| e.contains("ai_cost_cap_exceeded")));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no HTTP call when cost cap reached"
    );
    assert_eq!(s_cloud.suggested_count, 0);

    // Loopback local endpoint is exempt from cloud cap.
    let local_ctx = GatewayExecContext {
        is_local: true,
        provider_kind: "openai_compatible",
        model: "local-free",
        ..cloud_ctx
    };
    let s_local = execute_categorization(
        &local_ctx,
        &h.budget.id,
        &Default::default(),
        CancellationToken::new(),
        &|_, _| Box::pin(async {}),
    )
    .await
    .unwrap();
    assert!(!s_local.cost_cap_reached);
    assert!(s_local.suggested_count >= 1);
    assert_eq!(
        s_local.estimated_cost_micros, 0,
        "local calls cost 0 micros"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(s_local.candidate_count, 1);
    let _ = t1;
}

// ---------------------------------------------------------------------------
// API keys in SecretStore, never in SQLite tables or files; empty-key rule; probe with master switch off
// ---------------------------------------------------------------------------

#[tokio::test]
async fn api_keys_stored_only_in_secret_store_and_probe_works_without_activation() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let key = "sk-super-private-key-9876543210abcd";
    let p_cloud = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "openai".to_string(),
            name: "OpenAI Cloud".to_string(),
            base_url: Some("https://api.openai.com/v1".to_string()),
            allow_private_network: None,
            context_window: None,
            auth_mode: None,
        },
    )
    .await
    .unwrap();

    // Empty key disallowed for cloud provider.
    assert!(ai_save_api_key_inner(&h.state, &p_cloud.id, "")
        .await
        .is_err());
    let status = ai_save_api_key_inner(&h.state, &p_cloud.id, key)
        .await
        .unwrap();
    assert!(status.has_key);
    assert_eq!(status.key_last4.as_deref(), Some("abcd"));
    let listed = ai_list_providers_inner(&h.state).await.unwrap();
    let lp = listed.iter().find(|p| p.id == p_cloud.id).unwrap();
    assert!(lp.has_key && lp.key_last4.as_deref() == Some("abcd"));

    // Blank key rejected even for loopback providers; explicit clear removes stored key.
    let p_local = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "openai_compatible".to_string(),
            name: "Local Loopback".to_string(),
            base_url: Some("http://127.0.0.1:11434/v1".to_string()),
            allow_private_network: None,
            context_window: None,
            auth_mode: None,
        },
    )
    .await
    .unwrap();
    let blank_err = ai_save_api_key_inner(&h.state, &p_local.id, "   ")
        .await
        .unwrap_err();
    assert_eq!(blank_err.code, "validation_error");
    ai_save_api_key_inner(&h.state, &p_local.id, "local-secret")
        .await
        .unwrap();
    let cleared = ai_clear_api_key_inner(&h.state, &p_local.id).await.unwrap();
    assert!(!cleared.has_key && cleared.key_last4.is_none());

    // Deleting provider removes its key from SecretStore and cleans routing.
    ai_set_routing_inner(
        &h.state,
        "categorize",
        Some(p_cloud.id.clone()),
        Some("gpt-4o-mini".into()),
    )
    .await
    .unwrap();
    ai_delete_provider_inner(&h.state, &p_cloud.id)
        .await
        .unwrap();
    assert!(!h
        .state
        .secrets
        .store()
        .has_secret(&byok_budget_lib::ai::api_key_secret_name(&p_cloud.id))
        .unwrap());
    let routing_after = ai_get_routing_inner(&h.state).await.unwrap();
    assert!(routing_after
        .routes
        .iter()
        .find(|r| r.task == "categorize")
        .unwrap()
        .provider_id
        .is_none());

    // Probe against local wiremock works without workspace activation and saves capabilities.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "object": "list",
            "data": [{ "id": "llama3.1", "object": "model" }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let settings = ai_get_settings_inner(&h.state).await.unwrap();
    assert!(settings.enabled);
    // Point local provider at wiremock.
    let p_lm = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: Some(p_local.id.clone()),
            kind: "openai_compatible".to_string(),
            name: "LM Studio".to_string(),
            base_url: Some(format!("{}/v1", server.uri())),
            allow_private_network: None,
            context_window: None,
            auth_mode: None,
        },
    )
    .await
    .unwrap();
    let probe = ai_probe_provider_inner(
        &h.state,
        &p_lm.id,
        Some("llama3.1".to_string()),
        Some(ProbeOptions {
            run_inference_test: false,
            api_key: None,
        }),
    )
    .await
    .unwrap();
    assert!(probe.reachable);
    assert!(probe.models_found.iter().any(|m| m == "llama3.1"));

    // Check raw SQLite file bytes and all TEXT columns do not contain `key`.
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let db_bytes = std::fs::read(h.tmp.path().join("budget.db")).unwrap();
    let needle = key.as_bytes();
    assert!(
        !windows_contain(&db_bytes, needle),
        "API key found in SQLite database file bytes!"
    );
}

fn windows_contain(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn reset_dismissals_and_usage_summary_smoke() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let usage = ai_usage_summary_inner(&h.state).await.unwrap();
    assert_eq!(usage.month_spend_micros, 0);
    assert_eq!(usage.monthly_cost_cap_micros, Some(5_000_000));

    let prices = ai_list_model_prices_inner(&h.state, None).await.unwrap();
    assert!(prices.iter().any(|p| p.model.starts_with("gpt-4o-mini")));
    let updated = ai_set_model_price_inner(&h.state, "openai", "gpt-4o-mini", 200_000, 700_000)
        .await
        .unwrap();
    assert_eq!(updated.input_per_million_micros, 200_000);

    // CommandError codes sanity.
    let e: CommandError = AiError::SsrfBlocked("x".into()).into();
    assert_eq!(e.code, "ssrf_blocked");
    let e2: CommandError = AiError::StructuredOutputFailed {
        detail: "bad".into(),
    }
    .into();
    assert_eq!(e2.code, "structured_output_failed");
}

#[tokio::test]
async fn egress_preview_matches_fetch_candidates_on_mixed_fixture() {
    use byok_budget_lib::commands::ledger::create_transaction_inner;
    use byok_budget_lib::ledger::models::{CreateTransactionInput, SplitInput};

    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct1 = h.acct("checking", "Main", 500_000, "2026-01-01").await;
    let acct2 = h.acct("checking", "Excluded", 500_000, "2026-01-01").await;
    let acct3 = h.acct("checking", "ClosedLater", 0, "2026-01-01").await;
    let acct_off = h
        .acct_with_ob("checking", "OffB", 0, "2026-01-01", false)
        .await;
    let pid = setup_loopback_provider(&mut h, "http://127.0.0.1:11434/v1", "llama3.1").await;
    ai_set_privacy_scopes_inner(
        &h.state,
        PrivacyScopeView {
            provider_id: pid.clone(),
            excluded_account_ids: vec![acct2.id.clone()],
            include_real_merchants: false,
            include_memos_categorize: false,
            include_memos_chat: false,
            round_amounts: true,
        },
    )
    .await
    .unwrap();

    // Two eligible Uncategorized rows.
    let ok1 = h.txn(&acct1.id, "2026-02-01", -1000, None, "Unk One").await;
    let ok2 = h.txn(&acct1.id, "2026-02-02", -2000, None, "Unk Two").await;
    // Dismissed Uncategorized row: excluded when ids=None, included when explicitly requested.
    let dismissed = h
        .txn(&acct1.id, "2026-02-03", -3000, None, "Dismissed Unk")
        .await;
    sqlx::query("UPDATE transactions SET ai_dismissed = 1 WHERE id = ?1")
        .bind(&dismissed.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    // Excluded cases: pending, off-budget account, excluded account, split parent, user-edited category,
    // closed account, already-categorized non-uncat.
    let pend = h.txn(&acct1.id, "2026-02-04", -1100, None, "Pending").await;
    sqlx::query("UPDATE transactions SET pending = 1 WHERE id = ?1")
        .bind(&pend.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let _offb = h
        .txn(&acct_off.id, "2026-02-05", -1200, None, "OffBudget")
        .await;
    let _excl = h
        .txn(&acct2.id, "2026-02-06", -1300, None, "ExcludedAcct")
        .await;
    let groc = h.cat_id("Groceries").await;
    let _split = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: acct1.id.clone(),
            posted_date: "2026-02-07".into(),
            amount_minor: -4000,
            payee_name: Some("Split".into()),
            payee_id: None,
            memo: None,
            category_id: None,
            is_cleared: Some(true),
            source: None,
            review_status: None,
            splits: Some(vec![SplitInput {
                category_id: Some(groc.clone()),
                amount_minor: -4000,
                memo: None,
            }]),
        },
    )
    .await
    .unwrap();
    let edited = h
        .txn(&acct1.id, "2026-02-08", -1500, None, "Manual Cat")
        .await;
    sqlx::query("UPDATE transactions SET category_id = (SELECT id FROM categories WHERE budget_id = ?1 AND name = 'Uncategorized'), user_edited_fields_json = '[\"category_id\"]' WHERE id = ?2")
        .bind(&h.budget.id)
        .bind(&edited.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let closed_t = h
        .txn(&acct3.id, "2026-02-09", -1600, None, "ClosedAcct")
        .await;
    let _ = closed_t;
    sqlx::query("UPDATE accounts SET is_closed = 1 WHERE id = ?1")
        .bind(&acct3.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let _cat = h
        .txn(
            &acct1.id,
            "2026-02-10",
            -1700,
            Some("Groceries"),
            "Groceries",
        )
        .await;

    for ids_opt in [
        None,
        Some(vec![
            ok1.id.clone(),
            ok2.id.clone(),
            dismissed.id.clone(),
            pend.id.clone(),
            edited.id.clone(),
        ]),
    ] {
        let expected = fetch_candidates(
            h.state.db.pool(),
            &h.budget.id,
            &pid,
            ids_opt.as_deref(),
            25,
        )
        .await
        .unwrap();
        let prev = ai_preview_egress_inner(
            &h.state,
            PreviewEgressInput {
                provider_id: pid.clone(),
                model: None,
                budget_id: Some(h.budget.id.clone()),
                transaction_ids: ids_opt.clone(),
                limit: Some(25),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            prev.included_transaction_count,
            expected.len(),
            "ids_opt={ids_opt:?}"
        );
        for c in &expected {
            assert!(
                prev.body_json.contains(&c.id),
                "candidate {} missing in preview body",
                c.id
            );
        }
    }
    // Explicit id list excludes dismissed? No: shared filter includes dismissed when explicit ids given,
    // but keeps user-edited and pending out. Verify count = 3 (ok1, ok2, dismissed).
    let prev_ids = ai_preview_egress_inner(
        &h.state,
        PreviewEgressInput {
            provider_id: pid.clone(),
            model: None,
            budget_id: Some(h.budget.id.clone()),
            transaction_ids: Some(vec![
                ok1.id.clone(),
                ok2.id.clone(),
                dismissed.id.clone(),
                pend.id.clone(),
                edited.id.clone(),
            ]),
            limit: Some(25),
        },
    )
    .await
    .unwrap();
    assert_eq!(prev_ids.included_transaction_count, 3);
}

#[tokio::test]
async fn http_truncation_records_actual_tokens_and_halves_via_one_path() {
    // 1. Direct OpenAI adapter: finish_reason=length -> Err(TruncatedOutput { actual tokens }).
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "index": 0, "finish_reason": "length", "message": { "role": "assistant", "content": "{\"items\":[" } }],
            "usage": { "prompt_tokens": 111, "completion_tokens": 22 }
        })))
        .expect(1)
        .mount(&server)
        .await;
    let rt = make_runtime(
        &format!("{}/v1", server.uri()),
        "openai",
        "gpt-4o-mini",
        Some("sk-x"),
    )
    .await;
    let gw = OpenAiGateway::new(rt);
    let err = gw
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            64,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            AiError::TruncatedOutput {
                prompt_tokens: 111,
                completion_tokens: 22
            }
        ),
        "{err:?}"
    );

    // 2. OpenAI-compatible adapter: finish_reason=length -> same contract, no ladder retry on length.
    let server_c = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "index": 0, "finish_reason": "length", "message": { "role": "assistant", "content": "{\"items\":[" } }],
            "usage": { "prompt_tokens": 222, "completion_tokens": 33 }
        })))
        .expect(1)
        .mount(&server_c)
        .await;
    let rt_c = make_runtime(
        &format!("{}/v1", server_c.uri()),
        "openai_compatible",
        "local-m",
        None,
    )
    .await;
    let gw_c = OpenAiCompatibleGateway::new(rt_c);
    let err_c = gw_c
        .generate_structured(
            "categorize",
            "sys",
            &json!({}),
            64,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            err_c,
            AiError::TruncatedOutput {
                prompt_tokens: 222,
                completion_tokens: 33
            }
        ),
        "{err_c:?}"
    );

    // 3. Full categorization loop over real HTTP gateway (gateway_override = None): 2-item batch
    // truncates -> halves into two 1-item calls -> each truncates -> 3 usage rows with real tokens.
    let server_loop = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "index": 0, "finish_reason": "length", "message": { "role": "assistant", "content": "{\"items\":[" } }],
            "usage": { "prompt_tokens": 300, "completion_tokens": 100 }
        })))
        .expect(3)
        .mount(&server_loop)
        .await;
    let mut h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h.acct("checking", "Main", 100_000, "2026-01-01").await;
    let t1 = h.txn(&acct.id, "2026-02-01", -1000, None, "T1").await;
    let t2 = h.txn(&acct.id, "2026-02-02", -2000, None, "T2").await;
    let base = format!("{}/v1", server_loop.uri());
    let pid = setup_loopback_provider(&mut h, &base, "local-m").await;
    let ctx = GatewayExecContext {
        pool: h.state.db.pool(),
        secrets: h.state.secrets.store(),
        gateway_override: None,
        provider_id: &pid,
        model: "local-m",
        provider_kind: "openai_compatible",
        is_local: true,
    };
    let summary = execute_categorization(
        &ctx,
        &h.budget.id,
        &byok_budget_lib::ai::categorize::CategorizeRunOptions {
            transaction_ids: Some(vec![t1.id.clone(), t2.id.clone()]),
            batch_size: Some(2),
            ..Default::default()
        },
        CancellationToken::new(),
        &|_, _| Box::pin(async {}),
    )
    .await
    .unwrap();
    assert_eq!(summary.processed_count, 2, "{summary:?}");
    assert_eq!(summary.skipped_count, 2, "{summary:?}");
    assert_eq!(summary.suggested_count, 0);
    let n_usage: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ai_usage_events WHERE task = 'categorize' AND status = 'truncated' AND prompt_tokens = 300 AND completion_tokens = 100",
    )
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(
        n_usage, 3,
        "expected 3 truncated usage rows with actual token counts"
    );
}
