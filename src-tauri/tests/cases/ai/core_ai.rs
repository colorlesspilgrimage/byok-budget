//! Integration tests for required core AI activation, subscription OAuth auth, and proactive agent tools.

use std::collections::{HashMap, HashSet};

use byok_budget_lib::ai::activation::compute_ai_readiness;
use byok_budget_lib::ai::insights::compute_proactive_insights;
use byok_budget_lib::ai::privacy::PrivacyScope;
use byok_budget_lib::ai::tools::{
    execute_tool, is_allowed_tool_name, tool_label, tool_specs, ToolContext,
};
use byok_budget_lib::commands::ai::{
    ai_activate_provider_inner, ai_clear_api_key_inner, ai_enqueue_categorize_job_inner,
    ai_get_readiness_inner, ai_get_routing_inner, ai_get_settings_inner,
    ai_import_local_subscription_inner, ai_proactive_insights_inner, ai_save_api_key_inner,
    ai_upsert_provider_inner, UpsertProviderInput,
};
use byok_budget_lib::commands::goals::create_savings_goal_inner;
use byok_budget_lib::plaid::types::CreateSavingsGoalInput;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn mount_openai_probe_ok(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "object": "list",
            "data": [{ "id": "test-model", "object": "model" }]
        })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "cmpl-1",
            "object": "chat.completion",
            "created": 1,
            "model": "test-model",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "{\"ok\":true}" },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 5, "completion_tokens": 5, "total_tokens": 10 }
        })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn activation_requires_live_verified_credential_and_tracks_fingerprint() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();

    // Unconfigured at start: not ready, settings forced on.
    let initial = ai_get_readiness_inner(&h.state).await.unwrap();
    assert!(!initial.ready);
    assert!(!initial.has_credential);
    let s = ai_get_settings_inner(&h.state).await.unwrap();
    assert!(s.enabled && s.categorize_enabled);

    // Queueing categorization is never blocked by a master switch; it fails only on missing model route.
    let _ = ai_enqueue_categorize_job_inner(&h.state, &h.budget.id, None).await;

    // Empty key is rejected even for loopback endpoints.
    let server = MockServer::start().await;
    mount_openai_probe_ok(&server).await;

    let p = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "openai_compatible".into(),
            name: "Loopback LLM".into(),
            base_url: Some(format!("{}/v1", server.uri())),
            allow_private_network: Some(true),
            context_window: None,
            auth_mode: None,
        },
    )
    .await
    .unwrap();

    let empty_err = ai_save_api_key_inner(&h.state, &p.id, "   ")
        .await
        .unwrap_err();
    assert_eq!(empty_err.code, "validation_error");

    // Saving a key alone is not enough: activation requires live verification.
    ai_save_api_key_inner(&h.state, &p.id, "sk-live-secret-1234")
        .await
        .unwrap();
    let after_key = ai_get_readiness_inner(&h.state).await.unwrap();
    assert!(after_key.has_credential);
    assert!(!after_key.ready);

    // Activation runs live probe + structured-output inference ping and sets default routing.
    let active = ai_activate_provider_inner(&h.state, &p.id, Some("test-model".into()), None)
        .await
        .unwrap();
    assert!(active.ready, "expected ready after activation: {active:?}");
    assert!(active.activated);
    assert_eq!(active.key_last4.as_deref(), Some("1234"));

    let routing = ai_get_routing_inner(&h.state).await.unwrap();
    assert!(routing
        .routes
        .iter()
        .all(|r| r.provider_id.as_deref() == Some(p.id.as_str())));

    let auto_ai: i64 =
        sqlx::query_scalar("SELECT auto_ai_on_sync FROM plaid_settings WHERE id = 1")
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    assert_eq!(auto_ai, 1);

    // Credential rotation invalidates readiness until re-verified.
    ai_save_api_key_inner(&h.state, &p.id, "sk-rotated-9999")
        .await
        .unwrap();
    let rotated = compute_ai_readiness(h.state.db.pool(), h.state.secrets.store())
        .await
        .unwrap();
    assert!(rotated.has_credential);
    assert!(!rotated.ready);

    ai_save_api_key_inner(&h.state, &p.id, "sk-live-secret-1234")
        .await
        .unwrap();
    let restored = ai_get_readiness_inner(&h.state).await.unwrap();
    assert!(
        restored.ready,
        "restoring original credential restores verified fingerprint"
    );

    // Clearing the credential drops readiness immediately.
    ai_clear_api_key_inner(&h.state, &p.id).await.unwrap();
    let cleared = ai_get_readiness_inner(&h.state).await.unwrap();
    assert!(!cleared.ready && !cleared.has_credential);
}

#[tokio::test]
async fn anthropic_subscription_oauth_uses_bearer_and_survives_models_401() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let server = MockServer::start().await;

    // OAuth token scoped for inference only: /v1/models returns 401, /v1/messages works with Bearer.
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"error": {"message": "forbidden"}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("authorization", "Bearer oat-subscription-token"))
        .and(header("anthropic-beta", "oauth-2025-04-20"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "model": "claude-test",
            "content": [{ "type": "tool_use", "id": "toolu_1", "name": "probe_ping", "input": { "ok": true } }],
            "stop_reason": "tool_use",
            "usage": { "input_tokens": 5, "output_tokens": 5 }
        })))
        .mount(&server)
        .await;

    let p = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "anthropic".into(),
            name: "Claude Subscription".into(),
            base_url: Some(server.uri()),
            allow_private_network: Some(true),
            context_window: None,
            auth_mode: Some("oauth".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(p.auth_mode, "oauth");

    ai_save_api_key_inner(&h.state, &p.id, "oat-subscription-token")
        .await
        .unwrap();
    let active = ai_activate_provider_inner(&h.state, &p.id, Some("claude-test".into()), None)
        .await
        .unwrap();
    assert!(
        active.ready,
        "OAuth inference-only token should activate: {active:?}"
    );
    assert_eq!(active.auth_mode, "oauth");

    assert!(
        ai_import_local_subscription_inner(&h.state, "bogus_source", &p.id)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn savings_goal_tool_and_proactive_insights_work_locally() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    assert!(is_allowed_tool_name("get_savings_goals"));
    assert_eq!(tool_label("get_savings_goals"), "Reviewing savings goals");
    assert!(tool_specs().iter().any(|s| s.name == "get_savings_goals"));

    h.acct("checking", "Checking", 500_000, "2026-01-01").await;
    let cat_id = h.cat_id("Groceries").await;
    create_savings_goal_inner(
        &h.state,
        &CreateSavingsGoalInput {
            budget_id: h.budget.id.clone(),
            name: "Emergency Fund".into(),
            category_id: cat_id.clone(),
            target_minor: 1_000_000,
            target_date: Some("2027-12-31".into()),
        },
    )
    .await
    .unwrap();
    h.bud("2026-06", "Groceries", 50_000).await;

    let scope = PrivacyScope {
        excluded_account_ids: vec![],
        include_real_merchants: false,
        include_memos_categorize: true,
        include_memos_chat: false,
        round_amounts: false,
    };
    let tctx = ToolContext {
        pool: h.state.db.pool(),
        budget_id: &h.budget.id,
        currency_code: "USD".to_string(),
        scope: &scope,
        global_round_amounts: false,
        account_aliases: HashMap::new(),
        excluded_accounts: HashSet::new(),
    };
    let out = execute_tool(&tctx, "get_savings_goals", &json!({}))
        .await
        .unwrap();
    let goals = out.model_payload["goals"].as_array().unwrap();
    assert_eq!(goals.len(), 1);
    assert_eq!(goals[0]["name"], "Emergency Fund");
    assert_eq!(goals[0]["categoryId"], cat_id);

    let insights = compute_proactive_insights(h.state.db.pool(), &h.budget.id, Some("2026-06"))
        .await
        .unwrap();
    assert!(!insights.is_empty());
    assert!(insights.iter().any(|i| i.kind == "goal"));

    let via_cmd = ai_proactive_insights_inner(&h.state, &h.budget.id, Some("2026-06"))
        .await
        .unwrap();
    assert_eq!(via_cmd, insights);
}
