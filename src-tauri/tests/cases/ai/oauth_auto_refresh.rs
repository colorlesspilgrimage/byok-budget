//! Integration tests for OAuth subscription auto-refresh and lockout interaction.

use base64::Engine;
use byok_budget_lib::ai::activation::{
    compute_ai_readiness, parse_cli_subscription_credentials,
    read_subscription_credentials_from_dir,
};
use byok_budget_lib::ai::oauth_refresh::{
    ensure_fresh_oauth_token_with_overrides, jwt_exp_ms, request_token_refresh, CLAUDE_CLIENT_ID,
    CODEX_CLIENT_ID,
};
use byok_budget_lib::ai::{api_key_secret_name, oauth_refresh_token_secret_name};
use byok_budget_lib::commands::ai::{
    ai_activate_provider_inner, ai_clear_api_key_inner, ai_delete_provider_inner,
    ai_get_readiness_inner, ai_import_local_subscription_inner, ai_save_api_key_inner,
    ai_upsert_provider_inner, import_subscription_credentials_with_overrides_inner,
    UpsertProviderInput,
};
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn claude_creds(access: &str, refresh: Option<&str>, expires_at_ms: i64) -> String {
    json!({
        "claudeAiOauth": {
            "accessToken": access,
            "refreshToken": refresh,
            "expiresAt": expires_at_ms,
            "scopes": ["user:inference", "user:profile"],
            "subscriptionType": "max"
        }
    })
    .to_string()
}

async fn upsert_anthropic_oauth(
    h: &crate::common::Harness,
    base_url: &str,
) -> byok_budget_lib::ai::store::AiProviderView {
    ai_upsert_provider_inner(
        &h.state,
        UpsertProviderInput {
            id: None,
            kind: "anthropic".into(),
            name: "Claude Subscription".into(),
            base_url: Some(base_url.to_string()),
            allow_private_network: Some(true),
            context_window: None,
            auth_mode: Some("oauth".into()),
        },
    )
    .await
    .unwrap()
}

async fn mount_anthropic_probe(server: &MockServer, expected_bearer: &'static str) {
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("authorization", expected_bearer))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "model": "claude-test",
            "content": [{ "type": "tool_use", "id": "toolu_1", "name": "probe_ping", "input": { "ok": true } }],
            "stop_reason": "tool_use",
            "usage": { "input_tokens": 5, "output_tokens": 5 }
        })))
        .mount(server)
        .await;
}

async fn mount_claude_token_endpoint(
    server: &MockServer,
    expected_rt: &str,
    new_at: &str,
    new_rt: &str,
) {
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(header("anthropic-beta", "oauth-2025-04-20"))
        .and(body_partial_json(json!({
            "grant_type": "refresh_token",
            "client_id": CLAUDE_CLIENT_ID,
            "refresh_token": expected_rt,
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": new_at,
            "refresh_token": new_rt,
            "token_type": "Bearer",
            "expires_in": 28800
        })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn expired_claude_import_refreshes_rotates_rt_and_keeps_activation_unlocked() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let server = MockServer::start().await;

    // Import with an already-expired access token and live refresh token: refreshes immediately.
    mount_claude_token_endpoint(&server, "rt-1", "at-imported-2", "rt-2").await;
    let p = upsert_anthropic_oauth(&h, &server.uri()).await;
    let creds = parse_cli_subscription_credentials(
        "claude_code",
        &claude_creds(
            "at-expired-1",
            Some("rt-1"),
            chrono::Utc::now().timestamp_millis() - 60_000,
        ),
    )
    .unwrap();

    let status = import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p.id,
        creds,
        Some(&format!("{}/oauth/token", server.uri())),
    )
    .await
    .expect("expired token with RT should refresh on import");

    assert!(status.has_key);
    assert_eq!(status.key_last4.as_deref(), Some("ed-2"));
    let secrets = h.state.secrets.store();
    assert_eq!(
        secrets
            .get_secret(&api_key_secret_name(&p.id))
            .unwrap()
            .as_deref(),
        Some("at-imported-2")
    );
    assert_eq!(
        secrets
            .get_secret(&oauth_refresh_token_secret_name(&p.id))
            .unwrap()
            .as_deref(),
        Some("rt-2"),
        "rotated refresh token must be persisted, never the spent one"
    );

    // Activate with the refreshed access token.
    let token_url = format!("{}/oauth/token", server.uri());
    mount_anthropic_probe(&server, "Bearer at-imported-2").await;
    let active = ai_activate_provider_inner(&h.state, &p.id, Some("claude-test".into()), None)
        .await
        .unwrap();
    assert!(active.ready, "activation failed: {active:?}");

    // Simulate token nearing expiry later and rotate again via background/gateway refresh path.
    sqlx::query("UPDATE ai_providers SET oauth_expires_at = ?1 WHERE id = ?2")
        .bind("2020-01-01T00:00:00Z")
        .bind(&p.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    mount_claude_token_endpoint(&server, "rt-2", "at-refreshed-3", "rt-3").await;

    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &p.id)
        .await
        .unwrap()
        .unwrap();
    let refreshed = ensure_fresh_oauth_token_with_overrides(
        h.state.db.pool(),
        secrets,
        &row,
        false,
        Some(&token_url),
        None,
    )
    .await
    .unwrap();
    assert_eq!(refreshed.as_deref(), Some("at-refreshed-3"));

    // Fingerprint must have been re-synced atomically — user stays unlocked.
    let ready = compute_ai_readiness(h.state.db.pool(), secrets)
        .await
        .unwrap();
    assert!(
        ready.ready,
        "auto-refresh must rebind activation fingerprint so user stays unlocked: {ready:?}"
    );
    assert_eq!(
        secrets
            .get_secret(&oauth_refresh_token_secret_name(&p.id))
            .unwrap()
            .as_deref(),
        Some("rt-3")
    );
    // Subsequent gateway builds do not re-refresh (expiry is ~8h in the future).
    let ready_ipc = ai_get_readiness_inner(&h.state).await.unwrap();
    assert!(ready_ipc.ready);
}

#[tokio::test]
async fn external_key_overwrite_and_manual_save_still_lock_out() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let server = MockServer::start().await;
    mount_claude_token_endpoint(&server, "rt-ext-1", "at-ext-2", "rt-ext-2").await;
    mount_anthropic_probe(&server, "Bearer at-ext-2").await;

    let p = upsert_anthropic_oauth(&h, &server.uri()).await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p.id,
        parse_cli_subscription_credentials(
            "claude_code",
            &claude_creds("at-ext-1", Some("rt-ext-1"), now_ms - 1000),
        )
        .unwrap(),
        Some(&format!("{}/oauth/token", server.uri())),
    )
    .await
    .unwrap();
    let active = ai_activate_provider_inner(&h.state, &p.id, Some("claude-test".into()), None)
        .await
        .unwrap();
    assert!(active.ready);

    // Direct secret mutation outside the refresh module still breaks the fingerprint.
    h.state
        .secrets
        .store()
        .set_secret(&api_key_secret_name(&p.id), "user-pasted-other-token")
        .unwrap();
    let after_external = compute_ai_readiness(h.state.db.pool(), h.state.secrets.store())
        .await
        .unwrap();
    assert!(
        !after_external.ready,
        "external secret edit must still trigger lockout"
    );

    // Manual key save clears refresh token linkage and also breaks activation.
    ai_save_api_key_inner(&h.state, &p.id, "manual-key-9999")
        .await
        .unwrap();
    assert!(!h
        .state
        .secrets
        .store()
        .has_secret(&oauth_refresh_token_secret_name(&p.id))
        .unwrap());
    let after_manual = ai_get_readiness_inner(&h.state).await.unwrap();
    assert!(!after_manual.ready);
}

#[tokio::test]
async fn invalid_grant_sets_terminal_error_locks_readiness_and_recovers_on_reimport() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let server = MockServer::start().await;
    mount_claude_token_endpoint(&server, "rt-ok-1", "at-live-1", "rt-ok-2").await;
    mount_anthropic_probe(&server, "Bearer at-live-1").await;

    let p = upsert_anthropic_oauth(&h, &server.uri()).await;
    let future_ms = chrono::Utc::now().timestamp_millis() + 3_600_000;
    import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p.id,
        parse_cli_subscription_credentials(
            "claude_code",
            &claude_creds("at-live-1", Some("rt-ok-2"), future_ms),
        )
        .unwrap(),
        Some(&format!("{}/oauth/token", server.uri())),
    )
    .await
    .unwrap();
    let active = ai_activate_provider_inner(&h.state, &p.id, Some("claude-test".into()), None)
        .await
        .unwrap();
    assert!(active.ready);

    // Force expiry and mount a 400 invalid_grant response.
    sqlx::query("UPDATE ai_providers SET oauth_expires_at = '2020-01-01T00:00:00Z' WHERE id = ?1")
        .bind(&p.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "invalid_grant",
            "error_description": "Refresh token not found or invalid",
            "access_token": "leaked-token-must-not-appear"
        })))
        .mount(&server)
        .await;

    let readiness = ai_get_readiness_inner(&h.state).await.unwrap();
    // First readiness pass triggers refresh which sets oauth_refresh_error; next compute returns locked.
    let readiness2 = ai_get_readiness_inner(&h.state).await.unwrap();
    assert!(
        !readiness2.ready || !readiness.ready,
        "invalid_grant must lock readiness"
    );
    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &p.id)
        .await
        .unwrap()
        .unwrap();
    let err = row.oauth_refresh_error.expect("terminal error recorded");
    assert!(err.contains("invalid_grant"));
    assert!(!err.contains("leaked-token-must-not-appear"));

    // Re-importing a fresh valid subscription clears terminal flag and re-activates.
    import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p.id,
        parse_cli_subscription_credentials(
            "claude_code",
            &claude_creds("at-fresh-reimport", Some("rt-fresh"), future_ms),
        )
        .unwrap(),
        Some(&format!("{}/oauth/token", server.uri())),
    )
    .await
    .unwrap();
    mount_anthropic_probe(&server, "Bearer at-fresh-reimport").await;
    let reactivated = ai_activate_provider_inner(&h.state, &p.id, Some("claude-test".into()), None)
        .await
        .unwrap();
    assert!(
        reactivated.ready,
        "re-import should unlock: {reactivated:?}"
    );
}

#[tokio::test]
async fn transient_refresh_failures_do_not_lock_out_or_drop_tokens() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let server = MockServer::start().await;
    mount_claude_token_endpoint(&server, "rt-t-1", "at-t-2", "rt-t-2").await;
    mount_anthropic_probe(&server, "Bearer at-t-2").await;

    let p = upsert_anthropic_oauth(&h, &server.uri()).await;
    let past_ms = chrono::Utc::now().timestamp_millis() - 10_000;
    import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p.id,
        parse_cli_subscription_credentials(
            "claude_code",
            &claude_creds("at-t-old", Some("rt-t-1"), past_ms),
        )
        .unwrap(),
        Some(&format!("{}/oauth/token", server.uri())),
    )
    .await
    .unwrap();
    let active = ai_activate_provider_inner(&h.state, &p.id, Some("claude-test".into()), None)
        .await
        .unwrap();
    assert!(active.ready);

    sqlx::query("UPDATE ai_providers SET oauth_expires_at = '2020-01-01T00:00:00Z' WHERE id = ?1")
        .bind(&p.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(503).set_body_string("upstream maintenance"))
        .mount(&server)
        .await;

    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &p.id)
        .await
        .unwrap()
        .unwrap();
    let out = ensure_fresh_oauth_token_with_overrides(
        h.state.db.pool(),
        h.state.secrets.store(),
        &row,
        false,
        Some(&format!("{}/oauth/token", server.uri())),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        out, None,
        "transient failure must not overwrite stored token"
    );
    assert!(h
        .state
        .secrets
        .store()
        .has_secret(&oauth_refresh_token_secret_name(&p.id))
        .unwrap());
    assert!(
        compute_ai_readiness(h.state.db.pool(), h.state.secrets.store())
            .await
            .unwrap()
            .ready
    );
}

#[tokio::test]
async fn codex_credentials_parse_jwt_exp_and_refresh_uses_official_json_contract() {
    let tmp = tempfile::tempdir().unwrap();
    let codex_dir = tmp.path().join(".codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
        r#"{"exp":1900000000,"https://api.openai.com/auth":{"chatgpt_account_id":"acct_123"}}"#,
    );
    let access_jwt = format!("eyJhbGciOiJIUzI1NiJ9.{payload}.sig");
    std::fs::write(
        codex_dir.join("auth.json"),
        json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "id_token": access_jwt,
                "access_token": access_jwt,
                "refresh_token": "rt_codex_1",
                "account_id": "acct_123"
            },
            "last_refresh": "2026-12-01T00:00:00Z"
        })
        .to_string(),
    )
    .unwrap();

    let parsed = read_subscription_credentials_from_dir("codex_cli", tmp.path()).unwrap();
    assert_eq!(parsed.access_token, access_jwt);
    assert_eq!(parsed.refresh_token.as_deref(), Some("rt_codex_1"));
    assert_eq!(parsed.expires_at_ms, Some(1_900_000_000_000));
    assert_eq!(jwt_exp_ms(&access_jwt), Some(1_900_000_000_000));

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(header("content-type", "application/json"))
        .and(body_partial_json(json!({
            "client_id": CODEX_CLIENT_ID,
            "grant_type": "refresh_token",
            "refresh_token": "rt_codex_1"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "new-codex-at",
            "id_token": "new-id-token",
            "expires_in": 864000
        })))
        .mount(&server)
        .await;

    let client = reqwest::Client::new();
    let refreshed = request_token_refresh(
        &client,
        &format!("{}/oauth/token", server.uri()),
        "codex_cli",
        "rt_codex_1",
    )
    .await
    .expect("codex refresh should succeed");
    assert_eq!(refreshed.access_token, "new-codex-at");
    assert_eq!(
        refreshed.refresh_token, "rt_codex_1",
        "keep prior refresh token when response omits a new one"
    );
}

#[tokio::test]
async fn clear_and_delete_provider_remove_refresh_tokens_and_metadata() {
    let h = crate::common::Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let server = MockServer::start().await;
    mount_claude_token_endpoint(&server, "rt-c-1", "at-c-2", "rt-c-2").await;
    let p = upsert_anthropic_oauth(&h, &server.uri()).await;
    let past_ms = chrono::Utc::now().timestamp_millis() - 1000;

    import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p.id,
        parse_cli_subscription_credentials(
            "claude_code",
            &claude_creds("at-c-1", Some("rt-c-1"), past_ms),
        )
        .unwrap(),
        Some(&format!("{}/oauth/token", server.uri())),
    )
    .await
    .unwrap();
    assert!(h
        .state
        .secrets
        .store()
        .has_secret(&oauth_refresh_token_secret_name(&p.id))
        .unwrap());

    ai_clear_api_key_inner(&h.state, &p.id).await.unwrap();
    assert!(!h
        .state
        .secrets
        .store()
        .has_secret(&oauth_refresh_token_secret_name(&p.id))
        .unwrap());
    let row = byok_budget_lib::ai::store::get_provider_row(h.state.db.pool(), &p.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.oauth_source, None);
    assert_eq!(row.oauth_expires_at, None);

    // Re-import then delete provider entirely.
    import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p.id,
        parse_cli_subscription_credentials(
            "claude_code",
            &claude_creds("at-c-1", Some("rt-c-1"), past_ms),
        )
        .unwrap(),
        Some(&format!("{}/oauth/token", server.uri())),
    )
    .await
    .unwrap();
    ai_delete_provider_inner(&h.state, &p.id).await.unwrap();
    assert!(!h
        .state
        .secrets
        .store()
        .has_secret(&oauth_refresh_token_secret_name(&p.id))
        .unwrap());

    // Expired access token with NO refresh token must error rather than save a dead credential.
    let p2 = upsert_anthropic_oauth(&h, &server.uri()).await;
    let err = import_subscription_credentials_with_overrides_inner(
        &h.state,
        "claude_code",
        &p2.id,
        parse_cli_subscription_credentials("claude_code", &claude_creds("at-dead", None, past_ms))
            .unwrap(),
        None,
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains("no refresh token")
            || format!("{err:?}").contains("refresh token")
    );

    assert!(
        ai_import_local_subscription_inner(&h.state, "unknown_cli", &p2.id)
            .await
            .is_err()
    );
}
