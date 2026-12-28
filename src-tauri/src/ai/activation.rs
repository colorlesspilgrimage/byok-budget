//! Core AI activation and readiness state.
//!
//! AI is a required, non-toggleable part of byok-budget. A workspace becomes ready when an AI provider
//! is configured with a non-empty credential (API key or subscription OAuth token), a default model,
//! and a successful verification probe recorded against the SHA-256 fingerprint of that credential.
//! Rotating or clearing the credential, deleting the provider, or locking the fallback vault makes
//! readiness false again.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use crate::secrets::{SecretError, SecretStore};

use super::store::{get_provider_row, list_provider_rows, load_settings, AiProviderRow};
use super::{api_key_secret_name, AiError};

pub const AI_ACTIVATION_SETTING_KEY: &str = "ai_activation";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActivationRecord {
    pub provider_id: String,
    pub model: String,
    pub credential_sha256: String,
    pub verified_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiReadiness {
    pub ready: bool,
    pub has_credential: bool,
    pub activated: bool,
    pub vault_locked: bool,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
    pub provider_kind: Option<String>,
    pub auth_mode: String,
    pub model: Option<String>,
    pub key_last4: Option<String>,
    pub last_verified_at: Option<String>,
    pub reason: String,
}

pub fn credential_sha256(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn default_probe_model_for_kind(kind: &str) -> &'static str {
    match kind {
        "openai" => "gpt-4o-mini",
        "anthropic" => "claude-3-5-haiku-latest",
        _ => "llama3.1",
    }
}

pub fn provider_default_model(row: &AiProviderRow) -> String {
    let is_codex_oauth = crate::ai::codex_responses::is_codex_oauth(&row.kind, &row.auth_mode);
    row.capabilities_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| {
            v.get("probeModel")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter(|s| !is_codex_oauth || *s != "gpt-4o-mini")
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            if is_codex_oauth {
                crate::ai::codex_responses::CODEX_DEFAULT_MODEL.to_string()
            } else {
                default_probe_model_for_kind(&row.kind).to_string()
            }
        })
}

pub async fn read_activation_record(
    pool: &SqlitePool,
) -> Result<Option<ActivationRecord>, sqlx::Error> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT value_json FROM app_settings WHERE key = ?1")
            .bind(AI_ACTIVATION_SETTING_KEY)
            .fetch_optional(pool)
            .await?;
    Ok(raw.and_then(|s| serde_json::from_str::<ActivationRecord>(&s).ok()))
}

pub async fn write_activation_record(
    pool: &SqlitePool,
    record: &ActivationRecord,
) -> Result<(), sqlx::Error> {
    let json = serde_json::to_string(record).unwrap_or_else(|_| "{}".to_string());
    sqlx::query(
        "INSERT INTO app_settings (key, value_json) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
    )
    .bind(AI_ACTIVATION_SETTING_KEY)
    .bind(json)
    .execute(pool)
    .await?;
    Ok(())
}

async fn pick_candidate_provider(
    pool: &SqlitePool,
    record: Option<&ActivationRecord>,
) -> Result<Option<AiProviderRow>, sqlx::Error> {
    if let Some(rec) = record {
        if let Some(row) = get_provider_row(pool, &rec.provider_id).await? {
            return Ok(Some(row));
        }
    }
    let settings = load_settings(pool).await?;
    if let Some(pid) = &settings.default_provider_id {
        if let Some(row) = get_provider_row(pool, pid).await? {
            return Ok(Some(row));
        }
    }
    Ok(list_provider_rows(pool).await?.into_iter().next())
}

pub async fn compute_ai_readiness(
    pool: &SqlitePool,
    secrets: &dyn SecretStore,
) -> Result<AiReadiness, AiError> {
    let record = read_activation_record(pool).await?;
    let Some(row) = pick_candidate_provider(pool, record.as_ref()).await? else {
        return Ok(AiReadiness {
            ready: false,
            has_credential: false,
            activated: false,
            vault_locked: false,
            provider_id: None,
            provider_name: None,
            provider_kind: None,
            auth_mode: "api_key".into(),
            model: None,
            key_last4: None,
            last_verified_at: None,
            reason: "An API key or subscription token is required to use byok-budget.".into(),
        });
    };

    let model = load_settings(pool)
        .await?
        .default_model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| provider_default_model(&row));

    let secret_res = secrets.get_secret(&api_key_secret_name(&row.id));
    match secret_res {
        Err(SecretError::Locked) => {
            return Ok(AiReadiness {
                ready: false,
                has_credential: false,
                activated: false,
                vault_locked: true,
                provider_id: Some(row.id),
                provider_name: Some(row.name),
                provider_kind: Some(row.kind),
                auth_mode: row.auth_mode,
                model: Some(model),
                key_last4: row.key_last4,
                last_verified_at: record.map(|r| r.verified_at),
                reason: "Unlock your encrypted secret vault to access the saved AI credential."
                    .into(),
            });
        }
        Err(e) => {
            return Ok(AiReadiness {
                ready: false,
                has_credential: false,
                activated: false,
                vault_locked: false,
                provider_id: Some(row.id),
                provider_name: Some(row.name),
                provider_kind: Some(row.kind),
                auth_mode: row.auth_mode,
                model: Some(model),
                key_last4: row.key_last4,
                last_verified_at: record.map(|r| r.verified_at),
                reason: format!("Could not read the stored AI credential: {e}"),
            });
        }
        Ok(_) => {}
    }

    let secret = match secret_res {
        Ok(s) => s.filter(|k| !k.trim().is_empty()),
        Err(_) => None,
    };
    let Some(secret_val) = secret else {
        return Ok(AiReadiness {
            ready: false,
            has_credential: false,
            activated: false,
            vault_locked: false,
            provider_id: Some(row.id),
            provider_name: Some(row.name),
            provider_kind: Some(row.kind),
            auth_mode: row.auth_mode,
            model: Some(model),
            key_last4: row.key_last4,
            last_verified_at: record.map(|r| r.verified_at),
            reason: "Add an API key or subscription token to activate AI and open your workspace."
                .into(),
        });
    };

    if row.oauth_refresh_error.is_some() {
        return Ok(AiReadiness {
            ready: false,
            has_credential: true,
            activated: false,
            vault_locked: false,
            provider_id: Some(row.id.clone()),
            provider_name: Some(row.name.clone()),
            provider_kind: Some(row.kind.clone()),
            auth_mode: row.auth_mode.clone(),
            model: Some(model),
            key_last4: row.key_last4.clone(),
            last_verified_at: record.map(|r| r.verified_at),
            reason: "Your AI subscription session expired or was revoked and auto-refresh failed. Re-import your Claude Code or Codex login, or paste a fresh token and verify to unlock.".to_string(),
        });
    }

    let sha = credential_sha256(&secret_val);
    let matched = record
        .as_ref()
        .filter(|r| r.provider_id == row.id && r.credential_sha256 == sha);
    let activated = matched.is_some();
    let reason = if activated {
        "AI is connected and verified.".to_string()
    } else if record.as_ref().is_some_and(|r| r.provider_id == row.id) {
        "The saved AI credential changed since it was last verified. Re-verify to continue."
            .to_string()
    } else {
        "Verify and activate your AI provider credential to open your workspace.".to_string()
    };

    Ok(AiReadiness {
        ready: activated,
        has_credential: true,
        activated,
        vault_locked: false,
        provider_id: Some(row.id.clone()),
        provider_name: Some(row.name),
        provider_kind: Some(row.kind),
        auth_mode: row.auth_mode,
        model: Some(model),
        key_last4: row.key_last4,
        last_verified_at: record.map(|r| r.verified_at),
        reason,
    })
}

/// OAuth credentials extracted from a local CLI login file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliSubscriptionCredentials {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at_ms: Option<i64>,
    pub account_id: Option<String>,
}

/// Extract OAuth access + refresh tokens from a local CLI credentials JSON document.
///
/// `expires_at_ms` is epoch milliseconds. An expired access token is allowed when a
/// refresh token is present, because import refreshes it immediately.
pub fn parse_cli_subscription_credentials(
    source: &str,
    raw_json: &str,
) -> Result<CliSubscriptionCredentials, AiError> {
    let v: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| AiError::Config(format!("credential file is not valid JSON: {e}")))?;
    match source {
        "claude_code" => {
            let o = v.get("claudeAiOauth").ok_or_else(|| {
                AiError::Config("no claudeAiOauth entry found in Claude Code credentials".into())
            })?;
            let access_token = o
                .get("accessToken")
                .and_then(|t| t.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AiError::Config(
                        "no accessToken found in Claude Code credentials — sign in to Claude Code first"
                            .into(),
                    )
                })?
                .to_string();
            let refresh_token = o
                .get("refreshToken")
                .and_then(|t| t.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let expires_at_ms = o.get("expiresAt").and_then(|e| e.as_i64());
            Ok(CliSubscriptionCredentials {
                access_token,
                refresh_token,
                expires_at_ms,
                account_id: None,
            })
        }
        "codex_cli" => {
            let o = v.get("tokens").ok_or_else(|| {
                AiError::Config(
                    "no tokens entry found in Codex credentials — run `codex login`".into(),
                )
            })?;
            let access_token = o
                .get("access_token")
                .and_then(|t| t.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AiError::Config(
                        "no access_token found in Codex credentials — run `codex login`".into(),
                    )
                })?
                .to_string();
            let refresh_token = o
                .get("refresh_token")
                .and_then(|t| t.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let id_token = o
                .get("id_token")
                .and_then(|t| t.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let expires_at_ms = super::oauth_refresh::jwt_exp_ms(&access_token)
                .or_else(|| id_token.and_then(super::oauth_refresh::jwt_exp_ms));
            let account_id = o
                .get("account_id")
                .and_then(|s| s.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| id_token.and_then(super::oauth_refresh::chatgpt_account_id_from_jwt))
                .or_else(|| super::oauth_refresh::chatgpt_account_id_from_jwt(&access_token));
            Ok(CliSubscriptionCredentials {
                access_token,
                refresh_token,
                expires_at_ms,
                account_id,
            })
        }
        other => Err(AiError::Config(format!(
            "unsupported subscription source '{other}' (expected claude_code or codex_cli)"
        ))),
    }
}

/// Decode stdout of `/usr/bin/security find-generic-password -w` (plain UTF-8 or `0x...` hex).
/// Never logs the value.
pub fn decode_macos_security_password_output(stdout: &str) -> Result<String, AiError> {
    let trimmed = stdout.trim();
    if let Some(hex) = trimmed.strip_prefix("0x") {
        if hex.len() % 2 == 0 && !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut bytes = Vec::with_capacity(hex.len() / 2);
            let hb = hex.as_bytes();
            for pair in hb.chunks_exact(2) {
                let hi = (pair[0] as char).to_digit(16).unwrap() as u8;
                let lo = (pair[1] as char).to_digit(16).unwrap() as u8;
                bytes.push((hi << 4) | lo);
            }
            if let Ok(s) = String::from_utf8(bytes) {
                return Ok(s);
            }
        }
    }
    Ok(trimmed.to_string())
}

pub fn parse_claude_keychain_credentials(
    stdout: &str,
) -> Result<CliSubscriptionCredentials, AiError> {
    let decoded = decode_macos_security_password_output(stdout)?;
    parse_cli_subscription_credentials("claude_code", &decoded)
}

/// Read Claude Code credentials from the macOS Keychain service `Claude Code-credentials`.
/// Executed on macOS only (gated at runtime so Linux CI still type-checks it); `security` may show a one-time user Keychain consent prompt.
fn read_claude_keychain_raw() -> Result<String, String> {
    use std::process::Stdio;
    let out = std::process::Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            "Claude Code-credentials",
            "-w",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run /usr/bin/security: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Claude Code credentials not found in macOS Keychain (security exit {})",
            out.status.code().unwrap_or(-1)
        ));
    }
    String::from_utf8(out.stdout)
        .map_err(|_| "Claude Code Keychain item was not valid UTF-8".to_string())
}

pub fn read_local_subscription_credentials(
    source: &str,
) -> Result<CliSubscriptionCredentials, AiError> {
    let home = std::env::home_dir()
        .ok_or_else(|| AiError::Config("could not locate home directory".into()))?;

    // Respect official CLI config-dir overrides when set.
    if source == "claude_code" {
        if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
            let path = std::path::PathBuf::from(dir).join(".credentials.json");
            let raw = std::fs::read_to_string(&path).map_err(|e| {
                AiError::Config(format!(
                    "could not read Claude Code credentials at {}: {e}",
                    path.display()
                ))
            })?;
            return parse_cli_subscription_credentials(source, &raw);
        }

        if cfg!(target_os = "macos") {
            match read_claude_keychain_raw() {
                Ok(raw) => return parse_claude_keychain_credentials(&raw),
                Err(kc_err) => {
                    let fallback = home.join(".claude").join(".credentials.json");
                    if fallback.exists() {
                        let raw = std::fs::read_to_string(&fallback).map_err(|e| {
                            AiError::Config(format!(
                                "could not read Claude Code credentials at {}: {e} ({kc_err})",
                                fallback.display()
                            ))
                        })?;
                        return parse_cli_subscription_credentials(source, &raw);
                    }
                    return Err(AiError::Config(format!(
                        "{kc_err}. Open Claude Code on this Mac and sign in, or use browser sign-in."
                    )));
                }
            }
        }
    }

    if source == "codex_cli" {
        if let Some(dir) = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
            let path = std::path::PathBuf::from(dir).join("auth.json");
            let raw = std::fs::read_to_string(&path).map_err(|e| {
                AiError::Config(format!(
                    "could not read Codex credentials at {}: {e}",
                    path.display()
                ))
            })?;
            return parse_cli_subscription_credentials(source, &raw);
        }
    }

    read_subscription_credentials_from_dir(source, &home)
}

pub fn read_subscription_credentials_from_dir(
    source: &str,
    home: &std::path::Path,
) -> Result<CliSubscriptionCredentials, AiError> {
    let path = match source {
        "claude_code" => home.join(".claude").join(".credentials.json"),
        "codex_cli" => home.join(".codex").join("auth.json"),
        other => {
            return Err(AiError::Config(format!(
                "unsupported subscription source '{other}'"
            )))
        }
    };
    let raw = std::fs::read_to_string(&path).map_err(|e| {
        AiError::Config(format!(
            "could not read {} credentials at {}: {e}",
            source,
            path.display()
        ))
    })?;
    parse_cli_subscription_credentials(source, &raw)
}

/// Legacy access-token-only parser retained for callers/tests that only need the token string.
pub fn parse_cli_subscription_token(source: &str, raw_json: &str) -> Result<String, AiError> {
    let creds = parse_cli_subscription_credentials(source, raw_json)?;
    if let Some(exp_ms) = creds.expires_at_ms {
        if exp_ms <= chrono::Utc::now().timestamp_millis() && creds.refresh_token.is_none() {
            return Err(AiError::Auth(
                "Subscription access token is expired and has no refresh token — open your CLI once to sign in again, then retry".into(),
            ));
        }
    }
    Ok(creds.access_token)
}

pub fn read_local_subscription_token(source: &str) -> Result<String, AiError> {
    let creds = read_local_subscription_credentials(source)?;
    if let Some(exp_ms) = creds.expires_at_ms {
        if exp_ms <= chrono::Utc::now().timestamp_millis() && creds.refresh_token.is_none() {
            return Err(AiError::Auth(
                "Subscription access token is expired and has no refresh token — open your CLI once to refresh it, then retry".into(),
            ));
        }
    }
    Ok(creds.access_token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_security_keychain_output_decodes_plain_and_hex_without_leaking() {
        let json = claude_json_fixture();
        let plain = parse_claude_keychain_credentials(&format!("{json}\n")).unwrap();
        assert_eq!(plain.access_token, "sk-ant-oat01-kc-test");
        assert_eq!(
            plain.refresh_token.as_deref(),
            Some("sk-ant-ort01-kc-refresh")
        );

        let hex = format!(
            "0x{}",
            json.as_bytes()
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<String>()
        );
        let from_hex = parse_claude_keychain_credentials(&hex).unwrap();
        assert_eq!(from_hex, plain);
    }

    fn claude_json_fixture() -> String {
        r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-kc-test","refreshToken":"sk-ant-ort01-kc-refresh","expiresAt":1999999999999}}"#.to_string()
    }

    #[test]
    fn credential_fingerprint_is_stable_and_distinct() {
        assert_eq!(
            credential_sha256("sk-test-123"),
            credential_sha256("sk-test-123")
        );
        assert_ne!(
            credential_sha256("sk-test-123"),
            credential_sha256("sk-test-124")
        );
        assert_eq!(credential_sha256("abc").len(), 64);
    }

    #[test]
    fn parses_claude_code_subscription_token_and_rejects_expired() {
        let future = chrono::Utc::now().timestamp_millis() + 3_600_000;
        let raw = format!(
            r#"{{"claudeAiOauth":{{"accessToken":"sk-ant-oat01-abc","refreshToken":"rt","expiresAt":{future}}}}}"#
        );
        assert_eq!(
            parse_cli_subscription_token("claude_code", &raw).unwrap(),
            "sk-ant-oat01-abc"
        );

        let expired = format!(
            r#"{{"claudeAiOauth":{{"accessToken":"old","expiresAt":{}}}}}"#,
            chrono::Utc::now().timestamp_millis() - 1000
        );
        assert!(parse_cli_subscription_token("claude_code", &expired).is_err());
        assert!(parse_cli_subscription_token("claude_code", "{}").is_err());
        assert!(parse_cli_subscription_token("unknown", "{}").is_err());
    }

    #[test]
    fn parses_codex_cli_subscription_token() {
        let raw =
            r#"{"tokens":{"id_token":"id","access_token":"eyJhbGciOi...","refresh_token":"r"}}"#;
        assert_eq!(
            parse_cli_subscription_token("codex_cli", raw).unwrap(),
            "eyJhbGciOi..."
        );
    }
}
