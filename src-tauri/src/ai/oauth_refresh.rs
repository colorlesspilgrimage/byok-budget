//! Automatic OAuth subscription token refresh (Claude Code and Codex CLI public clients).
//!
//! Security invariants:
//! - Refresh tokens are single-use and rotate on refresh, so refreshes are serialized behind an
//!   in-process async mutex with a double-check of stored tokens/expiry after acquiring the lock.
//! - Refreshed tokens are written to byok-budget's own secret store — we never modify
//!   `~/.claude/.credentials.json` or `~/.codex/auth.json` owned by the official CLIs.
//! - New refresh token is persisted BEFORE the new access token (if access write fails, retrying
//!   with the new refresh token recovers cleanly instead of replaying a spent one).
//! - Readiness lockout is preserved:
//!     * Internal refreshes rotate `app_settings.ai_activation.credential_sha256` ONLY when the
//!       previous access token matched the activated fingerprint (external key edits still lock out).
//!     * Terminal failures (`invalid_grant`, revoked/reused/expired RT, HTTP 401) set
//!       `ai_providers.oauth_refresh_error`, making readiness `false` until re-import + verify.
//!     * Transient failures (network, 429, 5xx, 403 WAF) never set `oauth_refresh_error` and never
//!       discard a still-valid token.

use std::sync::Arc;

use base64::Engine;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::ledger::now_iso;
use crate::secrets::{SecretError, SecretStore};

use super::activation::{
    credential_sha256, read_activation_record, write_activation_record, ActivationRecord,
};
use super::store::{get_provider_row, AiProviderRow};
use super::{api_key_secret_name, oauth_refresh_token_secret_name, AiError};

pub const CLAUDE_TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
pub const CLAUDE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const CLAUDE_REFRESH_UA: &str = "anthropic-sdk-typescript/0.128.0 userOAuthProvider";

pub const CODEX_TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
pub const CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

const REFRESH_SKEW_SECS: i64 = 300;
const MAX_TOKEN_BODY_BYTES: usize = 64 * 1024;

static REFRESH_MUTEX: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshedTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: DateTime<Utc>,
    pub id_token: Option<String>,
}

#[derive(Debug)]
pub enum RefreshFailure {
    Terminal(String),
    Transient(String),
}

/// Decode a JWT payload without verifying its signature (local display/routing claims only).
pub fn jwt_payload_json(token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let bytes = decode_b64url(payload)?;
    serde_json::from_slice(&bytes).ok()
}

/// Decode the `exp` claim (seconds) of a JWT payload into epoch milliseconds without verifying signature.
pub fn jwt_exp_ms(token: &str) -> Option<i64> {
    let v = jwt_payload_json(token)?;
    let exp = v.get("exp")?.as_i64()?;
    Some(exp.saturating_mul(1000))
}

/// Extract `chatgpt_account_id` from OpenAI auth JWT claims.
pub fn chatgpt_account_id_from_jwt(token: &str) -> Option<String> {
    let v = jwt_payload_json(token)?;
    let non_empty = |s: &str| {
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_string())
    };
    v.get("https://api.openai.com/auth")
        .and_then(|a| a.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .and_then(non_empty)
        .or_else(|| {
            v.get("chatgpt_account_id")
                .and_then(Value::as_str)
                .and_then(non_empty)
        })
        .or_else(|| {
            v.get("organizations")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|o| o.get("id"))
                .and_then(Value::as_str)
                .and_then(non_empty)
        })
}

fn decode_b64url(s: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .or_else(|_| {
            let mut padded = s.to_string();
            while padded.len() % 4 != 0 {
                padded.push('=');
            }
            base64::engine::general_purpose::URL_SAFE.decode(padded)
        })
        .ok()
}

pub fn token_url_for_source(source: &str) -> &'static str {
    match source {
        "codex_cli" => CODEX_TOKEN_URL,
        _ => CLAUDE_TOKEN_URL,
    }
}

fn effective_source(row: &AiProviderRow) -> String {
    if let Some(s) = row.oauth_source.as_deref().filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    if row.kind == "openai" {
        "codex_cli".to_string()
    } else {
        "claude_code".to_string()
    }
}

fn default_refresh_client() -> Result<reqwest::Client, AiError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .no_proxy()
        .build()
        .map_err(|e| AiError::Config(format!("failed to build OAuth refresh HTTP client: {e}")))
}

fn validate_refresh_url(url: &str) -> Result<(), RefreshFailure> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost") {
        return Ok(());
    }
    Err(RefreshFailure::Terminal(
        "refusing non-HTTPS OAuth token endpoint".into(),
    ))
}

/// Extract only allowlisted, non-secret error fields from an OAuth error response body.
fn sanitized_error_detail(bytes: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let mut code: Option<String> = None;
    if let Some(s) = v.get("error").and_then(|e| e.as_str()) {
        code = Some(s.to_string());
    } else if let Some(obj) = v.get("error").and_then(|e| e.as_object()) {
        code = obj
            .get("code")
            .or_else(|| obj.get("type"))
            .and_then(|x| x.as_str())
            .map(str::to_string);
    }
    if code.is_none() {
        code = v
            .get("code")
            .and_then(|c| c.as_str().map(str::to_string))
            .or_else(|| v.get("type").and_then(|c| c.as_str()).map(str::to_string));
    }
    let desc = v
        .get("error_description")
        .and_then(|d| d.as_str())
        .map(|d| d.chars().take(120).collect::<String>());
    match (code, desc) {
        (Some(c), Some(d)) if !c.is_empty() => Some(format!("{c}: {d}")),
        (Some(c), _) if !c.is_empty() => Some(c),
        (_, Some(d)) if !d.is_empty() => Some(d),
        _ => None,
    }
}

fn is_terminal_code(code_lower: &str) -> bool {
    matches!(
        code_lower,
        "invalid_grant"
            | "invalid_token"
            | "invalid_client"
            | "unauthorized_client"
            | "refresh_token_reused"
            | "refresh_token_expired"
            | "refresh_token_invalidated"
            | "exhausted"
            | "revoked"
            | "expired"
    )
}

fn classify_error_response(status: u16, body: &[u8]) -> RefreshFailure {
    let detail = sanitized_error_detail(body);
    let code_lower = detail
        .as_deref()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    // Also inspect `code`/`error.code` directly in case description came first.
    let direct_code = serde_json::from_slice::<Value>(body).ok().and_then(|v| {
        let top = v.get("code").and_then(|c| c.as_str());
        let err_code = v
            .get("error")
            .and_then(|e| e.get("code").or_else(|| e.get("type")))
            .and_then(|c| c.as_str());
        let err_str = v.get("error").and_then(|e| e.as_str());
        top.or(err_code).or(err_str).map(|s| s.to_ascii_lowercase())
    });
    let terminal_code =
        direct_code.as_deref().is_some_and(is_terminal_code) || is_terminal_code(&code_lower);

    if status == 401 || (status == 400 && terminal_code) || terminal_code {
        let msg = detail.unwrap_or_else(|| format!("HTTP {status}"));
        return RefreshFailure::Terminal(msg);
    }
    // 429 rate limit, 5xx server errors, 403 WAF challenges, and other 4xx are treated as transient
    // so a network/WAF hiccup never discards a still-valid token or locks the workspace.
    let label = detail.unwrap_or_else(|| format!("HTTP {status}"));
    RefreshFailure::Transient(format!("HTTP {status}: {label}"))
}

/// Perform a raw OAuth refresh_token grant against a Claude Code or Codex token endpoint.
pub async fn request_token_refresh(
    client: &reqwest::Client,
    token_url: &str,
    source: &str,
    refresh_token: &str,
) -> Result<RefreshedTokens, RefreshFailure> {
    validate_refresh_url(token_url)?;
    let body = match source {
        "codex_cli" => json!({
            "client_id": CODEX_CLIENT_ID,
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
        }),
        _ => json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
            "client_id": CLAUDE_CLIENT_ID,
        }),
    };

    let mut req = client
        .post(token_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .json(&body);
    if source != "codex_cli" {
        req = req
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", CLAUDE_REFRESH_UA);
    }

    let resp = req.send().await.map_err(|e| {
        if e.is_timeout() || e.is_connect() || e.is_request() {
            RefreshFailure::Transient(format!(
                "token endpoint unreachable: {}",
                redact_reqwest_err(&e)
            ))
        } else {
            RefreshFailure::Transient("token endpoint request failed".into())
        }
    })?;

    let status = resp.status().as_u16();
    let mut buf: Vec<u8> = Vec::new();
    let mut stream = resp;
    loop {
        match stream.chunk().await {
            Ok(Some(chunk)) => {
                if buf.len().saturating_add(chunk.len()) > MAX_TOKEN_BODY_BYTES {
                    return Err(RefreshFailure::Transient(
                        "token endpoint response too large".into(),
                    ));
                }
                buf.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => {
                return Err(RefreshFailure::Transient(
                    "error reading token endpoint response body".into(),
                ))
            }
        }
    }

    if !(200..300).contains(&status) {
        return Err(classify_error_response(status, &buf));
    }

    let v: Value = serde_json::from_slice(&buf).map_err(|_| {
        RefreshFailure::Transient("token endpoint returned non-JSON response".into())
    })?;
    let access_token = v
        .get("access_token")
        .and_then(|t| t.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            RefreshFailure::Transient("token refresh response missing access_token".into())
        })?
        .to_string();
    let new_refresh = v
        .get("refresh_token")
        .and_then(|t| t.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(refresh_token)
        .to_string();
    let expires_in = v
        .get("expires_in")
        .and_then(|e| e.as_i64())
        .unwrap_or(3600)
        .max(60);
    let expires_at = Utc::now() + Duration::seconds(expires_in);

    let id_token = v
        .get("id_token")
        .and_then(|t| t.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);

    Ok(RefreshedTokens {
        access_token,
        refresh_token: new_refresh,
        expires_at,
        id_token,
    })
}

fn redact_reqwest_err(e: &reqwest::Error) -> String {
    // reqwest Display may include the URL; token URLs have no query secrets, and reqwest does not
    // put bodies into Display, so Display is safe — strip any query just in case.
    e.to_string()
        .split('?')
        .next()
        .unwrap_or("request error")
        .to_string()
}

fn parse_exp_iso(s: Option<&str>) -> Option<DateTime<Utc>> {
    s.and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn is_expiring_soon(expires_iso: Option<&str>, window_secs: i64) -> bool {
    match parse_exp_iso(expires_iso) {
        Some(exp) => exp <= Utc::now() + Duration::seconds(window_secs),
        None => false,
    }
}

/// Ensure a linked OAuth provider's access token is fresh; returns `Some(new_token)` if refreshed.
pub async fn ensure_fresh_oauth_token(
    pool: &SqlitePool,
    secrets: &dyn SecretStore,
    row: &AiProviderRow,
    force: bool,
) -> Result<Option<String>, AiError> {
    ensure_fresh_oauth_token_with_overrides(pool, secrets, row, force, None, None).await
}

pub async fn ensure_fresh_oauth_token_with_overrides(
    pool: &SqlitePool,
    secrets: &dyn SecretStore,
    row: &AiProviderRow,
    force: bool,
    token_url_override: Option<&str>,
    client_override: Option<&reqwest::Client>,
) -> Result<Option<String>, AiError> {
    if row.auth_mode != "oauth" {
        return Ok(None);
    }
    if row.oauth_refresh_error.is_some() {
        return Err(AiError::Auth(
            "AI subscription session is expired or was revoked — re-import your subscription login or paste a fresh token".into(),
        ));
    }

    let refresh_key = oauth_refresh_token_secret_name(&row.id);
    let has_refresh_token = match secrets.get_secret(&refresh_key) {
        Ok(v) => v.is_some_and(|s| !s.trim().is_empty()),
        Err(SecretError::Locked) => return Ok(None), // vault locked: never auto-lock or clear flags
        Err(e) => return Err(AiError::Secret(e)),
    };
    if !has_refresh_token {
        return Ok(None);
    }
    if !force && !is_expiring_soon(row.oauth_expires_at.as_deref(), REFRESH_SKEW_SECS) {
        return Ok(None);
    }

    // Serialize all refreshes process-wide and double-check state after acquiring the lock so two
    // callers never spend the same single-use refresh token.
    let _guard = REFRESH_MUTEX.lock().await;

    let Some(fresh_row) = get_provider_row(pool, &row.id).await? else {
        return Ok(None);
    };
    if fresh_row.oauth_refresh_error.is_some() {
        return Err(AiError::Auth(
            "AI subscription session is expired or was revoked — re-import your subscription login or paste a fresh token".into(),
        ));
    }
    let Some(rt) = secrets
        .get_secret(&refresh_key)?
        .filter(|s| !s.trim().is_empty())
    else {
        return Ok(None);
    };
    let current_access = secrets
        .get_secret(&api_key_secret_name(&row.id))?
        .filter(|s| !s.trim().is_empty());

    // Another task refreshed while we waited: adopt its result instead of spending a rotation again.
    if !force && !is_expiring_soon(fresh_row.oauth_expires_at.as_deref(), REFRESH_SKEW_SECS) {
        return Ok(None);
    }

    let default_client;
    let client = match client_override {
        Some(c) => c,
        None => {
            default_client = default_refresh_client()?;
            &default_client
        }
    };
    let source = effective_source(&fresh_row);
    let token_url = token_url_override
        .map(str::to_string)
        .unwrap_or_else(|| token_url_for_source(&source).to_string());

    match request_token_refresh(client, &token_url, &source, &rt).await {
        Ok(new_tokens) => {
            // Guard against a user manually replacing the key via UI while the HTTP POST was in flight:
            // inside the mutex no other refresh ran, so a changed access secret came from user action.
            let live_now = secrets
                .get_secret(&api_key_secret_name(&row.id))?
                .filter(|s| !s.trim().is_empty());
            if live_now != current_access {
                return Ok(None);
            }

            // 1. Persist new refresh token FIRST (old RT is already spent server-side).
            secrets.set_secret(&refresh_key, &new_tokens.refresh_token)?;
            // 2. Persist new access token.
            secrets.set_secret(&api_key_secret_name(&row.id), &new_tokens.access_token)?;

            let exp_iso = new_tokens
                .expires_at
                .to_rfc3339_opts(SecondsFormat::Secs, true);
            let last4 = compute_last4(&new_tokens.access_token);
            let refreshed_account_id = new_tokens
                .id_token
                .as_deref()
                .and_then(chatgpt_account_id_from_jwt)
                .or_else(|| chatgpt_account_id_from_jwt(&new_tokens.access_token));
            sqlx::query(
                "UPDATE ai_providers SET oauth_expires_at = ?1, oauth_refresh_error = NULL, key_last4 = ?2, oauth_account_id = COALESCE(?3, oauth_account_id), updated_at = ?4 WHERE id = ?5",
            )
            .bind(&exp_iso)
            .bind(&last4)
            .bind(&refreshed_account_id)
            .bind(now_iso())
            .bind(&row.id)
            .execute(pool)
            .await?;

            // 3. Sync activation fingerprint ONLY when the replaced token was the activated one.
            let prev_sha = current_access.as_deref().map(credential_sha256);
            let new_sha = credential_sha256(&new_tokens.access_token);
            if let Some(rec) = read_activation_record(pool).await? {
                if rec.provider_id == row.id
                    && prev_sha
                        .as_deref()
                        .is_some_and(|prev| rec.credential_sha256 == prev)
                {
                    write_activation_record(
                        pool,
                        &ActivationRecord {
                            credential_sha256: new_sha,
                            ..rec
                        },
                    )
                    .await?;
                }
            }

            Ok(Some(new_tokens.access_token))
        }
        Err(RefreshFailure::Terminal(detail)) => {
            sqlx::query(
                "UPDATE ai_providers SET oauth_refresh_error = ?1, updated_at = ?2 WHERE id = ?3",
            )
            .bind(&detail)
            .bind(now_iso())
            .bind(&row.id)
            .execute(pool)
            .await?;
            Err(AiError::Auth(format!(
                "AI subscription session expired or was revoked ({detail}) — re-import your Claude Code/Codex login or paste a fresh token"
            )))
        }
        Err(RefreshFailure::Transient(detail)) => {
            // Never lock out or discard tokens on transient failures.
            tracing::warn!(
                provider_id = %row.id,
                "OAuth token auto-refresh transient failure: {detail}"
            );
            Ok(None)
        }
    }
}

fn compute_last4(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

/// One pass over all OAuth providers with refresh tokens to proactively refresh expiring tokens.
pub async fn refresh_expiring_oauth_tokens_once(pool: &SqlitePool, secrets: &dyn SecretStore) {
    let rows = match sqlx::query(
        "SELECT id FROM ai_providers WHERE auth_mode = 'oauth' AND oauth_expires_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    {
        Ok(r) => r,
        Err(_) => return,
    };
    use sqlx::Row;
    for r in rows {
        let id: String = r.get("id");
        let Ok(Some(row)) = get_provider_row(pool, &id).await else {
            continue;
        };
        // Silent on both transient failures and locked vault; terminal failures set
        // oauth_refresh_error which compute_ai_readiness surfaces on next check.
        let _ = ensure_fresh_oauth_token(pool, secrets, &row, false).await;
    }
}

pub fn spawn_oauth_refresh_watcher(
    db: crate::db::Db,
    secrets: Arc<dyn SecretStore>,
    startup_delay_ms: u64,
    tick_interval_ms: u64,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        if startup_delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(startup_delay_ms)).await;
        }
        loop {
            refresh_expiring_oauth_tokens_once(db.pool(), secrets.as_ref()).await;
            if tick_interval_ms == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(tick_interval_ms)).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jwt_exp_decodes_base64url_exp_claim() {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(r#"{"exp":1900000000,"sub":"u1"}"#);
        let tok = format!("eyJhbGciOiJIUzI1NiJ9.{payload}.sig");
        assert_eq!(jwt_exp_ms(&tok), Some(1_900_000_000_000));
        assert_eq!(jwt_exp_ms("not-a-jwt"), None);
        assert_eq!(jwt_exp_ms("eyJhbGciOi..."), None);
    }

    #[test]
    fn terminal_and_transient_error_classification() {
        assert!(matches!(
            classify_error_response(400, br#"{"error":"invalid_grant"}"#),
            RefreshFailure::Terminal(_)
        ));
        assert!(matches!(
            classify_error_response(400, br#"{"error":{"type":"refresh_token_reused"}}"#),
            RefreshFailure::Terminal(_)
        ));
        assert!(matches!(
            classify_error_response(401, b"unauthorized"),
            RefreshFailure::Terminal(_)
        ));
        assert!(matches!(
            classify_error_response(429, br#"{"error":{"type":"rate_limit_error"}}"#),
            RefreshFailure::Transient(_)
        ));
        assert!(matches!(
            classify_error_response(500, b"upstream down"),
            RefreshFailure::Transient(_)
        ));
        assert!(matches!(
            classify_error_response(403, b"cloudflare challenge"),
            RefreshFailure::Transient(_)
        ));
    }

    #[test]
    fn error_redaction_never_leaks_token_values_from_raw_body() {
        let detail = sanitized_error_detail(
            br#"{"error":"invalid_grant","access_token":"sk-secret-should-not-leak","token":"tok"}"#,
        )
        .unwrap();
        assert!(detail.contains("invalid_grant"));
        assert!(!detail.contains("sk-secret-should-not-leak"));
    }
}
