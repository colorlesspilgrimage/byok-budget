use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use url::{Host, Url};

use crate::plaid::error::sanitize_display_message;
use crate::plaid::RetryPolicy;

use super::error::{SimplefinApiError, SimplefinError};
use super::types::AccountSet;

const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

fn sanitize(msg: &str, secrets: &[&str]) -> String {
    sanitize_display_message(msg, secrets)
}

fn ipv4_blocked(ip: Ipv4Addr) -> bool {
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
}

fn ipv6_blocked(ip: Ipv6Addr) -> bool {
    let segs = ip.segments();
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return true;
    }
    // Link-local fe80::/10 and unique-local fc00::/7.
    if (segs[0] & 0xffc0) == 0xfe80 || (segs[0] & 0xfe00) == 0xfc00 {
        return true;
    }
    // IPv4-mapped addresses must satisfy the IPv4 guard too.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return ipv4_blocked(v4);
    }
    false
}

fn validate_scheme_and_host(url: &Url, allow_http_for_tests: bool) -> Result<(), SimplefinError> {
    let scheme = url.scheme();
    if scheme != "https" && !(allow_http_for_tests && scheme == "http") {
        return Err(SimplefinError::InvalidInput(
            "URL must use https".to_string(),
        ));
    }
    let Some(host) = url.host() else {
        return Err(SimplefinError::InvalidInput(
            "URL is missing a host".to_string(),
        ));
    };
    if !allow_http_for_tests {
        match host {
            Host::Ipv4(ip) if ipv4_blocked(ip) => {
                return Err(SimplefinError::InvalidInput(
                    "URL host resolves to a private or local IP address".to_string(),
                ));
            }
            Host::Ipv6(ip) if ipv6_blocked(ip) => {
                return Err(SimplefinError::InvalidInput(
                    "URL host resolves to a private or local IP address".to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Decode a SimpleFIN base64 setup token into a claim URL without enforcing transport policy.
pub fn decode_setup_token_raw(token: &str) -> Result<Url, SimplefinError> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err(SimplefinError::InvalidInput(
            "setup token is empty".to_string(),
        ));
    }
    let mut decoded: Option<Vec<u8>> = None;
    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(trimmed) {
            decoded = Some(bytes);
            break;
        }
    }
    let bytes = decoded.ok_or_else(|| {
        SimplefinError::InvalidInput("setup token is not valid base64".to_string())
    })?;
    let text = String::from_utf8(bytes)
        .map_err(|_| SimplefinError::InvalidInput("setup token is not valid UTF-8".to_string()))?;
    let trimmed_url = text.trim();
    Url::parse(trimmed_url)
        .map_err(|_| SimplefinError::InvalidInput("setup token does not contain a URL".to_string()))
}

pub fn validate_claim_url(url: &Url, allow_http_for_tests: bool) -> Result<(), SimplefinError> {
    validate_scheme_and_host(url, allow_http_for_tests)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(SimplefinError::InvalidInput(
            "claim URL must not contain embedded credentials".to_string(),
        ));
    }
    Ok(())
}

pub fn validate_access_url(url: &Url, allow_http_for_tests: bool) -> Result<(), SimplefinError> {
    validate_scheme_and_host(url, allow_http_for_tests)?;
    if url.username().is_empty() {
        return Err(SimplefinError::InvalidInput(
            "Access URL is missing embedded credentials".to_string(),
        ));
    }
    Ok(())
}

/// Decode and validate a setup token for production (https + public host, no userinfo).
pub fn decode_setup_token(token: &str) -> Result<Url, SimplefinError> {
    let url = decode_setup_token_raw(token)?;
    validate_claim_url(&url, false)?;
    Ok(url)
}

async fn read_body_bounded(
    resp: &mut reqwest::Response,
    cap: usize,
    secrets: &[&str],
) -> Result<Vec<u8>, SimplefinError> {
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| SimplefinError::Network(sanitize(&e.without_url().to_string(), secrets)))?
    {
        if out.len().saturating_add(chunk.len()) > cap {
            return Err(SimplefinError::Network(format!(
                "SimpleFIN response exceeded {} MiB size limit",
                cap / (1024 * 1024)
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[async_trait]
pub trait SimplefinApi: Send + Sync {
    /// POST claim URL -> returns Access URL string (plain text body).
    async fn claim_access_url(&self, claim_url: &str) -> Result<String, SimplefinError>;
    /// GET <access_url>/accounts?start-date=<epoch>&pending=1(optional)
    async fn get_accounts(
        &self,
        access_url: &str,
        start_date_epoch: i64,
        include_pending: bool,
    ) -> Result<AccountSet, SimplefinError>;
}

pub struct HttpSimplefinApi {
    http: reqwest::Client,
    pub allow_http_for_tests: bool,
    pub retry_policy: RetryPolicy,
}

impl HttpSimplefinApi {
    pub fn production() -> Self {
        Self::new(false, RetryPolicy::default())
    }

    pub fn with_allow_http_for_tests(allow_http_for_tests: bool) -> Self {
        Self::new(allow_http_for_tests, RetryPolicy::no_delay())
    }

    pub fn new(allow_http_for_tests: bool, retry_policy: RetryPolicy) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("byok-budget/0.1 (SimpleFIN sync)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            allow_http_for_tests,
            retry_policy,
        }
    }

    async fn send_with_retry<F>(&self, mut build: F) -> Result<reqwest::Response, SimplefinError>
    where
        F: FnMut() -> reqwest::RequestBuilder,
    {
        let max_attempts = self.retry_policy.max_attempts.max(1);
        let mut attempt: u32 = 0;
        loop {
            match build().send().await {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let retryable_status =
                        status == 429 || status == 408 || (500..600).contains(&status);
                    if retryable_status && attempt + 1 < max_attempts {
                        let retry_after_secs = resp
                            .headers()
                            .get("retry-after")
                            .and_then(|h| h.to_str().ok())
                            .and_then(|s| s.trim().parse::<u64>().ok());
                        let delay = if self.retry_policy.base_delay_ms == 0 {
                            Duration::ZERO
                        } else {
                            let base = self.retry_policy.delay_for_attempt(attempt);
                            let ra = Duration::from_secs(retry_after_secs.unwrap_or(0).min(30));
                            base.max(ra).min(Duration::from_secs(30))
                        };
                        if !delay.is_zero() {
                            tokio::time::sleep(delay).await;
                        }
                        attempt += 1;
                        continue;
                    }
                    return Ok(resp);
                }
                Err(e) => {
                    if attempt + 1 < max_attempts {
                        let delay = if self.retry_policy.base_delay_ms == 0 {
                            Duration::ZERO
                        } else {
                            self.retry_policy.delay_for_attempt(attempt)
                        };
                        if !delay.is_zero() {
                            tokio::time::sleep(delay).await;
                        }
                        attempt += 1;
                        continue;
                    }
                    return Err(SimplefinError::Network(sanitize(
                        &e.without_url().to_string(),
                        &[],
                    )));
                }
            }
        }
    }

    fn map_status_error(
        status: u16,
        body: &str,
        is_claim: bool,
        secrets: &[&str],
    ) -> SimplefinError {
        let body_trim = body.trim();
        let fallback = if is_claim {
            "SimpleFIN claim request failed"
        } else {
            "SimpleFIN API request failed"
        };
        let raw = if body_trim.is_empty() {
            fallback.to_string()
        } else {
            body_trim.chars().take(240).collect::<String>()
        };
        let message = sanitize(&raw, secrets);
        match status {
            402 => SimplefinError::PaymentRequired(
                "SimpleFIN subscription payment is required; check your SimpleFIN Bridge subscription"
                    .to_string(),
            ),
            403 if is_claim => SimplefinError::InvalidInput(
                "claim token is invalid or has already been used".to_string(),
            ),
            403 => SimplefinError::NeedsReauth(message),
            429 => SimplefinError::RateLimited(message),
            _ => SimplefinError::Api(SimplefinApiError { status, message }),
        }
    }
}

#[async_trait]
impl SimplefinApi for HttpSimplefinApi {
    async fn claim_access_url(&self, claim_url: &str) -> Result<String, SimplefinError> {
        let url = Url::parse(claim_url.trim()).map_err(|_| {
            SimplefinError::InvalidInput("claim URL is not a valid URL".to_string())
        })?;
        validate_claim_url(&url, self.allow_http_for_tests)?;
        let claim_str = url.as_str().to_string();
        let client = self.http.clone();
        let claim_for_req = claim_str.clone();
        let resp = self
            .send_with_retry(move || client.post(&claim_for_req))
            .await?;
        let status = resp.status().as_u16();
        let mut resp = resp;
        if !(200..300).contains(&status) {
            let bytes =
                read_body_bounded(&mut resp, MAX_RESPONSE_BYTES, &[claim_str.as_str()]).await?;
            let body = String::from_utf8_lossy(&bytes).to_string();
            return Err(Self::map_status_error(
                status,
                &body,
                true,
                &[claim_str.as_str()],
            ));
        }
        let bytes = read_body_bounded(&mut resp, MAX_RESPONSE_BYTES, &[]).await?;
        let text = String::from_utf8_lossy(&bytes);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(SimplefinError::Network(
                "SimpleFIN claim response was empty".to_string(),
            ));
        }
        let access_url = Url::parse(trimmed).map_err(|_| {
            SimplefinError::Network("SimpleFIN returned an invalid Access URL".to_string())
        })?;
        validate_access_url(&access_url, self.allow_http_for_tests)?;
        Ok(trimmed.to_string())
    }

    async fn get_accounts(
        &self,
        access_url: &str,
        start_date_epoch: i64,
        include_pending: bool,
    ) -> Result<AccountSet, SimplefinError> {
        let parsed = Url::parse(access_url.trim()).map_err(|_| {
            SimplefinError::InvalidInput("stored Access URL is not a valid URL".to_string())
        })?;
        validate_access_url(&parsed, self.allow_http_for_tests).map_err(|_| {
            SimplefinError::InvalidInput(
                "stored Access URL is invalid or points to a disallowed host".to_string(),
            )
        })?;
        let user = parsed.username().to_string();
        let pass = parsed.password().unwrap_or("").to_string();
        if user.is_empty() {
            return Err(SimplefinError::InvalidInput(
                "Access URL is missing embedded credentials".to_string(),
            ));
        }

        let mut base = parsed.clone();
        let _ = base.set_username("");
        let _ = base.set_password(None);
        base.set_fragment(None);
        {
            let mut segs = base.path_segments_mut().map_err(|_| {
                SimplefinError::InvalidInput("Access URL cannot have a base path".to_string())
            })?;
            segs.pop_if_empty();
            segs.push("accounts");
        }
        base.set_query(None);
        {
            let mut qp = base.query_pairs_mut();
            qp.append_pair("start-date", &start_date_epoch.to_string());
            if include_pending {
                qp.append_pair("pending", "1");
            }
        }
        let request_url = base.to_string();
        let secrets = [access_url, pass.as_str(), user.as_str()];
        let http = self.http.clone();
        let req_url = request_url.clone();
        let req_user = user.clone();
        let req_pass = pass.clone();
        let resp = self
            .send_with_retry(move || http.get(&req_url).basic_auth(&req_user, Some(&req_pass)))
            .await
            .map_err(|e| match e {
                SimplefinError::Network(msg) => SimplefinError::Network(sanitize(&msg, &secrets)),
                SimplefinError::InvalidInput(msg) => {
                    SimplefinError::InvalidInput(sanitize(&msg, &secrets))
                }
                other => other,
            })?;

        let status = resp.status().as_u16();
        let mut resp = resp;
        if !(200..300).contains(&status) {
            let bytes = read_body_bounded(&mut resp, MAX_RESPONSE_BYTES, &secrets).await?;
            let body = String::from_utf8_lossy(&bytes).to_string();
            return Err(Self::map_status_error(status, &body, false, &secrets));
        }
        let bytes = read_body_bounded(&mut resp, MAX_RESPONSE_BYTES, &secrets).await?;
        serde_json::from_slice::<AccountSet>(&bytes).map_err(|e| {
            SimplefinError::Network(sanitize(
                &format!("unexpected SimpleFIN response schema ({e})"),
                &secrets,
            ))
        })
    }
}
