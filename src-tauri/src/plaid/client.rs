use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::secrets::SecretStore;

use super::error::{sanitize_display_message, PlaidApiError, PlaidError};
use super::types::*;
use super::{client_secret_key, PlaidEnvironment};

const MAX_PLAID_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

async fn read_plaid_body_bounded(
    resp: &mut reqwest::Response,
    cap: usize,
) -> Result<Vec<u8>, PlaidError> {
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| PlaidError::Network(e.without_url().to_string()))?
    {
        if out.len().saturating_add(chunk.len()) > cap {
            return Err(PlaidError::Network(format!(
                "Plaid response exceeded {} MiB size limit",
                cap / (1024 * 1024)
            )));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// Maximum total HTTP attempts for rate-limit retries on a single request.
    pub max_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    /// Maximum full-pagination restarts from starting_cursor on mutation-during-pagination.
    pub max_mutation_restarts: u32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base_delay_ms: 800,
            max_delay_ms: 5_000,
            max_mutation_restarts: 3,
        }
    }
}

impl RetryPolicy {
    /// Zero-delay policy for deterministic tests (never sleeps wall-clock seconds).
    pub fn no_delay() -> Self {
        Self {
            max_attempts: 3,
            base_delay_ms: 0,
            max_delay_ms: 0,
            max_mutation_restarts: 3,
        }
    }

    pub fn delay_for_attempt(&self, attempt_index: u32) -> Duration {
        if self.base_delay_ms == 0 {
            return Duration::ZERO;
        }
        let exp = self
            .base_delay_ms
            .saturating_mul(1u64 << attempt_index.min(6));
        Duration::from_millis(exp.min(self.max_delay_ms.max(self.base_delay_ms)))
    }

    pub async fn sleep(&self, attempt_index: u32) {
        let d = self.delay_for_attempt(attempt_index);
        if !d.is_zero() {
            tokio::time::sleep(d).await;
        }
    }
}

#[async_trait]
pub trait PlaidCredentials: Send + Sync {
    /// Returns `(client_id, secret)` read inside Rust at call time.
    async fn credentials(&self, env: PlaidEnvironment) -> Result<(String, String), PlaidError>;
}

/// Production credential provider reading per-env client_id from SQLite and secret from SecretStore.
pub struct StorePlaidCredentials {
    pub pool: SqlitePool,
    pub secrets: Arc<dyn SecretStore>,
}

#[async_trait]
impl PlaidCredentials for StorePlaidCredentials {
    async fn credentials(&self, env: PlaidEnvironment) -> Result<(String, String), PlaidError> {
        let client_id = read_env_client_id(&self.pool, env).await?;
        let secret = self
            .secrets
            .get_secret(&client_secret_key(env))?
            .filter(|s| !s.trim().is_empty());
        match (client_id, secret) {
            (Some(cid), Some(sec)) => Ok((cid, sec)),
            _ => Err(PlaidError::NotConfigured(env.as_str().to_string())),
        }
    }
}

pub async fn read_env_client_id(
    pool: &SqlitePool,
    env: PlaidEnvironment,
) -> Result<Option<String>, sqlx::Error> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT value_json FROM app_settings WHERE key = 'plaid_client_ids'")
            .fetch_optional(pool)
            .await?;
    if let Some(raw) = raw {
        if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&raw) {
            if let Some(cid) = map.get(env.as_str()).filter(|s| !s.trim().is_empty()) {
                return Ok(Some(cid.clone()));
            }
        }
    }
    // Fallback to singleton row (legacy / first save).
    let cid: Option<String> =
        sqlx::query_scalar("SELECT client_id FROM plaid_settings WHERE id = 1")
            .fetch_one(pool)
            .await?;
    Ok(cid.filter(|s| !s.trim().is_empty()))
}

pub struct StaticPlaidCredentials {
    pub client_id: String,
    pub secret: String,
}

#[async_trait]
impl PlaidCredentials for StaticPlaidCredentials {
    async fn credentials(&self, _env: PlaidEnvironment) -> Result<(String, String), PlaidError> {
        Ok((self.client_id.clone(), self.secret.clone()))
    }
}

#[async_trait]
pub trait PlaidApi: Send + Sync {
    fn environment(&self) -> PlaidEnvironment;

    async fn institutions_get_sample(&self) -> Result<InstitutionsGetResponse, PlaidError>;
    async fn create_link_token(
        &self,
        req: &LinkTokenCreateRequest,
    ) -> Result<LinkTokenCreateResponse, PlaidError>;
    async fn get_link_token(&self, link_token: &str) -> Result<LinkTokenGetResponse, PlaidError>;
    async fn exchange_public_token(
        &self,
        public_token: &str,
    ) -> Result<ExchangeTokenResponse, PlaidError>;
    async fn get_item(&self, access_token: &str) -> Result<ItemGetResponse, PlaidError>;
    async fn get_accounts(&self, access_token: &str) -> Result<AccountsGetResponse, PlaidError>;
    async fn transactions_sync(
        &self,
        access_token: &str,
        cursor: Option<&str>,
        count: u32,
    ) -> Result<TransactionsSyncResponse, PlaidError>;
    async fn remove_item(&self, access_token: &str) -> Result<Option<String>, PlaidError>;
    async fn refresh_transactions(&self, access_token: &str) -> Result<Option<String>, PlaidError>;
    async fn get_institution_name(&self, institution_id: &str) -> Result<String, PlaidError>;
    async fn recurring_get(&self, access_token: &str)
        -> Result<PlaidRecurringResponse, PlaidError>;
    async fn sandbox_create_public_token(
        &self,
        institution_id: &str,
    ) -> Result<SandboxPublicTokenResponse, PlaidError>;
    async fn sandbox_reset_login(&self, access_token: &str) -> Result<Option<String>, PlaidError>;
}

pub struct PlaidClient {
    http: reqwest::Client,
    environment: PlaidEnvironment,
    base_url: String,
    credentials: Arc<dyn PlaidCredentials>,
    pub retry_policy: RetryPolicy,
}

impl PlaidClient {
    pub fn new(
        environment: PlaidEnvironment,
        credentials: Arc<dyn PlaidCredentials>,
        retry_policy: RetryPolicy,
    ) -> Result<Self, PlaidError> {
        Self::build(
            environment,
            environment.base_url().to_string(),
            credentials,
            retry_policy,
        )
    }

    /// Rust-only constructor for wiremock tests. Never exposed on any IPC command argument.
    pub fn with_base_url_for_tests(
        environment: PlaidEnvironment,
        base_url: &str,
        credentials: Arc<dyn PlaidCredentials>,
        retry_policy: RetryPolicy,
    ) -> Result<Self, PlaidError> {
        Self::build(
            environment,
            base_url.trim_end_matches('/').to_string(),
            credentials,
            retry_policy,
        )
    }

    fn build(
        environment: PlaidEnvironment,
        base_url: String,
        credentials: Arc<dyn PlaidCredentials>,
        retry_policy: RetryPolicy,
    ) -> Result<Self, PlaidError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("byok-budget/0.1 (Plaid sync)")
            .build()
            .map_err(|e| {
                PlaidError::Network(format!("failed to build HTTP client: {}", e.without_url()))
            })?;
        Ok(Self {
            http,
            environment,
            base_url,
            credentials,
            retry_policy,
        })
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body_without_auth: Value,
        extra_sensitive: &[&str],
    ) -> Result<T, PlaidError> {
        let (client_id, secret) = self.credentials.credentials(self.environment).await?;
        let mut map = match body_without_auth {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        map.insert("client_id".to_string(), Value::String(client_id));
        map.insert("secret".to_string(), Value::String(secret.clone()));
        let body_value = Value::Object(map);

        let url = format!("{}{}", self.base_url, path);
        let mut rate_attempt: u32 = 0;
        let retry_after_re = regex::Regex::new(r"(?i)retry after (\d+) second").ok();
        loop {
            let send_result = self.http.post(&url).json(&body_value).send().await;

            let resp = match send_result {
                Ok(r) => r,
                Err(e) => {
                    let err = PlaidError::Network(e.without_url().to_string());
                    if rate_attempt + 1 < self.retry_policy.max_attempts {
                        self.retry_policy.sleep(rate_attempt).await;
                        rate_attempt += 1;
                        continue;
                    }
                    return Err(err);
                }
            };

            let status = resp.status().as_u16();
            let retry_after_header = resp
                .headers()
                .get("retry-after")
                .and_then(|h| h.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok());
            let mut resp = resp;
            let bytes = read_plaid_body_bounded(&mut resp, MAX_PLAID_RESPONSE_BYTES).await?;

            let parsed_val: Option<Value> = serde_json::from_slice(&bytes).ok();
            let obj = parsed_val.as_ref().and_then(|v| v.as_object());
            let error_code = obj
                .and_then(|m| m.get("error_code"))
                .and_then(|v| v.as_str())
                .unwrap_or("");

            if (200..300).contains(&status) && error_code.is_empty() {
                let val = parsed_val.unwrap_or(Value::Null);
                return serde_json::from_value(val).map_err(|e| {
                    PlaidError::Network(format!("unexpected Plaid response schema ({e})"))
                });
            }

            let mut secrets_to_redact: Vec<&str> = vec![secret.as_str()];
            secrets_to_redact.extend(extra_sensitive.iter().copied());
            let request_id = obj
                .and_then(|m| m.get("request_id"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let error_message = sanitize_display_message(
                obj.and_then(|m| m.get("error_message"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Plaid API request failed"),
                &secrets_to_redact,
            );
            let display_message = obj
                .and_then(|m| m.get("display_message"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| sanitize_display_message(s, &secrets_to_redact));

            // Retry-After header or "retry after N seconds" text extraction.
            let retry_after_seconds = retry_after_header.or_else(|| {
                let caps = retry_after_re.as_ref()?.captures(&error_message)?;
                caps.get(1)?.as_str().parse::<u64>().ok()
            });

            let api_err = PlaidApiError {
                error_type: obj
                    .and_then(|m| m.get("error_type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("API_ERROR")
                    .to_string(),
                error_code: if error_code.is_empty() {
                    format!("HTTP_{status}")
                } else {
                    error_code.to_string()
                },
                error_message,
                display_message,
                request_id,
                http_status: status,
                retry_after_seconds,
            };

            let rate_limited = status == 429 || api_err.error_code == "RATE_LIMIT_EXCEEDED";
            if rate_limited && rate_attempt + 1 < self.retry_policy.max_attempts {
                let delay = if self.retry_policy.base_delay_ms == 0 {
                    Duration::ZERO
                } else {
                    let retry_after_ms = api_err
                        .retry_after_seconds
                        .unwrap_or(0)
                        .min(30)
                        .saturating_mul(1000);
                    let d1 = self.retry_policy.delay_for_attempt(rate_attempt);
                    Duration::from_millis((retry_after_ms.max(d1.as_millis() as u64)).min(30_000))
                };
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                rate_attempt += 1;
                continue;
            }

            return Err(PlaidError::Api(api_err));
        }
    }

    fn assert_sandbox(&self) -> Result<(), PlaidError> {
        if self.environment != PlaidEnvironment::Sandbox {
            return Err(PlaidError::SandboxOnly);
        }
        Ok(())
    }
}

#[async_trait]
impl PlaidApi for PlaidClient {
    fn environment(&self) -> PlaidEnvironment {
        self.environment
    }

    async fn institutions_get_sample(&self) -> Result<InstitutionsGetResponse, PlaidError> {
        self.post(
            "/institutions/get",
            json!({ "count": 1, "country_codes": ["US"] }),
            &[],
        )
        .await
    }

    async fn create_link_token(
        &self,
        req: &LinkTokenCreateRequest,
    ) -> Result<LinkTokenCreateResponse, PlaidError> {
        let v = serde_json::to_value(req)
            .map_err(|e| PlaidError::InvalidInput(format!("link token body: {e}")))?;
        // Also inject access_token only via JSON body (secret/auth already injected by post()).
        self.post("/link/token/create", v, &[]).await
    }

    async fn get_link_token(&self, link_token: &str) -> Result<LinkTokenGetResponse, PlaidError> {
        self.post("/link/token/get", json!({ "link_token": link_token }), &[])
            .await
    }

    async fn exchange_public_token(
        &self,
        public_token: &str,
    ) -> Result<ExchangeTokenResponse, PlaidError> {
        self.post(
            "/item/public_token/exchange",
            json!({ "public_token": public_token }),
            &[public_token],
        )
        .await
    }

    async fn get_item(&self, access_token: &str) -> Result<ItemGetResponse, PlaidError> {
        self.post(
            "/item/get",
            json!({ "access_token": access_token }),
            &[access_token],
        )
        .await
    }

    async fn get_accounts(&self, access_token: &str) -> Result<AccountsGetResponse, PlaidError> {
        self.post(
            "/accounts/get",
            json!({ "access_token": access_token }),
            &[access_token],
        )
        .await
    }

    async fn transactions_sync(
        &self,
        access_token: &str,
        cursor: Option<&str>,
        count: u32,
    ) -> Result<TransactionsSyncResponse, PlaidError> {
        let body = TransactionsSyncRequest {
            cursor: cursor.map(str::to_string),
            count,
            options: TransactionsSyncOptions {
                include_original_description: true,
            },
        };
        let v = serde_json::to_value(&body)
            .map_err(|e| PlaidError::InvalidInput(format!("sync body: {e}")))?;
        self.post("/transactions/sync", v, &[access_token]).await
    }

    async fn remove_item(&self, access_token: &str) -> Result<Option<String>, PlaidError> {
        let v: Value = self
            .post(
                "/item/remove",
                json!({ "access_token": access_token }),
                &[access_token],
            )
            .await?;
        Ok(v.get("request_id")
            .and_then(|r| r.as_str())
            .map(str::to_string))
    }

    async fn refresh_transactions(&self, access_token: &str) -> Result<Option<String>, PlaidError> {
        let v: Value = self
            .post(
                "/transactions/refresh",
                json!({ "access_token": access_token }),
                &[access_token],
            )
            .await?;
        Ok(v.get("request_id")
            .and_then(|r| r.as_str())
            .map(str::to_string))
    }

    async fn get_institution_name(&self, institution_id: &str) -> Result<String, PlaidError> {
        let resp: InstitutionGetByIdResponse = self
            .post(
                "/institutions/get_by_id",
                json!({
                    "institution_id": institution_id,
                    "country_codes": ["US", "CA"],
                }),
                &[],
            )
            .await?;
        Ok(resp.institution.name)
    }

    async fn recurring_get(
        &self,
        access_token: &str,
    ) -> Result<PlaidRecurringResponse, PlaidError> {
        self.post(
            "/transactions/recurring/get",
            json!({ "access_token": access_token }),
            &[access_token],
        )
        .await
    }

    async fn sandbox_create_public_token(
        &self,
        institution_id: &str,
    ) -> Result<SandboxPublicTokenResponse, PlaidError> {
        self.assert_sandbox()?;
        self.post(
            "/sandbox/public_token/create",
            json!({
                "institution_id": institution_id,
                "products": ["transactions"],
            }),
            &[],
        )
        .await
    }

    async fn sandbox_reset_login(&self, access_token: &str) -> Result<Option<String>, PlaidError> {
        self.assert_sandbox()?;
        let v: Value = self
            .post(
                "/sandbox/item/reset_login",
                json!({ "access_token": access_token }),
                &[access_token],
            )
            .await?;
        Ok(v.get("request_id")
            .and_then(|r| r.as_str())
            .map(str::to_string))
    }
}

pub fn balance_number_to_minor(num: &serde_json::Number, is_credit: bool) -> Option<i64> {
    let dec = Decimal::from_str(&num.to_string()).ok()?;
    let minor = (dec * Decimal::from(100))
        .round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero);
    let v: i64 = rust_decimal::prelude::ToPrimitive::to_i64(&minor)?;
    Some(if is_credit { -v } else { v })
}

pub trait PlaidClientFactory: Send + Sync {
    fn client_for(&self, env: PlaidEnvironment) -> Result<Arc<dyn PlaidApi>, PlaidError>;
}

pub struct HttpPlaidClientFactory {
    credentials: Arc<dyn PlaidCredentials>,
    retry_policy: RetryPolicy,
    base_url_override: Option<String>,
    cache: Mutex<HashMap<PlaidEnvironment, Arc<PlaidClient>>>,
}

impl HttpPlaidClientFactory {
    pub fn production(credentials: Arc<dyn PlaidCredentials>, retry_policy: RetryPolicy) -> Self {
        Self {
            credentials,
            retry_policy,
            base_url_override: None,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Rust-only wiremock factory: all environments point at injected mock server base URL.
    pub fn with_base_url_for_tests(
        credentials: Arc<dyn PlaidCredentials>,
        retry_policy: RetryPolicy,
        base_url: &str,
    ) -> Self {
        Self {
            credentials,
            retry_policy,
            base_url_override: Some(base_url.trim_end_matches('/').to_string()),
            cache: Mutex::new(HashMap::new()),
        }
    }
}

impl PlaidClientFactory for HttpPlaidClientFactory {
    fn client_for(&self, env: PlaidEnvironment) -> Result<Arc<dyn PlaidApi>, PlaidError> {
        if let Ok(cache) = self.cache.lock() {
            if let Some(c) = cache.get(&env) {
                return Ok(c.clone());
            }
        }
        let client = match &self.base_url_override {
            Some(url) => PlaidClient::with_base_url_for_tests(
                env,
                url,
                self.credentials.clone(),
                self.retry_policy,
            )?,
            None => PlaidClient::new(env, self.credentials.clone(), self.retry_policy)?,
        };
        let arc = Arc::new(client);
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(env, arc.clone());
        }
        Ok(arc)
    }
}
