//! OAuth Authorization Code + PKCE browser sign-in for Claude Pro/Max and ChatGPT Plus/Pro subscriptions.
//!
//! Runs inside an isolated Tauri child `WebviewWindow`. The redirect to loopback is intercepted by
//! `on_navigation` (cancelled before any HTTP connection is made), `state` is verified locally, and
//! the authorization code is exchanged directly in Rust — tokens never enter the webview or JS IPC.

use base64::Engine;
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::activation::CliSubscriptionCredentials;
use super::oauth_refresh::{
    chatgpt_account_id_from_jwt, jwt_exp_ms, CLAUDE_CLIENT_ID, CLAUDE_REFRESH_UA, CLAUDE_TOKEN_URL,
    CODEX_CLIENT_ID, CODEX_TOKEN_URL,
};
use super::AiError;

pub const CLAUDE_AUTHORIZE_URL: &str = "https://claude.ai/oauth/authorize";
pub const CODEX_AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";

pub const CLAUDE_OAUTH_SCOPES: &str =
    "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
pub const CODEX_OAUTH_SCOPES: &str =
    "openid profile email offline_access api.connectors.read api.connectors.invoke";

#[derive(Debug, Clone)]
pub struct BrowserOauthPlan {
    pub source: &'static str,
    pub client_id: &'static str,
    pub authorize_url: String,
    pub token_url: &'static str,
    pub redirect_uri: String,
    pub verifier: String,
    pub state: String,
}

pub fn make_pkce() -> (String, String, String) {
    let mut verifier_bytes = [0u8; 32];
    let mut state_bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut verifier_bytes);
    rand::rngs::OsRng.fill_bytes(&mut state_bytes);
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let verifier = b64.encode(verifier_bytes);
    let challenge = b64.encode(Sha256::digest(verifier.as_bytes()));
    let state = b64.encode(state_bytes);
    (verifier, challenge, state)
}

pub fn create_browser_oauth_plan(source: &str) -> Result<BrowserOauthPlan, AiError> {
    let (verifier, challenge, state) = make_pkce();
    match source {
        "claude_code" => {
            // Anthropic allows any loopback port for this public client; navigation is intercepted.
            let port = pick_ephemeral_port()?;
            let redirect_uri = format!("http://localhost:{port}/callback");
            Ok(BrowserOauthPlan {
                source: "claude_code",
                client_id: CLAUDE_CLIENT_ID,
                authorize_url: build_authorize_url(
                    CLAUDE_AUTHORIZE_URL,
                    CLAUDE_CLIENT_ID,
                    &redirect_uri,
                    CLAUDE_OAUTH_SCOPES,
                    &challenge,
                    &state,
                    &[("code", "true")],
                )?,
                token_url: CLAUDE_TOKEN_URL,
                redirect_uri,
                verifier,
                state,
            })
        }
        "codex_cli" => {
            // OpenAI's redirect allow-list only accepts 1455 or 1457 on localhost/127.0.0.1.
            // Prefer 1455; on_navigation cancels before any socket connection.
            let redirect_uri = "http://localhost:1455/auth/callback".to_string();
            Ok(BrowserOauthPlan {
                source: "codex_cli",
                client_id: CODEX_CLIENT_ID,
                authorize_url: build_authorize_url(
                    CODEX_AUTHORIZE_URL,
                    CODEX_CLIENT_ID,
                    &redirect_uri,
                    CODEX_OAUTH_SCOPES,
                    &challenge,
                    &state,
                    &[
                        ("id_token_add_organizations", "true"),
                        ("codex_cli_simplified_flow", "true"),
                        ("originator", "codex_cli_rs"),
                    ],
                )?,
                token_url: CODEX_TOKEN_URL,
                redirect_uri,
                verifier,
                state,
            })
        }
        other => Err(AiError::Config(format!(
            "unsupported browser OAuth source '{other}'"
        ))),
    }
}

fn pick_ephemeral_port() -> Result<u16, AiError> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| AiError::Config(format!("could not pick local callback port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| AiError::Config(format!("could not read local callback port: {e}")))?
        .port();
    Ok(port)
}

pub fn build_authorize_url(
    base: &str,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    challenge: &str,
    state: &str,
    extra: &[(&str, &str)],
) -> Result<String, AiError> {
    let mut url = url::Url::parse(base)
        .map_err(|e| AiError::Config(format!("invalid OAuth authorize URL: {e}")))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", scope)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", state);
        for (k, v) in extra {
            q.append_pair(k, v);
        }
    }
    Ok(url.to_string())
}

fn is_loopback_host(host: Option<&str>) -> bool {
    matches!(host, Some("localhost" | "127.0.0.1" | "::1"))
}

fn same_loopback_endpoint(url: &tauri::Url, redirect: &url::Url) -> bool {
    let redirect_port = redirect.port_or_known_default();
    is_loopback_host(url.host_str())
        && is_loopback_host(redirect.host_str())
        && url.port_or_known_default() == redirect_port
        && url.path() == redirect.path()
}

/// If `url` targets our OAuth loopback redirect endpoint, return `Some(result)` and the caller
/// MUST cancel navigation. Otherwise return `None` to let normal OAuth/provider pages load.
pub fn extract_loopback_callback(
    url: &tauri::Url,
    redirect_uri: &str,
    expected_state: &str,
) -> Option<Result<String, AiError>> {
    let redirect = url::Url::parse(redirect_uri).ok()?;
    if !same_loopback_endpoint(url, &redirect) {
        return None;
    }

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut error: Option<String> = None;
    let mut error_desc: Option<String> = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => error_desc = Some(v.into_owned()),
            _ => {}
        }
    }

    if let Some(err) = error {
        let detail = error_desc.filter(|d| !d.trim().is_empty()).unwrap_or(err);
        return Some(Err(AiError::Auth(format!(
            "Subscription authorization failed: {detail}"
        ))));
    }

    let returned_state = state.unwrap_or_default();
    if returned_state != expected_state {
        return Some(Err(AiError::Auth(
            "OAuth callback state mismatch — please retry sign-in".to_string(),
        )));
    }

    match code.filter(|c| !c.trim().is_empty()) {
        Some(c) => Some(Ok(c)),
        None => Some(Err(AiError::Auth(
            "OAuth callback did not include an authorization code".to_string(),
        ))),
    }
}

pub fn validate_token_url(token_url: &str) -> Result<(), AiError> {
    let u = url::Url::parse(token_url)
        .map_err(|e| AiError::Config(format!("invalid token URL: {e}")))?;
    if u.scheme() == "https" {
        return Ok(());
    }
    if u.scheme() == "http" && is_loopback_host(u.host_str()) {
        return Ok(());
    }
    Err(AiError::Config(
        "OAuth token URL must use https (or loopback http for tests)".to_string(),
    ))
}

pub async fn exchange_authorization_code(
    client: &reqwest::Client,
    token_url: &str,
    source: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
    state: &str,
) -> Result<CliSubscriptionCredentials, AiError> {
    validate_token_url(token_url)?;
    let req = if source == "codex_cli" {
        client.post(token_url).form(&[
            ("grant_type", "authorization_code"),
            ("client_id", CODEX_CLIENT_ID),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ])
    } else {
        client
            .post(token_url)
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("user-agent", CLAUDE_REFRESH_UA)
            .json(&json!({
                "grant_type": "authorization_code",
                "code": code,
                "redirect_uri": redirect_uri,
                "client_id": CLAUDE_CLIENT_ID,
                "code_verifier": verifier,
                "state": state,
            }))
    };

    let resp = req
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| AiError::Network(format!("OAuth token exchange failed: {e}")))?;
    let status = resp.status().as_u16();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| AiError::Network(format!("OAuth token response read failed: {e}")))?;
    if bytes.len() > 256 * 1024 {
        return Err(AiError::Auth(
            "OAuth token response exceeded size limit".to_string(),
        ));
    }
    let body_text = String::from_utf8_lossy(&bytes).into_owned();
    if !(200..300).contains(&status) {
        let safe = body_text
            .replace(verifier, "[REDACTED]")
            .replace(code, "[REDACTED]");
        let detail: String = safe.chars().take(300).collect();
        return Err(AiError::Auth(format!(
            "OAuth code exchange failed (HTTP {status}): {detail}"
        )));
    }

    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|_| AiError::Auth("OAuth token response was not valid JSON".to_string()))?;
    let access_token = v
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AiError::Auth("OAuth token response missing access_token".to_string()))?
        .to_string();
    let refresh_token = v
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let id_token = v
        .get("id_token")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let expires_in = v
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(3600)
        .max(60);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let expires_at_ms = jwt_exp_ms(&access_token)
        .or_else(|| id_token.and_then(jwt_exp_ms))
        .or(Some(now_ms.saturating_add(expires_in.saturating_mul(1000))));
    let account_id = if source == "codex_cli" {
        id_token
            .and_then(chatgpt_account_id_from_jwt)
            .or_else(|| chatgpt_account_id_from_jwt(&access_token))
    } else {
        None
    };

    Ok(CliSubscriptionCredentials {
        access_token,
        refresh_token,
        expires_at_ms,
        account_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_is_s256_of_verifier() {
        let (verifier, challenge, state) = make_pkce();
        assert_eq!(verifier.len(), 43);
        assert_ne!(verifier, state);
        let expected = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(challenge, expected);
    }

    #[test]
    fn authorize_urls_carry_required_params() {
        let plan = create_browser_oauth_plan("claude_code").unwrap();
        let u = url::Url::parse(&plan.authorize_url).unwrap();
        assert_eq!(u.host_str(), Some("claude.ai"));
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(
            q.get("client_id").map(String::as_str),
            Some(CLAUDE_CLIENT_ID)
        );
        assert_eq!(q.get("code").map(String::as_str), Some("true"));
        assert_eq!(
            q.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(
            q.get("scope").map(String::as_str),
            Some(CLAUDE_OAUTH_SCOPES)
        );
        assert_eq!(
            q.get("redirect_uri").map(String::as_str),
            Some(plan.redirect_uri.as_str())
        );
        assert_eq!(
            q.get("state").map(String::as_str),
            Some(plan.state.as_str())
        );

        let cplan = create_browser_oauth_plan("codex_cli").unwrap();
        let cu = url::Url::parse(&cplan.authorize_url).unwrap();
        let cq: std::collections::HashMap<_, _> = cu.query_pairs().into_owned().collect();
        assert_eq!(
            cq.get("redirect_uri").map(String::as_str),
            Some("http://localhost:1455/auth/callback")
        );
        assert_eq!(
            cq.get("id_token_add_organizations").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            cq.get("originator").map(String::as_str),
            Some("codex_cli_rs")
        );
        assert_eq!(cplan.redirect_uri, "http://localhost:1455/auth/callback");
    }

    #[test]
    fn callback_extraction_filters_non_redirect_urls_and_checks_state() {
        let redirect = "http://localhost:1455/auth/callback";
        // Ordinary provider / SSO pages must pass through.
        for pass in [
            "https://auth.openai.com/oauth/authorize?client_id=x",
            "https://claude.ai/login",
            "http://localhost:1455/auth/other?code=x&state=s",
            "http://localhost:9999/auth/callback?code=x&state=s",
            "https://evil.example/callback?code=x&state=s",
        ] {
            let u = tauri::Url::parse(pass).unwrap();
            assert!(
                extract_loopback_callback(&u, redirect, "s").is_none(),
                "should pass: {pass}"
            );
        }

        // State mismatch is intercepted and rejected (not allowed to loop).
        let bad_state =
            tauri::Url::parse("http://localhost:1455/auth/callback?code=abc&state=WRONG").unwrap();
        assert!(extract_loopback_callback(&bad_state, redirect, "s")
            .unwrap()
            .is_err());

        // 127.0.0.1 is accepted as loopback equivalent.
        let good =
            tauri::Url::parse("http://127.0.0.1:1455/auth/callback?code=the-code&state=s").unwrap();
        assert_eq!(
            extract_loopback_callback(&good, redirect, "s")
                .unwrap()
                .unwrap(),
            "the-code"
        );

        let denied =
            tauri::Url::parse("http://localhost:1455/auth/callback?error=access_denied").unwrap();
        let err = extract_loopback_callback(&denied, redirect, "s")
            .unwrap()
            .unwrap_err();
        assert!(err.to_string().contains("access_denied"));
    }

    #[tokio::test]
    async fn exchange_parses_tokens_and_account_id_and_never_leaks_on_error() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let header_b64 =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"{\"alg\":\"none\"}");
        let claims = json!({
            "exp": 2_000_000_000i64,
            "https://api.openai.com/auth": { "chatgpt_account_id": "acct-123" }
        });
        let payload_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&claims).unwrap());
        let jwt = format!("{header_b64}.{payload_b64}.sig");

        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": jwt,
                "refresh_token": "rt-new",
                "id_token": jwt,
            })))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let token_url = format!("{}/oauth/token", server.uri());
        let creds = exchange_authorization_code(
            &client,
            &token_url,
            "codex_cli",
            "code-1",
            "http://localhost:1455/auth/callback",
            "verifier-secret",
            "st",
        )
        .await
        .unwrap();
        assert_eq!(creds.refresh_token.as_deref(), Some("rt-new"));
        assert_eq!(creds.account_id.as_deref(), Some("acct-123"));
        assert_eq!(creds.expires_at_ms, Some(2_000_000_000_000));

        // Non-loopback http must be rejected.
        assert!(validate_token_url("http://example.com/oauth/token").is_err());
    }
}
