//! Opt-in live SimpleFIN Bridge smoke test (credentials-gated).
//!
//! Run explicitly with real SimpleFIN Bridge credentials:
//!   SIMPLEFIN_ACCESS_URL="https://user:pass@bridge.example/simplefin" \
//!     cargo test --manifest-path src-tauri/Cargo.toml --test connectors_suite simplefin_live \
//!     -- --ignored --nocapture
//!
//! Or, for the single-use claim flow (NOTE: this consumes the setup token):
//!   SIMPLEFIN_SETUP_TOKEN="<base64 claim url>" \
//!     cargo test --manifest-path src-tauri/Cargo.toml --test connectors_suite simplefin_live \
//!     -- --ignored --nocapture
//!
//! When credentials are absent (CI / default dev machines), each ignored test returns
//! Ok(()) immediately with a SKIP message — missing credentials NEVER fail a test.
//! The Access URL, setup token, and claim URL are never printed or logged.

use byok_budget_lib::connectors::http::sanitize_display_message;
use byok_budget_lib::simplefin::service::suggest_account_type;
use byok_budget_lib::simplefin::types::AccountSet;
use byok_budget_lib::simplefin::{
    decode_setup_token, validate_access_url, HttpSimplefinApi, SimplefinApi,
};
use chrono::Utc;
use url::Url;

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_access_url(raw: &str) -> anyhow::Result<String> {
    let parsed = Url::parse(raw)
        .map_err(|_| anyhow::anyhow!("SIMPLEFIN_ACCESS_URL is not a valid URL (value redacted)"))?;
    validate_access_url(&parsed, false)
        .map_err(|e| anyhow::anyhow!("SIMPLEFIN_ACCESS_URL was rejected: {e}"))?;
    Ok(raw.trim().to_string())
}

/// Print a sanitized summary and fail on authentication errors.
fn print_summary(set: &AccountSet) -> anyhow::Result<()> {
    if let Some(err) = set.auth_error() {
        anyhow::bail!(
            "SimpleFIN reported an authentication error (code={}): {}",
            err.code,
            err.msg
        );
    }
    for err in set.all_errors() {
        println!(
            "SimpleFIN non-fatal error: code={} conn_id={:?} msg={}",
            err.code, err.conn_id, err.msg
        );
    }
    let txn_count: usize = set.accounts.iter().map(|a| a.transactions.len()).sum();
    println!(
        "Live SimpleFIN /accounts ok: accounts={} connections={} transactions={}",
        set.accounts.len(),
        set.connections.len(),
        txn_count
    );
    for a in set.accounts.iter().take(5) {
        let name = a.name.as_deref().unwrap_or("(unnamed)");
        println!(
            "  - {} [{}] currency={}",
            name,
            suggest_account_type(name),
            a.currency.as_deref().unwrap_or("?")
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires a live SimpleFIN Access URL (SIMPLEFIN_ACCESS_URL)"]
async fn live_access_url_accounts_smoke() -> anyhow::Result<()> {
    let Some(raw) = env_nonempty("SIMPLEFIN_ACCESS_URL") else {
        eprintln!(
            "SKIP live_access_url_accounts_smoke: set SIMPLEFIN_ACCESS_URL to an already-claimed SimpleFIN Access URL"
        );
        return Ok(());
    };
    let access_url = parse_access_url(&raw)?;
    let api = HttpSimplefinApi::production();
    let start_date_epoch = Utc::now().timestamp() - 30 * 86_400;
    let set = api
        .get_accounts(&access_url, start_date_epoch, false)
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "live SimpleFIN /accounts failed: {}",
                sanitize_display_message(&e.to_string(), &[access_url.as_str()])
            )
        })?;
    print_summary(&set)
}

#[tokio::test]
#[ignore = "requires a live single-use SimpleFIN setup token (SIMPLEFIN_SETUP_TOKEN)"]
async fn live_setup_token_claim_then_accounts_smoke() -> anyhow::Result<()> {
    let Some(token) = env_nonempty("SIMPLEFIN_SETUP_TOKEN") else {
        eprintln!(
            "SKIP live_setup_token_claim_then_accounts_smoke: set SIMPLEFIN_SETUP_TOKEN to a fresh single-use SimpleFIN setup token"
        );
        return Ok(());
    };
    let claim_url = decode_setup_token(&token)
        .map_err(|e| anyhow::anyhow!("SIMPLEFIN_SETUP_TOKEN was rejected: {e}"))?;
    let api = HttpSimplefinApi::production();
    // Setup tokens are single-use: this claim consumes the token.
    let access_url = api
        .claim_access_url(claim_url.as_str())
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "live SimpleFIN claim failed: {}",
                sanitize_display_message(&e.to_string(), &[token.as_str(), claim_url.as_str()])
            )
        })?;
    let secrets = [access_url.as_str(), token.as_str(), claim_url.as_str()];
    let start_date_epoch = Utc::now().timestamp() - 30 * 86_400;
    let set = api
        .get_accounts(&access_url, start_date_epoch, false)
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "live SimpleFIN /accounts failed: {}",
                sanitize_display_message(&e.to_string(), &secrets)
            )
        })?;
    print_summary(&set)
}
