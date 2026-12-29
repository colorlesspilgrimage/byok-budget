//! Integration tests for Codex Responses OAuth inference and in-app browser PKCE sign-in.

use base64::Engine;
use byok_budget_lib::ai::activation::parse_cli_subscription_credentials;
use byok_budget_lib::ai::oauth_browser::extract_loopback_callback;
use byok_budget_lib::ai::oauth_refresh::{CLAUDE_CLIENT_ID, CODEX_CLIENT_ID};
use byok_budget_lib::ai::store::build_gateway_for_provider;
use byok_budget_lib::ai::{api_key_secret_name, oauth_refresh_token_secret_name};
use byok_budget_lib::ai::{ChatRequest, ChatTurnMessage};
use byok_budget_lib::commands::ai::{
    ai_browser_oauth_login_with_inner, ai_upsert_provider_inner,
    import_subscription_credentials_with_overrides_inner, UpsertProviderInput,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn make_jwt(payload: Value) -> String {
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let h = b64.encode(b"{\"alg\":\"none\"}");
    let p = b64.encode(serde_json::to_vec(&payload).unwrap());
    format!("{h}.{p}.sig")
}

fn codex_cli_auth_json(access: &str, refresh: &str, account_id: Option<&str>) -> String {
    let id_claims = json!({
        "exp": (chrono::Utc::now().timestamp() + 7200),
        "https://api.openai.com/auth": { "chatgpt_account_id": account_id.unwrap_or("acct-jwt") }
    });
    let id_tok = make_jwt(id_claims);
    json!({
        "tokens": {
            "access_token": access,
            "refresh_token": refresh,
            "id_token": id_tok,
            "account_id": account_id
        }
    })
    .to_string()
}

fn sse_body(events: &[Value]) -> String {
    let mut s = String::new();
    for ev in events {
        let ty = ev.get("type").and_then(Value::as_str).unwrap_or("message");
        s.push_str(&format!("event: {ty}\ndata: {}\n\n", ev));
    }
    s
}

async fn upsert_openai_oauth(h: &crate::common::Harness, base_url: &str) -> String {
    let v = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "openai".into(),
            name: "ChatGPT Subscription".into(),
            base_url: Some(base_url.to_string()),
            allow_private_network: Some(true),
            context_window: None,
            auth_mode: Some("oauth".into()),
        },
    )
    .await
    .unwrap();
    v.id
}

#[tokio::test]
async fn codex_oauth_import_sets_base_url_account_id_and_default_model() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let pid = upsert_openai_oauth(&h, "https://api.openai.com/v1").await;

    let exp_s = chrono::Utc::now().timestamp() + 7200;
    let at = make_jwt(json!({ "exp": exp_s }));
    let raw = codex_cli_auth_json(&at, "rt-codex-1", Some("acct-explicit"));
    let creds = parse_cli_subscription_credentials("codex_cli", &raw).unwrap();
    assert_eq!(creds.account_id.as_deref(), Some("acct-explicit"));

    import_subscription_credentials_with_overrides_inner(&h.state, "codex_cli", &pid, creds, None)
        .await
        .unwrap();

    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &pid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.auth_mode, "oauth");
    assert_eq!(row.oauth_source.as_deref(), Some("codex_cli"));
    assert_eq!(row.oauth_account_id.as_deref(), Some("acct-explicit"));
    assert_eq!(row.base_url, "https://chatgpt.com/backend-api/codex");
    assert_eq!(
        byok_budget_lib::ai::activation::provider_default_model(&row),
        "gpt-6-luna"
    );
    let stored_at = h
        .state
        .secrets
        .store()
        .get_secret(&api_key_secret_name(&pid))
        .unwrap()
        .unwrap();
    assert_eq!(stored_at, at);
}

#[tokio::test]
async fn codex_responses_gateway_streams_structured_tools_and_routes_oauth() {
    let server = MockServer::start().await;
    let base = format!("{}/backend-api/codex", server.uri());
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();

    let pid = upsert_openai_oauth(&h, "https://api.openai.com/v1").await;
    let exp_s = chrono::Utc::now().timestamp() + 7200;
    let at = make_jwt(json!({ "exp": exp_s, "chatgpt_account_id": "acct-from-jwt" }));
    let creds =
        parse_cli_subscription_credentials("codex_cli", &codex_cli_auth_json(&at, "rt-1", None))
            .unwrap();
    assert_eq!(creds.account_id.as_deref(), Some("acct-jwt"));
    import_subscription_credentials_with_overrides_inner(&h.state, "codex_cli", &pid, creds, None)
        .await
        .unwrap();

    // Point at local mock server while keeping OAuth mode + account id.
    sqlx::query("UPDATE ai_providers SET base_url = ?1 WHERE id = ?2")
        .bind(&base)
        .bind(&pid)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &pid)
        .await
        .unwrap()
        .unwrap();

    // Mount Codex Responses SSE structured output.
    let sse_structured = sse_body(&[
        json!({"type":"response.created","response":{"id":"resp_1"}}),
        json!({"type":"response.output_text.delta","delta":"{\"ok\":"}),
        json!({"type":"response.output_text.delta","delta":"true}"}),
        json!({"type":"response.completed","response":{"id":"resp_1","usage":{"input_tokens":11,"output_tokens":4,"total_tokens":15}}}),
    ]);
    Mock::given(method("POST"))
        .and(path("/backend-api/codex/responses"))
        .and(wiremock::matchers::body_string_contains("json_schema"))
        .and(header("authorization", format!("Bearer {at}")))
        .and(header("chatgpt-account-id", "acct-jwt"))
        .and(header("originator", "codex_cli_rs"))
        .and(header("version", "0.180.0"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse_structured),
        )
        .expect(1)
        .mount(&server)
        .await;

    let built = build_gateway_for_provider(
        h.state.db.pool(),
        h.state.secrets.store(),
        &row,
        "gpt-6-luna",
    )
    .await
    .unwrap();
    assert_eq!(built.endpoint_url, format!("{base}/responses"));

    let out = built
        .gateway
        .generate_structured(
            "probe_ping",
            "Return ok JSON.",
            &json!({"ping": true}),
            128,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        out.value_json.get("ok").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(out.prompt_tokens, Some(11));

    // Verify forbidden params are absent from last request body.
    let reqs = server.received_requests().await.unwrap();
    let last_body: Value = serde_json::from_slice(&reqs.last().unwrap().body).unwrap();
    assert_eq!(last_body.get("stream").and_then(Value::as_bool), Some(true));
    assert_eq!(last_body.get("store").and_then(Value::as_bool), Some(false));
    assert!(last_body.get("max_tokens").is_none());
    assert!(last_body.get("max_output_tokens").is_none());
    assert!(last_body.get("temperature").is_none());
    assert!(last_body.get("top_p").is_none());
    assert_eq!(
        last_body.pointer("/input/0/role").and_then(Value::as_str),
        Some("developer")
    );

    // Tool-calling chat stream: first call emits function_call, verify input mapping on second call.
    let tool_sse = sse_body(&[
        json!({"type":"response.output_item.done","item":{
            "type":"function_call","name":"get_balance","arguments":"{\"account\":\"checking\"}","call_id":"call_42"
        }}),
        json!({"type":"response.completed","response":{"id":"resp_2","usage":{"input_tokens":20,"output_tokens":8}}}),
    ]);
    Mock::given(method("POST"))
        .and(path("/backend-api/codex/responses"))
        .and(wiremock::matchers::body_string_contains("get_balance"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(tool_sse),
        )
        .mount(&server)
        .await;

    let tools = vec![byok_budget_lib::ai::ToolSpec {
        name: "get_balance".into(),
        description: "Get account balance".into(),
        parameters: json!({"type":"object","properties":{"account":{"type":"string"}}}),
    }];
    let req1 = ChatRequest {
        system: "You help with budgets.".into(),
        messages: vec![ChatTurnMessage::user("Balance?")],
        tools: tools.clone(),
        max_output_tokens: 256,
        stream: true,
    };
    let deltas = Arc::new(Mutex::new(Vec::<String>::new()));
    let d2 = deltas.clone();
    let out1 = built
        .gateway
        .chat_completion(
            req1,
            &move |d| d2.lock().unwrap().push(d),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(out1.tool_calls.len(), 1);
    assert_eq!(out1.tool_calls[0].id, "call_42");
    assert_eq!(out1.tool_calls[0].arguments, json!({"account":"checking"}));

    // Multi-turn loop with tool result.
    let tc = out1.tool_calls.clone();
    let req2 = ChatRequest {
        system: "You help with budgets.".into(),
        messages: vec![
            ChatTurnMessage::user("Balance?"),
            ChatTurnMessage::assistant_tool_calls("", tc.clone()),
            ChatTurnMessage::tool_result("call_42", "{\"balance\": 1200}".to_string()),
        ],
        tools,
        max_output_tokens: 256,
        stream: false,
    };
    let _ = built
        .gateway
        .chat_completion(req2, &|_| {}, &CancellationToken::new())
        .await
        .unwrap();

    let reqs = server.received_requests().await.unwrap();
    let last_body: Value = serde_json::from_slice(&reqs.last().unwrap().body).unwrap();
    let input = last_body.get("input").and_then(Value::as_array).unwrap();
    assert!(input.iter().any(
        |i| i.get("type").and_then(Value::as_str) == Some("function_call")
            && i.get("call_id").and_then(Value::as_str) == Some("call_42")
    ));
    assert!(input.iter().any(|i| i.get("type").and_then(Value::as_str)
        == Some("function_call_output")
        && i.get("output").and_then(Value::as_str) == Some("{\"balance\": 1200}")));
    assert_eq!(
        last_body.pointer("/tools/0/name").and_then(Value::as_str),
        Some("get_balance")
    );
}

#[tokio::test]
async fn codex_responses_structured_falls_back_to_function_tool_on_400() {
    let server = MockServer::start().await;
    let base = format!("{}/backend-api/codex", server.uri());
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let pid = upsert_openai_oauth(&h, &base).await;
    let exp_s = chrono::Utc::now().timestamp() + 7200;
    let at = make_jwt(json!({ "exp": exp_s }));
    let creds =
        parse_cli_subscription_credentials("codex_cli", &codex_cli_auth_json(&at, "rt-1", None))
            .unwrap();
    import_subscription_credentials_with_overrides_inner(&h.state, "codex_cli", &pid, creds, None)
        .await
        .unwrap();
    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &pid)
        .await
        .unwrap()
        .unwrap();

    // Low-priority 400 on any request with text.format.
    Mock::given(method("POST"))
        .and(path("/backend-api/codex/responses"))
        .and(wiremock::matchers::body_string_contains("json_schema"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "detail": "Unsupported parameter: text.format"
        })))
        .mount(&server)
        .await;

    // Forced function tool fallback succeeds.
    let fb_sse = sse_body(&[
        json!({"type":"response.output_item.done","item":{
            "type":"function_call","name":"return_result","arguments":"{\"ok\":true}","call_id":"c1"
        }}),
        json!({"type":"response.completed","response":{"id":"r","usage":{"input_tokens":3,"output_tokens":2}}}),
    ]);
    Mock::given(method("POST"))
        .and(path("/backend-api/codex/responses"))
        .and(wiremock::matchers::body_string_contains("return_result"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(fb_sse),
        )
        .mount(&server)
        .await;

    let built = build_gateway_for_provider(
        h.state.db.pool(),
        h.state.secrets.store(),
        &row,
        "gpt-6-luna",
    )
    .await
    .unwrap();
    let out = built
        .gateway
        .generate_structured(
            "probe_ping",
            "Return ok.",
            &json!({}),
            64,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        out.value_json.get("ok").and_then(Value::as_bool),
        Some(true)
    );
}

struct PkceVerifierMatch {
    expected: Arc<Mutex<Option<(String, String)>>>,
}

impl wiremock::Match for PkceVerifierMatch {
    fn matches(&self, request: &Request) -> bool {
        let body = String::from_utf8_lossy(&request.body);
        let pairs: std::collections::HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        if pairs.get("grant_type").map(String::as_str) != Some("authorization_code") {
            return false;
        }
        let Some(verifier) = pairs.get("code_verifier") else {
            return false;
        };
        let guard = self.expected.lock().unwrap();
        let Some((exp_verifier, exp_challenge)) = guard.as_ref() else {
            return false;
        };
        verifier == exp_verifier
            && base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(Sha256::digest(verifier.as_bytes()))
                == *exp_challenge
            && pairs.get("client_id").map(String::as_str) == Some(CODEX_CLIENT_ID)
    }
}

#[tokio::test]
async fn browser_oauth_login_codex_exchanges_code_and_stores_secrets_without_leaking() {
    let server = MockServer::start().await;
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let pid = upsert_openai_oauth(&h, "https://api.openai.com/v1").await;

    let exp_s = chrono::Utc::now().timestamp() + 7200;
    let access_jwt = make_jwt(json!({
        "exp": exp_s,
        "https://api.openai.com/auth": { "chatgpt_account_id": "acct-browser-99" }
    }));
    let pkce_cell: Arc<Mutex<Option<(String, String)>>> = Arc::new(Mutex::new(None));
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(PkceVerifierMatch {
            expected: pkce_cell.clone(),
        })
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": access_jwt,
            "refresh_token": "rt-from-browser",
            "id_token": make_jwt(json!({
                "https://api.openai.com/auth": { "chatgpt_account_id": "acct-browser-99" }
            }))
        })))
        .expect(1)
        .mount(&server)
        .await;

    let token_url = format!("{}/oauth/token", server.uri());
    let status = ai_browser_oauth_login_with_inner(
        &h.state,
        "codex_cli",
        &pid,
        Some(&token_url),
        |plan| async move {
            assert_eq!(plan.redirect_uri, "http://localhost:1455/auth/callback");
            let auth_u = url::Url::parse(&plan.authorize_url).unwrap();
            let q: std::collections::HashMap<_, _> = auth_u.query_pairs().into_owned().collect();
            assert_eq!(
                q.get("client_id").map(String::as_str),
                Some(CODEX_CLIENT_ID)
            );
            *pkce_cell.lock().unwrap() = Some((
                plan.verifier.clone(),
                q.get("code_challenge").cloned().unwrap_or_default(),
            ));
            // Intermediate provider page should not be intercepted.
            let mid = tauri::Url::parse("https://auth.openai.com/u/login?state=abc").unwrap();
            assert!(extract_loopback_callback(&mid, &plan.redirect_uri, &plan.state).is_none());
            // Loopback redirect with correct state yields code.
            let cb = tauri::Url::parse(&format!(
                "{}?code=codex-code-xyz&state={}",
                plan.redirect_uri, plan.state
            ))
            .unwrap();
            let res = extract_loopback_callback(&cb, &plan.redirect_uri, &plan.state)
                .unwrap()
                .unwrap();
            Ok(res)
        },
    )
    .await
    .unwrap();
    assert!(status.has_key);

    let stored_at = h
        .state
        .secrets
        .store()
        .get_secret(&api_key_secret_name(&pid))
        .unwrap()
        .unwrap();
    let stored_rt = h
        .state
        .secrets
        .store()
        .get_secret(&oauth_refresh_token_secret_name(&pid))
        .unwrap()
        .unwrap();
    assert_eq!(stored_at, access_jwt);
    assert_eq!(stored_rt, "rt-from-browser");

    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &pid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.oauth_source.as_deref(), Some("codex_cli"));
    assert_eq!(row.oauth_account_id.as_deref(), Some("acct-browser-99"));
    assert_eq!(row.base_url, "https://chatgpt.com/backend-api/codex");
    assert!(row.oauth_refresh_error.is_none());
}

#[tokio::test]
async fn browser_oauth_login_claude_json_exchange_and_state_mismatch_rejected() {
    let server = MockServer::start().await;
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let p = ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "anthropic".into(),
            name: "Claude Sub".into(),
            base_url: Some("https://api.anthropic.com".into()),
            allow_private_network: None,
            context_window: None,
            auth_mode: Some("oauth".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(CLAUDE_CLIENT_ID, "9d1c250a-e61b-44d9-88ed-5944d1962f5e");

    // State mismatch in callback must abort before token exchange (zero requests hit mock server).
    let token_url = format!("{}/v1/oauth/token", server.uri());
    let res = ai_browser_oauth_login_with_inner(
        &h.state,
        "claude_code",
        &p.id,
        Some(&token_url),
        |plan| async move {
            let cb =
                tauri::Url::parse(&format!("{}?code=abc&state=wrong-state", plan.redirect_uri))
                    .unwrap();
            extract_loopback_callback(&cb, &plan.redirect_uri, &plan.state).unwrap()
        },
    )
    .await;
    assert!(res.is_err());
    assert_eq!(
        h.state
            .secrets
            .store()
            .get_secret(&api_key_secret_name(&p.id))
            .unwrap(),
        None
    );

    // Valid callback exchanges JSON body with state + redirect_uri.
    Mock::given(method("POST"))
        .and(path("/v1/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "sk-ant-oat01-browser",
            "refresh_token": "sk-ant-ort01-browser",
            "expires_in": 28800
        })))
        .expect(1)
        .mount(&server)
        .await;

    let status = ai_browser_oauth_login_with_inner(
        &h.state,
        "claude_code",
        &p.id,
        Some(&token_url),
        |plan| async move {
            let cb = tauri::Url::parse(&format!(
                "{}?code=claude-code-1&state={}",
                plan.redirect_uri, plan.state
            ))
            .unwrap();
            extract_loopback_callback(&cb, &plan.redirect_uri, &plan.state).unwrap()
        },
    )
    .await
    .unwrap();
    assert!(status.has_key);
    let rt = h
        .state
        .secrets
        .store()
        .get_secret(&oauth_refresh_token_secret_name(&p.id))
        .unwrap();
    assert_eq!(rt.as_deref(), Some("sk-ant-ort01-browser"));

    let reqs = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&reqs.last().unwrap().body).unwrap();
    assert_eq!(
        body.get("grant_type").and_then(Value::as_str),
        Some("authorization_code")
    );
    assert_eq!(
        body.get("code").and_then(Value::as_str),
        Some("claude-code-1")
    );
    assert_eq!(
        body.get("code_verifier")
            .and_then(Value::as_str)
            .map(str::len),
        Some(43)
    );
    assert!(body.get("state").and_then(Value::as_str).is_some());
    assert!(body
        .get("redirect_uri")
        .and_then(Value::as_str)
        .unwrap()
        .starts_with("http://localhost:"));
}
