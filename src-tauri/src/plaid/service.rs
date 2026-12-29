use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use sqlx::{Row, SqlitePool};
use tokio_util::sync::CancellationToken;

use crate::db::undo::{
    fetch_row_by_pk, fetch_splits_for_txns, finish_budget_mutation_tx, insert_change_batch,
    InverseOp, Recorder, TableName,
};
use crate::db::{Db, DbError};
use crate::jobs::JobRunner;
use crate::ledger::accounts::ACCOUNT_TYPES;
use crate::ledger::accounts::{create_account_tx, get_account_tx};
use crate::ledger::models::CreateAccountInput;
use crate::ledger::{new_id, now_iso};
use crate::secrets::SecretStore;

use super::client::{
    balance_number_to_minor, read_env_client_id, HttpPlaidClientFactory, PlaidApi,
    PlaidClientFactory, PlaidCredentials, RetryPolicy, StorePlaidCredentials,
};
use super::error::{sanitize_display_message, PlaidError};
use super::types::*;
use super::{access_token_key, client_secret_key, PlaidEnvironment};

const ITEM_COLS: &str = "item_id, environment, institution_id, institution_name, status, consent_expiration_time, transactions_cursor, transactions_update_status, last_sync_at, last_successful_update, last_error_code, last_error_message, consecutive_errors, created_at, updated_at";

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlaidItemRow {
    pub item_id: String,
    pub environment: String,
    pub institution_id: Option<String>,
    pub institution_name: Option<String>,
    pub status: String,
    pub consent_expiration_time: Option<String>,
    pub transactions_cursor: Option<String>,
    pub transactions_update_status: Option<String>,
    pub last_sync_at: Option<String>,
    pub last_successful_update: Option<String>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
    pub consecutive_errors: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PlaidLinkSessionRow {
    pub id: String,
    #[allow(dead_code)]
    pub link_token: String,
    pub kind: String,
    pub environment: String,
    pub item_id: Option<String>,
    pub item_ids_json: String,
    pub hosted_link_url: String,
    pub status: String,
    pub status_message: Option<String>,
    pub expires_at: String,
    pub finished_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub fn map_plaid_account_type(plaid_type: &str, subtype: Option<&str>) -> String {
    match plaid_type {
        "credit" => "credit_card",
        "loan" => "loan",
        "depository" => match subtype {
            Some("savings") => "savings",
            Some("cash management") | Some("prepaid") | Some("money market") => "checking",
            _ => "checking",
        },
        "investment" | "brokerage" => "other_asset",
        _ => "other_asset",
    }
    .to_string()
}

pub fn plaid_type_compatible(plaid_type: &str, local_type: &str) -> bool {
    match plaid_type {
        "credit" => local_type == "credit_card",
        "depository" => matches!(local_type, "checking" | "savings" | "cash" | "other_asset"),
        "loan" => matches!(local_type, "loan" | "other_asset"),
        _ => matches!(local_type, "other_asset" | "checking"),
    }
}

pub trait BrowserOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), PlaidError>;
}

/// Production browser opener using tauri-plugin-opener from Rust (never exposed to webview IPC).
pub struct SystemBrowserOpener;

impl BrowserOpener for SystemBrowserOpener {
    fn open(&self, url: &str) -> Result<(), PlaidError> {
        if !url.starts_with("https://") {
            return Err(PlaidError::BrowserOpen(
                "only https:// URLs may be opened".into(),
            ));
        }
        tauri_plugin_opener::open_url(url, None::<&str>)
            .map_err(|e| PlaidError::BrowserOpen(e.to_string()))
    }
}

#[derive(Debug, Default)]
pub struct RecordingBrowserOpener {
    pub opened: Mutex<Vec<String>>,
}

impl RecordingBrowserOpener {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn opened_urls(&self) -> Vec<String> {
        self.opened.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl BrowserOpener for RecordingBrowserOpener {
    fn open(&self, url: &str) -> Result<(), PlaidError> {
        if let Ok(mut v) = self.opened.lock() {
            v.push(url.to_string());
        }
        Ok(())
    }
}

/// Cloneable runtime handles shared via AppState (and customized in tests).
#[derive(Clone)]
pub struct PlaidRuntime {
    pub factory: Arc<dyn PlaidClientFactory>,
    pub opener: Arc<dyn BrowserOpener>,
    pub retry_policy: RetryPolicy,
    pub poll_initial_delay_ms: u64,
    pub poll_steady_delay_ms: u64,
    pub inter_item_delay_ms: u64,
    pub inflight_syncs: Arc<Mutex<HashSet<String>>>,
    pub link_cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
    pub polling_link_sessions: Arc<Mutex<HashSet<String>>>,
    pub last_summaries: Arc<Mutex<HashMap<String, PlaidSyncSummary>>>,
    pub institution_name_cache: Arc<Mutex<HashMap<String, String>>>,
}

impl PlaidRuntime {
    pub fn production(db: &Db, secrets: Arc<dyn SecretStore>) -> Self {
        let creds: Arc<dyn PlaidCredentials> = Arc::new(StorePlaidCredentials {
            pool: db.pool().clone(),
            secrets,
        });
        let retry_policy = RetryPolicy::default();
        Self {
            factory: Arc::new(HttpPlaidClientFactory::production(creds, retry_policy)),
            opener: Arc::new(SystemBrowserOpener),
            retry_policy,
            poll_initial_delay_ms: 2_000,
            poll_steady_delay_ms: 3_000,
            inter_item_delay_ms: 500,
            inflight_syncs: Arc::new(Mutex::new(HashSet::new())),
            link_cancels: Arc::new(Mutex::new(HashMap::new())),
            polling_link_sessions: Arc::new(Mutex::new(HashSet::new())),
            last_summaries: Arc::new(Mutex::new(HashMap::new())),
            institution_name_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn with_factory(
        factory: Arc<dyn PlaidClientFactory>,
        opener: Arc<dyn BrowserOpener>,
        retry_policy: RetryPolicy,
    ) -> Self {
        Self {
            factory,
            opener,
            retry_policy,
            poll_initial_delay_ms: 1,
            poll_steady_delay_ms: 1,
            inter_item_delay_ms: 0,
            inflight_syncs: Arc::new(Mutex::new(HashSet::new())),
            link_cancels: Arc::new(Mutex::new(HashMap::new())),
            polling_link_sessions: Arc::new(Mutex::new(HashSet::new())),
            last_summaries: Arc::new(Mutex::new(HashMap::new())),
            institution_name_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

/// Core Plaid service. Cheap to clone; all methods take `&self` and never hold a DB tx over HTTP.
#[derive(Clone)]
pub struct PlaidService {
    pub db: Db,
    pub secrets: Arc<dyn SecretStore>,
    pub runtime: PlaidRuntime,
    pub jobs: Option<JobRunner>,
}

impl PlaidService {
    pub fn from_parts(
        db: Db,
        secrets: Arc<dyn SecretStore>,
        runtime: PlaidRuntime,
        jobs: Option<JobRunner>,
    ) -> Self {
        Self {
            db,
            secrets,
            runtime,
            jobs,
        }
    }

    pub fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub(crate) fn client_for_env_str(&self, env: &str) -> Result<Arc<dyn PlaidApi>, PlaidError> {
        let e = PlaidEnvironment::parse(env)?;
        self.runtime.factory.client_for(e)
    }

    fn access_token_for(&self, env_str: &str, item_id: &str) -> Result<String, PlaidError> {
        let env = PlaidEnvironment::parse(env_str)?;
        self.secrets
            .get_secret(&access_token_key(env, item_id))?
            .ok_or_else(|| {
                PlaidError::NotConfigured(format!(
                    "access token for item {item_id} (reconnect bank)"
                ))
            })
    }

    // -----------------------------------------------------------------------
    // Configuration & credentials
    // -----------------------------------------------------------------------

    pub async fn get_config(&self) -> Result<PlaidConfigView, PlaidError> {
        let row = sqlx::query("SELECT * FROM plaid_settings WHERE id = 1")
            .fetch_one(self.pool())
            .await?;
        let env_str: String = row.try_get("environment")?;
        let env = PlaidEnvironment::parse(&env_str)?;
        let client_id = read_env_client_id(self.pool(), env).await?;
        let secret = self.secrets.get_secret(&client_secret_key(env))?;
        let has_secret = secret.as_deref().is_some_and(|s| !s.is_empty());
        let secret_last4 = secret.as_deref().and_then(last4_of);
        let country_codes_json: String = row.try_get("country_codes_json")?;
        let country_codes: Vec<String> = serde_json::from_str(&country_codes_json)
            .unwrap_or_else(|_| vec!["US".into(), "CA".into()]);
        Ok(PlaidConfigView {
            environment: env_str,
            client_id: client_id.clone(),
            has_secret,
            secret_last4,
            client_name: row.try_get("client_name")?,
            country_codes,
            days_requested: row.try_get("days_requested")?,
            auto_sync_enabled: row.try_get::<i64, _>("auto_sync_enabled")? != 0,
            sync_interval_minutes: row.try_get("sync_interval_minutes")?,
            learn_pfc_mappings: row.try_get::<i64, _>("learn_pfc_mappings")? != 0,
            auto_ai_on_sync: row.try_get::<i64, _>("auto_ai_on_sync")? != 0,
            use_plaid_recurring: row.try_get::<i64, _>("use_plaid_recurring")? != 0,
            configured: client_id.is_some() && has_secret,
        })
    }

    pub async fn save_config(
        &self,
        patch: PlaidConfigPatch,
    ) -> Result<PlaidConfigView, PlaidError> {
        let current = self.get_config().await?;
        if let Some(d) = patch.days_requested {
            if !(30..=730).contains(&d) {
                return Err(PlaidError::InvalidInput(
                    "days_requested must be between 30 and 730".into(),
                ));
            }
        }
        if let Some(m) = patch.sync_interval_minutes {
            if m < 15 {
                return Err(PlaidError::InvalidInput(
                    "sync_interval_minutes must be at least 15".into(),
                ));
            }
        }
        if let Some(c) = &patch.client_id {
            if c.trim().chars().count() > 100 {
                return Err(PlaidError::InvalidInput(
                    "client_id must be <= 100 characters".into(),
                ));
            }
        }
        let mut codes = patch.country_codes.clone().unwrap_or(current.country_codes);
        if codes.is_empty() {
            return Err(PlaidError::InvalidInput(
                "select at least one country code".into(),
            ));
        }
        codes.retain(|c| {
            matches!(
                c.as_str(),
                "US" | "CA" | "GB" | "ES" | "FR" | "NL" | "DE" | "IE"
            )
        });
        if codes.is_empty() {
            return Err(PlaidError::InvalidInput("unsupported country code".into()));
        }

        let target_env_str = patch
            .environment
            .unwrap_or_else(|| current.environment.clone());
        let target_env = PlaidEnvironment::parse(&target_env_str)?;

        // Maintain per-environment client_id map so sandbox and production never clobber each other.
        let raw_map: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM app_settings WHERE key = 'plaid_client_ids'",
        )
        .fetch_optional(self.pool())
        .await?;
        let mut map: HashMap<String, String> = raw_map
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if let Some(cid) = &patch.client_id {
            let trimmed = cid.trim();
            if trimmed.is_empty() {
                map.remove(target_env.as_str());
            } else {
                map.insert(target_env.as_str().to_string(), trimmed.to_string());
            }
        }
        let map_json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
        sqlx::query(
            "INSERT INTO app_settings (key, value_json) VALUES ('plaid_client_ids', ?1) \
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
        )
        .bind(&map_json)
        .execute(self.pool())
        .await?;

        let mirrored_cid = map.get(target_env.as_str()).cloned().or_else(|| {
            if target_env_str == current.environment {
                current.client_id.clone()
            } else {
                None
            }
        });

        // Core AI: auto-AI-on-sync is not user-configurable and is always forced on.
        // Keep positional bind ?10 as literal Some(1) (do not renumber binds).
        sqlx::query(
            "UPDATE plaid_settings SET \
             environment = ?1, client_id = ?2, client_name = COALESCE(?3, client_name), \
             country_codes_json = ?4, days_requested = COALESCE(?5, days_requested), \
             auto_sync_enabled = COALESCE(?6, auto_sync_enabled), \
             sync_interval_minutes = COALESCE(?7, sync_interval_minutes), \
             learn_pfc_mappings = COALESCE(?8, learn_pfc_mappings), \
             use_plaid_recurring = COALESCE(?9, use_plaid_recurring), \
             auto_ai_on_sync = COALESCE(?10, auto_ai_on_sync), updated_at = ?11 \
             WHERE id = 1",
        )
        .bind(&target_env_str)
        .bind(&mirrored_cid)
        .bind(patch.client_name.as_deref().map(str::trim))
        .bind(serde_json::to_string(&codes).unwrap_or_else(|_| "[\"US\",\"CA\"]".into()))
        .bind(patch.days_requested)
        .bind(patch.auto_sync_enabled.map(i64::from))
        .bind(patch.sync_interval_minutes)
        .bind(patch.learn_pfc_mappings.map(i64::from))
        .bind(patch.use_plaid_recurring.map(i64::from))
        .bind(Some(1_i64))
        .bind(now_iso())
        .execute(self.pool())
        .await?;

        self.get_config().await
    }

    pub async fn save_secret(&self, secret: String) -> Result<PlaidSecretStatus, PlaidError> {
        let trimmed = secret.trim();
        if trimmed.len() < 8 || trimmed.len() > 512 {
            return Err(PlaidError::InvalidInput(
                "Plaid secret must be 8-512 characters".into(),
            ));
        }
        let cfg = self.get_config().await?;
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        self.secrets.set_secret(&client_secret_key(env), trimmed)?;
        Ok(PlaidSecretStatus {
            has_secret: true,
            last4: last4_of(trimmed),
        })
    }

    pub async fn clear_secret(&self) -> Result<PlaidSecretStatus, PlaidError> {
        let cfg = self.get_config().await?;
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        self.secrets.delete_secret(&client_secret_key(env))?;
        Ok(PlaidSecretStatus {
            has_secret: false,
            last4: None,
        })
    }

    pub async fn test_credentials(&self) -> Result<PlaidTestCredentialsResult, PlaidError> {
        let cfg = self.get_config().await?;
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        if !cfg.configured {
            return Err(PlaidError::NotConfigured(cfg.environment));
        }
        let api = self.runtime.factory.client_for(env)?;
        let resp = api.institutions_get_sample().await?;
        Ok(PlaidTestCredentialsResult {
            ok: true,
            institution_sample_count: resp.institutions.len(),
            environment: cfg.environment,
            request_id: resp.request_id,
        })
    }

    async fn link_user(&self) -> Result<LinkUser, PlaidError> {
        Ok(LinkUser {
            client_user_id: self.stable_client_user_id().await?,
        })
    }

    fn hosted_link_options() -> HostedLinkOptions {
        HostedLinkOptions {
            url_lifetime_seconds: 1800,
            completion_redirect_uri: "byokbudget://plaid-linked".to_string(),
        }
    }

    async fn stable_client_user_id(&self) -> Result<String, PlaidError> {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM app_settings WHERE key = 'plaid_client_user_id'",
        )
        .fetch_optional(self.pool())
        .await?;
        if let Some(raw) = existing {
            if let Ok(v) = serde_json::from_str::<String>(&raw) {
                if !v.trim().is_empty() {
                    return Ok(v);
                }
            }
        }
        let id = crate::ledger::new_id();
        sqlx::query(
            "INSERT INTO app_settings (key, value_json) VALUES ('plaid_client_user_id', ?1)",
        )
        .bind(serde_json::to_string(&id).unwrap_or_default())
        .execute(self.pool())
        .await?;
        Ok(id)
    }

    // -----------------------------------------------------------------------
    // Hosted Link (new + update mode)
    // -----------------------------------------------------------------------

    pub async fn start_link(&self) -> Result<PlaidStartLinkResult, PlaidError> {
        let cfg = self.get_config().await?;
        if !cfg.configured {
            return Err(PlaidError::NotConfigured(cfg.environment));
        }
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        let api = self.runtime.factory.client_for(env)?;
        let req = LinkTokenCreateRequest {
            client_name: cfg.client_name,
            user: self.link_user().await?,
            language: "en".to_string(),
            country_codes: cfg.country_codes,
            products: Some(vec!["transactions".to_string()]),
            transactions: Some(LinkTransactionsOptions {
                days_requested: cfg.days_requested,
            }),
            hosted_link: Self::hosted_link_options(),
            access_token: None,
        };
        let resp = api.create_link_token(&req).await?;
        self.persist_and_open_session("new", env, None, resp).await
    }

    pub async fn start_update_mode(
        &self,
        item_id: &str,
    ) -> Result<PlaidStartLinkResult, PlaidError> {
        let item = self.load_item(item_id).await?;
        if item.status == "removed" {
            return Err(PlaidError::InvalidInput(
                "item has been disconnected".into(),
            ));
        }
        let env = PlaidEnvironment::parse(&item.environment)?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        let cfg = self.get_config().await?;
        let api = self.runtime.factory.client_for(env)?;
        let req = LinkTokenCreateRequest {
            client_name: cfg.client_name,
            user: self.link_user().await?,
            language: "en".to_string(),
            country_codes: vec!["US".to_string(), "CA".to_string()],
            products: None, // Update Mode: omit products per Plaid rules
            transactions: None,
            hosted_link: Self::hosted_link_options(),
            access_token: Some(access_token.clone()),
        };
        let resp = api.create_link_token(&req).await?;
        self.persist_and_open_session("update", env, Some(item_id.to_string()), resp)
            .await
    }

    async fn persist_and_open_session(
        &self,
        kind: &str,
        env: PlaidEnvironment,
        item_id: Option<String>,
        resp: LinkTokenCreateResponse,
    ) -> Result<PlaidStartLinkResult, PlaidError> {
        let hosted_url = resp
            .hosted_link_url
            .filter(|u| u.starts_with("https://"))
            .ok_or_else(|| {
                PlaidError::InvalidInput("Plaid did not return a hosted_link_url".into())
            })?;
        let expires_dt: DateTime<Utc> = resp
            .expiration
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|| Utc::now() + ChronoDuration::seconds(1800));
        let expires_at = expires_dt.to_rfc3339_opts(SecondsFormat::Secs, true);
        let session_id = new_id();
        let now = now_iso();
        sqlx::query(
            "INSERT INTO plaid_link_sessions \
             (id, link_token, kind, environment, item_id, item_ids_json, hosted_link_url, status, expires_at, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, '[]', ?6, 'waiting', ?7, ?8, ?8)",
        )
        .bind(&session_id)
        .bind(&resp.link_token)
        .bind(kind)
        .bind(env.as_str())
        .bind(&item_id)
        .bind(&hosted_url)
        .bind(&expires_at)
        .bind(&now)
        .execute(self.pool())
        .await?;

        if let Err(e) = self.runtime.opener.open(&hosted_url) {
            sqlx::query("UPDATE plaid_link_sessions SET status_message = ?2, updated_at = ?3 WHERE id = ?1")
                .bind(&session_id)
                .bind(format!("Browser could not be opened automatically ({e}). Use Open link again or Copy link."))
                .bind(&now)
                .execute(self.pool())
                .await?;
        }

        Ok(PlaidStartLinkResult {
            session_id,
            expires_at,
            hosted_link_url: hosted_url,
        })
    }

    pub async fn get_link_session(
        &self,
        session_id: &str,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let row = self.load_session_row(session_id).await?;
        self.session_status_view(&row).await
    }

    pub async fn cancel_link_session(
        &self,
        session_id: &str,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let row = self.load_session_row(session_id).await?;
        if row.status == "waiting" {
            let now = now_iso();
            sqlx::query(
                "UPDATE plaid_link_sessions SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
            )
            .bind(session_id)
            .bind(&now)
            .execute(self.pool())
            .await?;
        }
        if let Ok(mut map) = self.runtime.link_cancels.lock() {
            if let Some(tok) = map.remove(session_id) {
                tok.cancel();
            }
        }
        let updated = self.load_session_row(session_id).await?;
        self.session_status_view(&updated).await
    }

    pub async fn poll_link_session_once(
        &self,
        session_id: &str,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let row = self.load_session_row(session_id).await?;
        if row.status != "waiting" {
            return self.session_status_view(&row).await;
        }

        let api = self.client_for_env_str(&row.environment)?;
        let resp = match api.get_link_token(&row.link_token).await {
            Ok(r) => r,
            Err(e) => {
                if matches!(
                    e.api_error_code(),
                    Some("INVALID_LINK_TOKEN") | Some("LINK_SESSION_EXPIRED")
                ) {
                    sqlx::query("UPDATE plaid_link_sessions SET status = 'expired', status_message = ?2, updated_at = ?3 WHERE id = ?1")
                        .bind(session_id)
                        .bind(sanitize_display_message(&e.to_string(), &[]))
                        .bind(now_iso())
                        .execute(self.pool())
                        .await?;
                    let updated = self.load_session_row(session_id).await?;
                    return self.session_status_view(&updated).await;
                }
                sqlx::query("UPDATE plaid_link_sessions SET status_message = ?2, updated_at = ?3 WHERE id = ?1")
                    .bind(session_id)
                    .bind(sanitize_display_message(&e.to_string(), &[]))
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                return Err(e);
            }
        };

        let now = Utc::now();
        let expired = DateTime::parse_from_rfc3339(&row.expires_at)
            .map(|d| now > d.with_timezone(&Utc))
            .unwrap_or(false);

        // Prefer the most recently finished session, else first session.
        let selected = row_status_finished(&resp).or_else(|| resp.link_sessions.last());

        match row.kind.as_str() {
            "update" => {
                if let Some(sess) = selected {
                    let explicit_exit = matches!(
                        sess.status.as_deref(),
                        Some("exited") | Some("cancelled") | Some("error")
                    );
                    if sess.finished_at.is_some() || explicit_exit {
                        if let Some(item_id) = &row.item_id {
                            if explicit_exit {
                                let reason = sess.exit_reason().unwrap_or_else(|| {
                                    "Update Mode session ended before completion".into()
                                });
                                let clean = sanitize_display_message(&reason, &[]);
                                sqlx::query(
                                    "UPDATE plaid_link_sessions SET status = 'exited', status_message = ?2, finished_at = ?3, updated_at = ?4 WHERE id = ?1",
                                )
                                .bind(session_id)
                                .bind(&clean)
                                .bind(now.to_rfc3339_opts(SecondsFormat::Secs, true))
                                .bind(now_iso())
                                .execute(self.pool())
                                .await?;
                                // Item remains needs_reauth and stores sanitized message for banner.
                                sqlx::query(
                                    "UPDATE plaid_items SET last_error_message = ?2, updated_at = ?3 WHERE item_id = ?1",
                                )
                                .bind(&clean)
                                .bind(now_iso())
                                .execute(self.pool())
                                .await?;
                            } else {
                                let fin = sess.finished_at.clone().unwrap_or_else(|| {
                                    now.to_rfc3339_opts(SecondsFormat::Secs, true)
                                });
                                sqlx::query(
                                    "UPDATE plaid_items SET status = 'active', last_error_code = NULL, last_error_message = NULL, consecutive_errors = 0, updated_at = ?2 WHERE item_id = ?1",
                                )
                                .bind(item_id)
                                .bind(now)
                                .execute(self.pool())
                                .await?;
                                sqlx::query(
                                    "UPDATE plaid_link_sessions SET status = 'completed', finished_at = ?2, updated_at = ?3 WHERE id = ?1",
                                )
                                .bind(session_id)
                                .bind(&fin)
                                .bind(now_iso())
                                .execute(self.pool())
                                .await?;
                                // Refresh metadata and run cursor sync from existing cursor (best effort;
                                // failures leave truthful item status and never roll back link session).
                                self.refresh_item_metadata_best_effort(item_id).await;
                                let _ = self.sync_item(item_id).await;
                            }
                        }
                    } else if expired {
                        sqlx::query(
                            "UPDATE plaid_link_sessions SET status = 'expired', updated_at = ?2 WHERE id = ?1",
                        )
                        .bind(session_id)
                        .bind(now_iso())
                        .execute(self.pool())
                        .await?;
                    }
                } else if expired {
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'expired', updated_at = ?2 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                }
            }
            _ => {
                let mut public_tokens: Vec<String> = Vec::new();
                let mut finished_at_str: Option<String> = None;
                for sess in resp
                    .link_sessions
                    .iter()
                    .filter(|s| s.finished_at.is_some())
                {
                    finished_at_str = sess.finished_at.clone().or(finished_at_str);
                    for pt in sess.public_tokens() {
                        if !public_tokens.contains(&pt) {
                            public_tokens.push(pt);
                        }
                    }
                }
                if public_tokens.is_empty() {
                    if let Some(pt) = resp
                        .public_token
                        .as_ref()
                        .filter(|s| !s.trim().is_empty())
                        .cloned()
                    {
                        if selected.and_then(|s| s.finished_at.as_ref()).is_some()
                            || resp.link_sessions.is_empty()
                        {
                            public_tokens.push(pt);
                        }
                    }
                }

                if !public_tokens.is_empty() {
                    let mut item_ids: Vec<String> = Vec::new();
                    for pt in &public_tokens {
                        let exch = api.exchange_public_token(pt).await?;
                        let access_token = exch.access_token.clone();
                        let item_id = exch.item_id.clone();
                        let secret_key =
                            access_token_key(PlaidEnvironment::parse(&row.environment)?, &item_id);
                        self.secrets.set_secret(&secret_key, &access_token)?;
                        self.register_item(&row.environment, &item_id, &access_token)
                            .await?;
                        if !item_ids.contains(&item_id) {
                            item_ids.push(item_id);
                        }
                    }
                    let fin = finished_at_str
                        .unwrap_or_else(|| now.to_rfc3339_opts(SecondsFormat::Secs, true));
                    let first_item = item_ids.first().cloned();
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'completed', item_id = ?2, item_ids_json = ?3, status_message = NULL, finished_at = ?4, updated_at = ?5 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(&first_item)
                    .bind(serde_json::to_string(&item_ids).unwrap_or_else(|_| "[]".into()))
                    .bind(&fin)
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                } else if selected.and_then(|s| s.finished_at.as_ref()).is_some() {
                    let reason = selected.and_then(|s| s.exit_reason()).unwrap_or_else(|| {
                        "Bank link session ended without adding an account".into()
                    });
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'exited', status_message = ?2, finished_at = ?3, updated_at = ?4 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(sanitize_display_message(&reason, &[]))
                    .bind(now.to_rfc3339_opts(SecondsFormat::Secs, true))
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                } else if expired {
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'expired', updated_at = ?2 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                }
            }
        }

        let updated = self.load_session_row(session_id).await?;
        self.session_status_view(&updated).await
    }

    /// Background poller for a session (Tauri command path; tests call poll_link_session_once directly).
    pub fn spawn_session_poller(&self, session_id: String) {
        let svc = self.clone();
        tokio::spawn(async move {
            let cancel = CancellationToken::new();
            if let Ok(mut map) = svc.runtime.link_cancels.lock() {
                if let Some(old) = map.insert(session_id.clone(), cancel.clone()) {
                    old.cancel();
                }
            }
            let mut tick: u32 = 0;
            loop {
                let row = match svc.load_session_row(&session_id).await {
                    Ok(r) => r,
                    Err(_) => break,
                };
                if row.status != "waiting" {
                    break;
                }
                let expired = DateTime::parse_from_rfc3339(&row.expires_at)
                    .map(|d| Utc::now() > d.with_timezone(&Utc))
                    .unwrap_or(false);
                if expired {
                    break;
                }
                let delay_ms = if tick < 15 {
                    svc.runtime.poll_initial_delay_ms
                } else {
                    svc.runtime.poll_steady_delay_ms
                };
                tick += 1;
                if delay_ms > 0 {
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_millis(delay_ms)) => {}
                        _ = cancel.cancelled() => break,
                    }
                }
                if cancel.is_cancelled() {
                    break;
                }
                match svc.poll_link_session_once(&session_id).await {
                    Ok(st) if st.status != "waiting" => break,
                    Ok(_) => {}
                    Err(_) => {} // transient: keep polling until expiry
                }
            }
            if let Ok(mut map) = svc.runtime.link_cancels.lock() {
                map.remove(&session_id);
            }
        });
    }

    async fn register_item(
        &self,
        env_str: &str,
        item_id: &str,
        access_token: &str,
    ) -> Result<(), PlaidError> {
        let api = self.client_for_env_str(env_str)?;
        let mut institution_id: Option<String> = None;
        let mut institution_name: Option<String>;
        let mut consent_exp: Option<String> = None;
        let mut last_update: Option<String> = None;
        let mut status = "active".to_string();
        let mut err_code: Option<String> = None;
        let mut err_msg: Option<String> = None;

        if let Ok(item_resp) = api.get_item(access_token).await {
            let item = item_resp.item;
            institution_id = item.institution_id;
            consent_exp = item.consent_expiration_time;
            if let Some(st) = item.status {
                if let Some(tr) = st.transactions {
                    last_update = tr.last_successful_update;
                }
            }
            if let Some(ie) = item.error {
                err_code = ie.error_code.clone();
                err_msg = Some(sanitize_display_message(&ie.display(), &[access_token]));
                if ie.error_code.as_deref() == Some("ITEM_LOGIN_REQUIRED") {
                    status = "needs_reauth".to_string();
                }
            }
        }

        let accts = api.get_accounts(access_token).await?;
        if institution_id.is_none() {
            institution_id = accts.item.as_ref().and_then(|i| i.institution_id.clone());
        }
        institution_name = accts.item.as_ref().and_then(|i| i.institution_name.clone());
        if institution_name.is_none() {
            if let Some(ref iid) = institution_id {
                institution_name = Some(self.institution_name(api.as_ref(), iid).await);
            }
        }

        let now = now_iso();
        let existing_created: Option<String> =
            sqlx::query_scalar("SELECT created_at FROM plaid_items WHERE item_id = ?1")
                .bind(item_id)
                .fetch_optional(self.pool())
                .await?;

        sqlx::query(
            "INSERT INTO plaid_items (item_id, environment, institution_id, institution_name, status, consent_expiration_time, last_successful_update, last_error_code, last_error_message, consecutive_errors, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?10) \
             ON CONFLICT(item_id) DO UPDATE SET institution_id = COALESCE(excluded.institution_id, institution_id), \
             institution_name = COALESCE(excluded.institution_name, institution_name), consent_expiration_time = COALESCE(excluded.consent_expiration_time, consent_expiration_time), \
             status = excluded.status, last_error_code = excluded.last_error_code, last_error_message = excluded.last_error_message, updated_at = excluded.updated_at",
        )
        .bind(item_id)
        .bind(env_str)
        .bind(&institution_id)
        .bind(&institution_name)
        .bind(&status)
        .bind(&consent_exp)
        .bind(&last_update)
        .bind(&err_code)
        .bind(&err_msg)
        .bind(existing_created.unwrap_or_else(|| now.clone()))
        .execute(self.pool())
        .await?;

        self.upsert_plaid_accounts(item_id, &accts.accounts).await?;
        Ok(())
    }

    pub(crate) async fn institution_name(
        &self,
        api: &dyn PlaidApi,
        institution_id: &str,
    ) -> String {
        if let Ok(cache) = self.runtime.institution_name_cache.lock() {
            if let Some(n) = cache.get(institution_id) {
                return n.clone();
            }
        }
        let name = api
            .get_institution_name(institution_id)
            .await
            .unwrap_or_else(|_| format!("Institution {institution_id}"));
        if let Ok(mut cache) = self.runtime.institution_name_cache.lock() {
            cache.insert(institution_id.to_string(), name.clone());
        }
        name
    }

    pub(crate) async fn upsert_plaid_accounts(
        &self,
        item_id: &str,
        accounts: &[PlaidAccount],
    ) -> Result<(), PlaidError> {
        let now = now_iso();
        for a in accounts {
            let is_credit = a.account_type == "credit";
            let current_minor = a
                .balances
                .current
                .as_ref()
                .and_then(|n| balance_number_to_minor(n, is_credit));
            let available_minor = a
                .balances
                .available
                .as_ref()
                .and_then(|n| balance_number_to_minor(n, is_credit));
            let default_mode = if a.account_type == "loan" {
                "off_budget"
            } else {
                "budget"
            };
            sqlx::query(
                "INSERT INTO plaid_accounts (plaid_account_id, item_id, name, official_name, mask, type, subtype, current_balance_minor, available_balance_minor, iso_currency_code, tracking_mode, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
                 ON CONFLICT(plaid_account_id) DO UPDATE SET name = excluded.name, official_name = excluded.official_name, \
                 mask = COALESCE(excluded.mask, mask), type = excluded.type, subtype = COALESCE(excluded.subtype, subtype), \
                 current_balance_minor = excluded.current_balance_minor, available_balance_minor = excluded.available_balance_minor, \
                 iso_currency_code = excluded.iso_currency_code, updated_at = excluded.updated_at",
            )
            .bind(&a.account_id)
            .bind(item_id)
            .bind(&a.name)
            .bind(&a.official_name)
            .bind(&a.mask)
            .bind(&a.account_type)
            .bind(&a.subtype)
            .bind(current_minor)
            .bind(available_minor)
            .bind(&a.balances.iso_currency_code)
            .bind(default_mode)
            .bind(&now)
            .execute(self.pool())
            .await?;
        }
        Ok(())
    }

    pub async fn refresh_item_metadata_best_effort_pub(&self, item_id: &str) {
        self.refresh_item_metadata_best_effort(item_id).await;
    }

    async fn refresh_item_metadata_best_effort(&self, item_id: &str) {
        let Ok(item_row) = self.load_item(item_id).await else {
            return;
        };
        let Ok(access_token) = self.access_token_for(&item_row.environment, item_id) else {
            return;
        };
        let Ok(api) = self.client_for_env_str(&item_row.environment) else {
            return;
        };

        if let Ok(item_resp) = api.get_item(&access_token).await {
            let item = item_resp.item;
            let mut institution_name = item_row.institution_name.clone();
            if (item.institution_id.as_deref() != item_row.institution_id.as_deref()
                || institution_name.is_none())
                && item.institution_id.is_some()
            {
                if let Some(iid) = &item.institution_id {
                    institution_name = Some(self.institution_name(api.as_ref(), iid).await);
                }
            }
            let mut status = item_row.status.clone();
            let mut last_err_code = item_row.last_error_code.clone();
            let mut last_err_msg = item_row.last_error_message.clone();
            if let Some(ie) = item.error {
                last_err_code = ie.error_code.clone();
                last_err_msg = Some(sanitize_display_message(&ie.display(), &[&access_token]));
                if ie.error_code.as_deref() == Some("ITEM_LOGIN_REQUIRED") {
                    status = "needs_reauth".to_string();
                }
            }
            let last_update = item
                .status
                .and_then(|s| s.transactions)
                .and_then(|t| t.last_successful_update);
            let _ = sqlx::query(
                "UPDATE plaid_items SET institution_id = COALESCE(?2, institution_id), institution_name = COALESCE(?3, institution_name), \
                 consent_expiration_time = COALESCE(?4, consent_expiration_time), last_successful_update = COALESCE(?5, last_successful_update), \
                 status = ?6, last_error_code = ?7, last_error_message = ?8, updated_at = ?9 WHERE item_id = ?1",
            )
            .bind(item_id)
            .bind(&item.institution_id)
            .bind(&institution_name)
            .bind(&item.consent_expiration_time)
            .bind(&last_update)
            .bind(&status)
            .bind(&last_err_code)
            .bind(&last_err_msg)
            .bind(now_iso())
            .execute(self.pool())
            .await;
        }

        if let Ok(accounts) = api.get_accounts(&access_token).await {
            let _ = self
                .upsert_plaid_accounts(item_id, &accounts.accounts)
                .await;
        }
    }

    pub(crate) async fn load_item(&self, item_id: &str) -> Result<PlaidItemRow, PlaidError> {
        sqlx::query_as::<_, PlaidItemRow>(&format!(
            "SELECT {ITEM_COLS} FROM plaid_items WHERE item_id = ?1"
        ))
        .bind(item_id)
        .fetch_optional(self.pool())
        .await?
        .ok_or_else(|| PlaidError::NotFound(format!("plaid item {item_id}")))
    }

    async fn load_session_row(&self, session_id: &str) -> Result<PlaidLinkSessionRow, PlaidError> {
        sqlx::query_as::<_, PlaidLinkSessionRow>(
            "SELECT id, link_token, kind, environment, item_id, item_ids_json, hosted_link_url, status, status_message, expires_at, finished_at, created_at, updated_at \
             FROM plaid_link_sessions WHERE id = ?1",
        )
        .bind(session_id)
        .fetch_optional(self.pool())
        .await?
        .ok_or_else(|| PlaidError::NotFound(format!("link session {session_id}")))
    }

    async fn session_status_view(
        &self,
        row: &PlaidLinkSessionRow,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let mut item_ids: Vec<String> =
            serde_json::from_str(&row.item_ids_json).unwrap_or_default();
        if item_ids.is_empty() {
            if let Some(iid) = &row.item_id {
                item_ids.push(iid.clone());
            }
        }
        let mut items = Vec::new();
        if row.status == "completed" {
            for iid in item_ids {
                if let Ok(it) = self.load_item(&iid).await {
                    let accounts = self.account_mapping_rows_from_db(&iid, None).await?;
                    items.push(PlaidLinkedItemDiscovery {
                        item_id: iid,
                        institution_name: it.institution_name,
                        accounts,
                    });
                }
            }
        }
        Ok(PlaidLinkSessionStatus {
            session_id: row.id.clone(),
            kind: row.kind.clone(),
            status: row.status.clone(),
            status_message: row.status_message.clone(),
            expires_at: row.expires_at.clone(),
            items,
        })
    }

    // -----------------------------------------------------------------------
    // Account discovery & mapping
    // -----------------------------------------------------------------------

    async fn resolve_item_budget_id(
        &self,
        item_id: &str,
        override_budget: Option<&str>,
    ) -> Result<String, PlaidError> {
        if let Some(b) = override_budget {
            return Ok(b.to_string());
        }
        let linked: Option<String> =
            sqlx::query_scalar("SELECT budget_id FROM accounts WHERE plaid_item_id = ?1 LIMIT 1")
                .bind(item_id)
                .fetch_optional(self.pool())
                .await?;
        if let Some(b) = linked {
            return Ok(b);
        }
        let budget = crate::db::budgets::ensure_default_budget(self.pool())
            .await
            .map_err(|e| PlaidError::InvalidInput(e.to_string()))?;
        Ok(budget.id)
    }

    pub async fn list_account_mapping(
        &self,
        item_id: &str,
        budget_id: Option<&str>,
    ) -> Result<Vec<PlaidAccountMappingRow>, PlaidError> {
        // Best-effort live refresh of Plaid account metadata; fall back to SQLite cache on failure.
        if let Ok(it) = self.load_item(item_id).await {
            if let Ok(tok) = self.access_token_for(&it.environment, item_id) {
                if let Ok(api) = self.client_for_env_str(&it.environment) {
                    if let Ok(resp) = api.get_accounts(&tok).await {
                        self.upsert_plaid_accounts(item_id, &resp.accounts).await?;
                    }
                }
            }
        }
        self.account_mapping_rows_from_db(item_id, budget_id).await
    }

    pub async fn account_mapping_rows_from_db(
        &self,
        item_id: &str,
        budget_id: Option<&str>,
    ) -> Result<Vec<PlaidAccountMappingRow>, PlaidError> {
        let budget_id = self.resolve_item_budget_id(item_id, budget_id).await?;
        let local_rows = sqlx::query(
            "SELECT a.id, a.type, a.name, a.mask, a.include_in_budget, a.plaid_account_id, a.plaid_item_id, \
             COALESCE((SELECT SUM(t.amount_minor) FROM transactions t WHERE t.account_id = a.id AND t.source_deleted_at IS NULL AND t.pending = 0), 0) AS balance_minor \
             FROM accounts a WHERE a.budget_id = ?1 AND a.is_closed = 0 ORDER BY a.sort_order ASC, a.name ASC",
        )
        .bind(&budget_id)
        .fetch_all(self.pool())
        .await?;
        let plaid_rows = sqlx::query(
            "SELECT plaid_account_id, name, official_name, mask, type, subtype, current_balance_minor, available_balance_minor, iso_currency_code, linked_local_account_id, tracking_mode \
             FROM plaid_accounts WHERE item_id = ?1 ORDER BY mask ASC, plaid_account_id ASC",
        )
        .bind(item_id)
        .fetch_all(self.pool())
        .await?;

        let mut out = Vec::new();
        for pr in plaid_rows {
            let paid: String = pr.try_get("plaid_account_id")?;
            let mask: Option<String> = pr.try_get("mask")?;
            let ptype: String = pr
                .try_get::<Option<String>, _>("type")?
                .unwrap_or_else(|| "depository".into());
            let subtype: Option<String> = pr.try_get("subtype")?;
            let tracking_mode: String = pr.try_get("tracking_mode")?;
            let mut linked_local: Option<String> = pr.try_get("linked_local_account_id")?;

            // Resolve existing local account for this Plaid account if linked either way.
            let existing_local = local_rows.iter().find(|lr| {
                lr.try_get::<Option<String>, _>("plaid_account_id")
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(paid.as_str())
            });
            if linked_local.is_none() {
                linked_local = existing_local.and_then(|r| r.try_get::<String, _>("id").ok());
            }
            let local_balance: Option<i64> = linked_local.as_ref().and_then(|lid| {
                local_rows
                    .iter()
                    .find(|lr| lr.try_get::<String, _>("id").ok().as_deref() == Some(lid.as_str()))
                    .and_then(|r| r.try_get::<i64, _>("balance_minor").ok())
            });

            // Duplicate warning: a different Plaid-linked local account matches this mask+type.
            let duplicate_warning = mask.as_deref().filter(|m| m.len() >= 2).is_some_and(|m| {
                local_rows.iter().any(|lr| {
                    let lr_mask = lr.try_get::<Option<String>, _>("mask").ok().flatten();
                    let lr_pa: Option<String> = lr.try_get("plaid_account_id").ok().flatten();
                    lr_mask.as_deref() == Some(m) && lr_pa.as_deref().is_some_and(|p| p != paid)
                })
            });

            let suggested_action;
            let suggested_local;
            if let Some(lid) = &linked_local {
                suggested_action = "link_existing".to_string();
                suggested_local = Some(lid.clone());
            } else if let Some(mask_m) = mask.as_deref().filter(|m| m.len() >= 2) {
                // Unlinked local account with matching mask and compatible type.
                let found = local_rows.iter().find(|lr| {
                    let lr_pa: Option<String> = lr.try_get("plaid_account_id").ok().flatten();
                    let lr_mask = lr.try_get::<Option<String>, _>("mask").ok().flatten();
                    let lr_type = lr.try_get::<String, _>("type").unwrap_or_default();
                    lr_pa.is_none()
                        && lr_mask.as_deref() == Some(mask_m)
                        && plaid_type_compatible(&ptype, &lr_type)
                });
                if let Some(lr) = found {
                    suggested_action = "link_existing".to_string();
                    suggested_local = lr.try_get::<String, _>("id").ok();
                } else {
                    suggested_action = "create_new".to_string();
                    suggested_local = None;
                }
            } else {
                suggested_action = "create_new".to_string();
                suggested_local = None;
            }

            let suggested_account_type = suggested_local
                .as_ref()
                .and_then(|lid| {
                    local_rows
                        .iter()
                        .find(|lr| {
                            lr.try_get::<String, _>("id").ok().as_deref() == Some(lid.as_str())
                        })
                        .and_then(|r| r.try_get::<String, _>("type").ok())
                })
                .unwrap_or_else(|| map_plaid_account_type(&ptype, subtype.as_deref()));

            let suggested_tracking_mode = if tracking_mode == "ignored" {
                if ptype == "loan" {
                    "off_budget".into()
                } else {
                    "budget".into()
                }
            } else {
                tracking_mode.clone()
            };

            out.push(PlaidAccountMappingRow {
                plaid_account_id: paid,
                name: pr.try_get("name")?,
                official_name: pr.try_get("official_name")?,
                mask,
                plaid_type: ptype,
                subtype,
                current_balance_minor: pr.try_get("current_balance_minor")?,
                available_balance_minor: pr.try_get("available_balance_minor")?,
                iso_currency_code: pr.try_get("iso_currency_code")?,
                tracking_mode,
                linked_local_account_id: linked_local,
                local_balance_minor: local_balance,
                suggested_action,
                suggested_local_account_id: suggested_local,
                suggested_account_type,
                suggested_tracking_mode,
                duplicate_warning,
            });
        }
        Ok(out)
    }

    pub async fn confirm_account_mapping(
        &self,
        item_id: &str,
        decisions: Vec<PlaidMappingDecision>,
        budget_id: Option<&str>,
    ) -> Result<PlaidSyncSummary, PlaidError> {
        let budget_id = self.resolve_item_budget_id(item_id, budget_id).await?;
        let mut affected_budgets = BTreeSet::new();
        affected_budgets.insert(budget_id.clone());

        let mut tx = self.pool().begin().await?;
        let mut rec = Recorder::new();
        for d in &decisions {
            let pr = sqlx::query(
                "SELECT plaid_account_id, name, type, subtype, current_balance_minor, tracking_mode FROM plaid_accounts WHERE plaid_account_id = ?1 AND item_id = ?2",
            )
            .bind(&d.plaid_account_id)
            .bind(item_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| PlaidError::InvalidInput(format!("unknown Plaid account {}", d.plaid_account_id)))?;
            let ptype: String = pr
                .try_get::<Option<String>, _>("type")?
                .unwrap_or_else(|| "depository".into());
            let subtype: Option<String> = pr.try_get("subtype")?;
            let plaid_balance: Option<i64> = pr.try_get("current_balance_minor")?;
            let now = now_iso();

            match d.action.as_str() {
                "link_existing" => {
                    let lid = d
                        .local_account_id
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            PlaidError::InvalidInput(format!(
                                "local_account_id required to link {}",
                                d.plaid_account_id
                            ))
                        })?;
                    let local = get_account_tx(&mut tx, &lid)
                        .await?
                        .filter(|a| a.budget_id == budget_id)
                        .ok_or_else(|| {
                            PlaidError::NotFound(format!("local account {lid} in budget"))
                        })?;
                    if let Some(existing_pa) = &local.plaid_account_id {
                        if existing_pa != &d.plaid_account_id {
                            return Err(PlaidError::InvalidInput(format!(
                                "local account {lid} is already linked to another Plaid account"
                            )));
                        }
                    }
                    if !plaid_type_compatible(&ptype, &local.account_type) {
                        return Err(PlaidError::InvalidInput(format!(
                            "Plaid account type '{ptype}' is not compatible with local account type '{}'",
                            local.account_type
                        )));
                    }
                    // Ensure no other local account already points at this plaid_account_id.
                    let conflict: Option<String> = sqlx::query_scalar(
                        "SELECT id FROM accounts WHERE plaid_account_id = ?1 AND id != ?2 LIMIT 1",
                    )
                    .bind(&d.plaid_account_id)
                    .bind(&lid)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if conflict.is_some() {
                        return Err(PlaidError::InvalidInput(
                            "Plaid account is already linked to a different local account".into(),
                        ));
                    }
                    let include_in_budget = match d.tracking_mode.as_deref() {
                        Some("off_budget") => 0i64,
                        Some("budget") => 1i64,
                        _ => local.include_in_budget,
                    };
                    let new_tracking = if include_in_budget == 1 {
                        "budget"
                    } else {
                        "off_budget"
                    };
                    let account_pk = serde_json::json!({ "id": lid });
                    let plaid_pk = serde_json::json!({ "plaid_account_id": d.plaid_account_id });
                    let before_account =
                        fetch_row_by_pk(&mut tx, TableName::Accounts, &account_pk).await?;
                    let before_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    sqlx::query(
                        "UPDATE accounts SET plaid_account_id = ?2, plaid_item_id = ?3, include_in_budget = ?4, \
                         plaid_balance_current_minor = ?5, plaid_balance_updated_at = ?6, updated_at = ?6 WHERE id = ?1",
                    )
                    .bind(&lid)
                    .bind(&d.plaid_account_id)
                    .bind(item_id)
                    .bind(include_in_budget)
                    .bind(plaid_balance)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "UPDATE plaid_accounts SET linked_local_account_id = ?2, tracking_mode = ?3, updated_at = ?4 WHERE plaid_account_id = ?1",
                    )
                    .bind(&d.plaid_account_id)
                    .bind(&lid)
                    .bind(new_tracking)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    let after_account =
                        fetch_row_by_pk(&mut tx, TableName::Accounts, &account_pk).await?;
                    if let (Some(before), Some(after)) = (before_account, after_account) {
                        if before != after {
                            rec.record_update(TableName::Accounts, before, after);
                        }
                    }
                    let after_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    if let (Some(before), Some(after)) = (before_plaid, after_plaid) {
                        if before != after {
                            rec.record_update(TableName::PlaidAccounts, before, after);
                        }
                    }
                    affected_budgets.insert(local.budget_id);
                }
                "create_new" => {
                    let account_type = d
                        .account_type
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| map_plaid_account_type(&ptype, subtype.as_deref()));
                    if !ACCOUNT_TYPES.contains(&account_type.as_str()) {
                        return Err(PlaidError::InvalidInput(format!(
                            "invalid account type {account_type}"
                        )));
                    }
                    if !plaid_type_compatible(&ptype, &account_type) {
                        return Err(PlaidError::InvalidInput(format!(
                            "account type {account_type} incompatible with Plaid type {ptype}"
                        )));
                    }
                    let include_in_budget = match d.tracking_mode.as_deref() {
                        Some("off_budget") => false,
                        _ => account_type != "loan",
                    };
                    let name = pr_name_or_label(&pr, &d.plaid_account_id);
                    let pa_mask: Option<String> = sqlx::query_scalar(
                        "SELECT mask FROM plaid_accounts WHERE plaid_account_id = ?1",
                    )
                    .bind(&d.plaid_account_id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .flatten();
                    let input = CreateAccountInput {
                        budget_id: budget_id.clone(),
                        account_type: account_type.clone(),
                        name,
                        mask: pa_mask,
                        starting_balance_minor: Some(0),
                        starting_balance_date: Some(Utc::now().format("%Y-%m-%d").to_string()),
                        include_in_budget: Some(include_in_budget),
                        sort_order: None,
                    };
                    let acct = create_account_tx(&mut tx, &input, &mut rec).await?;
                    let account_pk = serde_json::json!({ "id": acct.id });
                    let plaid_pk = serde_json::json!({ "plaid_account_id": d.plaid_account_id });
                    let before_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    sqlx::query(
                        "UPDATE accounts SET plaid_account_id = ?2, plaid_item_id = ?3, plaid_balance_current_minor = ?4, plaid_balance_updated_at = ?5, updated_at = ?5 WHERE id = ?1",
                    )
                    .bind(&acct.id)
                    .bind(&d.plaid_account_id)
                    .bind(item_id)
                    .bind(plaid_balance)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    let new_mode = if include_in_budget {
                        "budget"
                    } else {
                        "off_budget"
                    };
                    sqlx::query(
                        "UPDATE plaid_accounts SET linked_local_account_id = ?2, tracking_mode = ?3, updated_at = ?4 WHERE plaid_account_id = ?1",
                    )
                    .bind(&d.plaid_account_id)
                    .bind(&acct.id)
                    .bind(new_mode)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    // create_account_tx recorded the pre-link row snapshot; rewrite it to the final
                    // post-link row so immediate undo sees the row it expects to delete.
                    let final_account =
                        fetch_row_by_pk(&mut tx, TableName::Accounts, &account_pk).await?;
                    if let Some(final_row) = final_account {
                        for op in &mut rec.ops {
                            if let InverseOp::CreateRows {
                                table: TableName::Accounts,
                                rows,
                            } = op
                            {
                                if let Some(r) = rows.iter_mut().find(|r| {
                                    r.get("id").and_then(|v| v.as_str()) == Some(acct.id.as_str())
                                }) {
                                    *r = final_row.clone();
                                }
                            }
                        }
                    }
                    let after_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    if let (Some(before), Some(after)) = (before_plaid, after_plaid) {
                        if before != after {
                            rec.record_update(TableName::PlaidAccounts, before, after);
                        }
                    }
                }
                "ignore" => {
                    // Unlink any local account currently linked to this Plaid account. Snapshot
                    // each affected row individually so undo can restore it exactly.
                    let linked_account_ids: Vec<String> =
                        sqlx::query_scalar("SELECT id FROM accounts WHERE plaid_account_id = ?1")
                            .bind(&d.plaid_account_id)
                            .fetch_all(&mut *tx)
                            .await?;
                    let mut before_accounts = Vec::with_capacity(linked_account_ids.len());
                    for id in &linked_account_ids {
                        let pk = serde_json::json!({ "id": id });
                        before_accounts.push((
                            id.clone(),
                            fetch_row_by_pk(&mut tx, TableName::Accounts, &pk).await?,
                        ));
                    }
                    let plaid_pk = serde_json::json!({ "plaid_account_id": d.plaid_account_id });
                    let before_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    sqlx::query(
                        "UPDATE accounts SET plaid_account_id = NULL, plaid_item_id = NULL, updated_at = ?2 WHERE plaid_account_id = ?1",
                    )
                    .bind(&d.plaid_account_id)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "UPDATE plaid_accounts SET linked_local_account_id = NULL, tracking_mode = 'ignored', updated_at = ?2 WHERE plaid_account_id = ?1",
                    )
                    .bind(&d.plaid_account_id)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    for (id, before) in before_accounts {
                        let pk = serde_json::json!({ "id": id });
                        let after = fetch_row_by_pk(&mut tx, TableName::Accounts, &pk).await?;
                        if let (Some(before), Some(after)) = (before, after) {
                            if before != after {
                                rec.record_update(TableName::Accounts, before, after);
                            }
                        }
                    }
                    let after_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    if let (Some(before), Some(after)) = (before_plaid, after_plaid) {
                        if before != after {
                            rec.record_update(TableName::PlaidAccounts, before, after);
                        }
                    }
                }
                other => {
                    return Err(PlaidError::InvalidInput(format!(
                        "unknown mapping action '{other}'"
                    )));
                }
            }
        }

        finish_budget_mutation_tx(
            &mut tx,
            &budget_id,
            "Update bank account mappings",
            "plaid_sync",
            rec,
        )
        .await?;
        tx.commit().await?;

        // Kick initial sync; failures are recorded on the item and reported via the summary.
        match self.sync_item(item_id).await {
            Ok(summary) => Ok(summary),
            Err(err) => {
                let summary = self.failed_sync_summary(item_id, &err).await;
                tracing::warn!(
                    item_id = %item_id,
                    error_code = ?summary.error_code,
                    error_message = ?summary.error_message,
                    "Plaid initial sync after account mapping failed"
                );
                Ok(summary)
            }
        }
    }

    // -----------------------------------------------------------------------
    // Item listing, sync, force refresh, sandbox tools, disconnect
    // -----------------------------------------------------------------------

    pub async fn list_items(&self) -> Result<Vec<PlaidItemView>, PlaidError> {
        let rows = sqlx::query_as::<_, PlaidItemRow>(&format!(
            "SELECT {ITEM_COLS} FROM plaid_items WHERE status != 'removed' ORDER BY institution_name ASC, created_at ASC"
        ))
        .fetch_all(self.pool())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(self.build_item_view(&r).await?);
        }
        Ok(out)
    }

    async fn build_item_view(&self, r: &PlaidItemRow) -> Result<PlaidItemView, PlaidError> {
        let consent_expires_in_days: Option<i64> = r
            .consent_expiration_time
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| (t.with_timezone(&Utc) - Utc::now()).num_seconds() / 86_400);
        let consent_warning = consent_expires_in_days.is_some_and(|d| d <= 14);

        let pa_rows = sqlx::query(
            "SELECT plaid_account_id, name, mask, type, subtype, current_balance_minor, iso_currency_code, tracking_mode, linked_local_account_id \
             FROM plaid_accounts WHERE item_id = ?1 ORDER BY mask ASC, plaid_account_id ASC",
        )
        .bind(&r.item_id)
        .fetch_all(self.pool())
        .await?;

        let local_accts: Vec<(String, Option<String>, i64)> = {
            let rows = sqlx::query(
                "SELECT a.id, a.plaid_account_id, COALESCE((SELECT SUM(t.amount_minor) FROM transactions t WHERE t.account_id = a.id AND t.source_deleted_at IS NULL AND t.pending = 0), 0) AS bal \
                 FROM accounts a WHERE a.plaid_item_id = ?1 OR a.plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
            )
            .bind(&r.item_id)
            .fetch_all(self.pool())
            .await?;
            rows.into_iter()
                .map(|row| {
                    Ok((
                        row.try_get("id")?,
                        row.try_get("plaid_account_id")?,
                        row.try_get("bal")?,
                    ))
                })
                .collect::<Result<Vec<_>, sqlx::Error>>()?
        };

        let mut accounts = Vec::new();
        let mut linked_ids = HashSet::new();
        for pa in pa_rows {
            let paid: String = pa.try_get("plaid_account_id")?;
            let linked: Option<String> = pa.try_get("linked_local_account_id")?;
            let matched = local_accts.iter().find(|(lid, lpa, _)| {
                linked.as_deref() == Some(lid.as_str()) || lpa.as_deref() == Some(paid.as_str())
            });
            if let Some((lid, _, _)) = matched {
                linked_ids.insert(lid.clone());
            }
            accounts.push(PlaidAccountView {
                plaid_account_id: paid,
                name: pa.try_get("name")?,
                mask: pa.try_get("mask")?,
                plaid_type: pa.try_get::<Option<String>, _>("type")?.unwrap_or_default(),
                subtype: pa.try_get("subtype")?,
                current_balance_minor: pa.try_get("current_balance_minor")?,
                iso_currency_code: pa.try_get("iso_currency_code")?,
                tracking_mode: pa.try_get("tracking_mode")?,
                linked_local_account_id: matched.map(|m| m.0.clone()),
                local_balance_minor: matched.map(|m| m.2),
            });
        }

        let last_sync_summary = self
            .runtime
            .last_summaries
            .lock()
            .ok()
            .and_then(|m| m.get(&r.item_id).cloned());

        Ok(PlaidItemView {
            item_id: r.item_id.clone(),
            environment: r.environment.clone(),
            institution_id: r.institution_id.clone(),
            institution_name: r.institution_name.clone(),
            status: r.status.clone(),
            consent_expiration_time: r.consent_expiration_time.clone(),
            consent_expires_in_days,
            consent_warning,
            last_sync_at: r.last_sync_at.clone(),
            last_successful_update: r.last_successful_update.clone(),
            transactions_update_status: r.transactions_update_status.clone(),
            transactions_cursor_set: r.transactions_cursor.is_some(),
            consecutive_errors: r.consecutive_errors,
            last_error_code: r.last_error_code.clone(),
            last_error_message: r.last_error_message.clone(),
            linked_account_count: linked_ids.len(),
            accounts,
            last_sync_summary,
        })
    }

    async fn failed_sync_summary(&self, item_id: &str, err: &PlaidError) -> PlaidSyncSummary {
        let (status, last_code, last_msg, env_str) = match self.load_item(item_id).await {
            Ok(item) => (
                item.transactions_update_status
                    .unwrap_or_else(|| "NOT_READY".into()),
                item.last_error_code,
                item.last_error_message,
                Some(item.environment),
            ),
            Err(_) => ("NOT_READY".to_string(), None, None, None),
        };
        let error_code = last_code.or_else(|| err.api_error_code().map(str::to_string));
        let raw_message = last_msg
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| err.to_string());
        let mut secret_values: Vec<String> = Vec::new();
        if let Some(env) = env_str
            .as_deref()
            .and_then(|s| PlaidEnvironment::parse(s).ok())
        {
            if let Ok(Some(token)) = self.secrets.get_secret(&access_token_key(env, item_id)) {
                secret_values.push(token);
            }
            if let Ok(Some(secret)) = self.secrets.get_secret(&client_secret_key(env)) {
                secret_values.push(secret);
            }
        }
        let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
        let error_message = sanitize_display_message(&raw_message, &refs);
        PlaidSyncSummary {
            item_id: item_id.to_string(),
            transactions_update_status: status,
            error_code,
            error_message: Some(error_message),
            ..Default::default()
        }
    }

    pub async fn sync_now(
        &self,
        item_id: Option<&str>,
    ) -> Result<Vec<PlaidSyncSummary>, PlaidError> {
        match item_id {
            Some(id) => Ok(vec![self.sync_item(id).await?]),
            None => {
                let items = sqlx::query_as::<_, PlaidItemRow>(&format!(
                    "SELECT {ITEM_COLS} FROM plaid_items WHERE status = 'active' ORDER BY created_at ASC"
                ))
                .fetch_all(self.pool())
                .await?;
                let mut out = Vec::new();
                for it in items {
                    match self.sync_item(&it.item_id).await {
                        Ok(s) => out.push(s),
                        Err(err) => {
                            let summary = self.failed_sync_summary(&it.item_id, &err).await;
                            tracing::warn!(
                                item_id = %it.item_id,
                                error_code = ?summary.error_code,
                                error_message = ?summary.error_message,
                                "Plaid batch sync item failed"
                            );
                            out.push(summary);
                        }
                    }
                    if self.runtime.inter_item_delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(
                            self.runtime.inter_item_delay_ms,
                        ))
                        .await;
                    }
                }
                Ok(out)
            }
        }
    }

    pub async fn force_refresh(&self, item_id: &str) -> Result<String, PlaidError> {
        let item = self.load_item(item_id).await?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        let api = self.client_for_env_str(&item.environment)?;
        let request_id = api.refresh_transactions(&access_token).await?;
        // Kick an immediate cursor sync too (fresh data arrives asynchronously from the bank).
        let _ = self.sync_item(item_id).await;
        Ok(format!(
            "Bank refresh requested{} — Plaid pulls bank updates asynchronously; check Sync again in a few minutes.",
            request_id.map(|r| format!(" (request_id: {r})")).unwrap_or_default()
        ))
    }

    pub async fn disconnect_item(
        &self,
        item_id: &str,
        mode: &str,
    ) -> Result<PlaidDisconnectResult, PlaidError> {
        if !matches!(mode, "keep_history" | "delete_imported_history") {
            return Err(PlaidError::InvalidInput(
                "mode must be keep_history or delete_imported_history".into(),
            ));
        }
        let item = self.load_item(item_id).await?;
        let env = PlaidEnvironment::parse(&item.environment)?;
        let token_key = access_token_key(env, item_id);
        let access_token = self.secrets.get_secret(&token_key)?;

        // Best-effort revoke on Plaid (never block local disconnect on network/token failure).
        let mut revoke_warning: Option<String> = None;
        match &access_token {
            Some(tok) => {
                let api = self.client_for_env_str(&item.environment)?;
                if let Err(e) = api.remove_item(tok).await {
                    revoke_warning = Some(format!(
                        "Plaid /item/remove failed ({}); local connection removed anyway.",
                        sanitize_display_message(&e.to_string(), &[tok.as_str()])
                    ));
                }
            }
            None => {
                revoke_warning = Some(
                    "No local access_token stored; skipped Plaid /item/remove and removed locally."
                        .into(),
                );
            }
        }

        // Collect budget ids affected before unlinking.
        let budget_rows: Vec<(String,)> =
            sqlx::query_as("SELECT DISTINCT budget_id FROM accounts WHERE plaid_item_id = ?1")
                .bind(item_id)
                .fetch_all(self.pool())
                .await?;
        let budget_id = budget_rows
            .first()
            .map(|b| b.0.clone())
            .unwrap_or_else(|| "default".to_string());

        let mut tx = self.pool().begin().await?;
        let mut deleted_count = 0i64;
        let mut undo_batch_id: Option<String> = None;

        // Find local accounts linked to this item (directly or via plaid_accounts).
        let local_accts = sqlx::query(
            "SELECT DISTINCT id, budget_id FROM accounts WHERE plaid_item_id = ?1 OR plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
        )
        .bind(item_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut local_ids = Vec::new();
        let mut budgets = BTreeSet::new();
        for row in local_accts {
            local_ids.push(row.try_get::<String, _>("id")?);
            budgets.insert(row.try_get::<String, _>("budget_id")?);
        }
        if budgets.is_empty() && budget_id != "default" {
            budgets.insert(budget_id.clone());
        }

        let now = now_iso();
        if mode == "delete_imported_history" {
            let mut recs: std::collections::BTreeMap<String, Recorder> =
                std::collections::BTreeMap::new();
            for lid in &local_ids {
                let tx_ids: Vec<String> = sqlx::query_scalar(
                    "SELECT id FROM transactions WHERE account_id = ?1 AND source = 'plaid'",
                )
                .bind(lid)
                .fetch_all(&mut *tx)
                .await?;
                if tx_ids.is_empty() {
                    continue;
                }
                let lid_budget: String =
                    sqlx::query_scalar("SELECT budget_id FROM accounts WHERE id = ?1")
                        .bind(lid)
                        .fetch_one(&mut *tx)
                        .await?;
                let rec = recs.entry(lid_budget).or_default();
                deleted_count += tx_ids.len() as i64;
                let split_rows = fetch_splits_for_txns(&mut tx, &tx_ids).await?;
                if !split_rows.is_empty() {
                    rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
                        table: TableName::TransactionSplits,
                        rows: split_rows,
                    });
                }
                let mut txn_rows = Vec::with_capacity(tx_ids.len());
                for tid in &tx_ids {
                    if let Some(r) = fetch_row_by_pk(
                        &mut tx,
                        TableName::Transactions,
                        &serde_json::json!({"id": tid}),
                    )
                    .await?
                    {
                        txn_rows.push(r);
                    }
                }
                rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
                    table: TableName::Transactions,
                    rows: txn_rows,
                });
                sqlx::query("DELETE FROM transactions WHERE account_id = ?1 AND source = 'plaid'")
                    .bind(lid)
                    .execute(&mut *tx)
                    .await?;
            }
            // Clear bank links on surviving accounts.
            sqlx::query(
                "UPDATE accounts SET plaid_account_id = NULL, plaid_item_id = NULL, plaid_balance_current_minor = NULL, plaid_balance_updated_at = NULL, updated_at = ?2 WHERE plaid_item_id = ?1 OR plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
            )
            .bind(item_id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            // Insert change batch manually for first budget (or one per affected budget with its own rows).
            for (bid, rec) in recs {
                if rec.ops.is_empty() {
                    continue;
                }
                let cb = insert_change_batch(
                    &mut tx,
                    &bid,
                    &format!(
                        "Disconnect bank and delete {} imported transactions",
                        deleted_count
                    ),
                    "plaid_sync",
                    rec,
                    true,
                )
                .await?;
                if undo_batch_id.is_none() {
                    undo_batch_id = cb.map(|c| c.id);
                }
            }
        } else {
            sqlx::query(
                "UPDATE accounts SET plaid_account_id = NULL, plaid_item_id = NULL, plaid_balance_current_minor = NULL, plaid_balance_updated_at = NULL, updated_at = ?2 WHERE plaid_item_id = ?1 OR plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
            )
            .bind(item_id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }

        // Remove plaid_items (cascades plaid_accounts via FK); session link history retained without secrets.
        sqlx::query("DELETE FROM plaid_items WHERE item_id = ?1")
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        self.secrets.delete_secret(&token_key)?;
        if let Ok(mut m) = self.runtime.last_summaries.lock() {
            m.remove(item_id);
        }

        Ok(PlaidDisconnectResult {
            item_id: item_id.to_string(),
            mode: mode.to_string(),
            deleted_transaction_count: deleted_count,
            undo_batch_id,
            warning_if_plaid_remove_failed: revoke_warning,
        })
    }

    pub async fn sandbox_create_test_item(&self) -> Result<PlaidSandboxItemResult, PlaidError> {
        let cfg = self.get_config().await?;
        if cfg.environment != "sandbox" {
            return Err(PlaidError::SandboxOnly);
        }
        if !cfg.configured {
            return Err(PlaidError::NotConfigured("sandbox".into()));
        }
        let env = PlaidEnvironment::Sandbox;
        let api = self.runtime.factory.client_for(env)?;
        let sb = api.sandbox_create_public_token("ins_109508").await?;
        let exch = api.exchange_public_token(&sb.public_token).await?;
        self.secrets
            .set_secret(&access_token_key(env, &exch.item_id), &exch.access_token)?;
        self.register_item(env.as_str(), &exch.item_id, &exch.access_token)
            .await?;
        let accounts = self
            .account_mapping_rows_from_db(&exch.item_id, None)
            .await?;
        Ok(PlaidSandboxItemResult {
            item_id: exch.item_id,
            accounts,
        })
    }

    pub async fn sandbox_reset_login(&self, item_id: &str) -> Result<(), PlaidError> {
        let item = self.load_item(item_id).await?;
        if item.environment != "sandbox" {
            return Err(PlaidError::SandboxOnly);
        }
        let api = self.client_for_env_str(&item.environment)?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        api.sandbox_reset_login(&access_token).await?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Tombstoned ("bank removed") review flows
    // -----------------------------------------------------------------------

    pub async fn list_removed_transactions(
        &self,
        budget_id: &str,
    ) -> Result<Vec<RemovedTransactionView>, PlaidError> {
        let rows = sqlx::query(
            "SELECT t.id, t.budget_id, t.account_id, a.name AS account_name, t.posted_date, t.amount_minor, \
             COALESCE(p.display_name, t.raw_payee) AS payee_name, c.name AS category_name, t.source, t.pending, t.source_deleted_at \
             FROM transactions t \
             JOIN accounts a ON a.id = t.account_id \
             LEFT JOIN payees p ON p.id = t.payee_id \
             LEFT JOIN categories c ON c.id = t.category_id \
             WHERE t.budget_id = ?1 AND t.source_deleted_at IS NOT NULL \
             ORDER BY t.source_deleted_at DESC, t.posted_date DESC LIMIT 500",
        )
        .bind(budget_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok(RemovedTransactionView {
                    id: r.try_get("id")?,
                    budget_id: r.try_get("budget_id")?,
                    account_id: r.try_get("account_id")?,
                    account_name: r.try_get("account_name")?,
                    posted_date: r.try_get("posted_date")?,
                    amount_minor: r.try_get("amount_minor")?,
                    payee_name: r.try_get("payee_name")?,
                    category_name: r.try_get("category_name")?,
                    source: r.try_get("source")?,
                    pending: r.try_get("pending")?,
                    source_deleted_at: r.try_get("source_deleted_at")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(PlaidError::from)
    }

    pub async fn keep_removed_transactions(&self, ids: &[String]) -> Result<i64, PlaidError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut tx = self.pool().begin().await?;
        let mut budgets = BTreeSet::new();
        let mut count = 0i64;
        for id in ids {
            let bid: Option<String> = sqlx::query_scalar(
                "SELECT budget_id FROM transactions WHERE id = ?1 AND source_deleted_at IS NOT NULL",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(bid) = bid {
                sqlx::query("UPDATE transactions SET source_deleted_at = NULL, updated_at = ?2 WHERE id = ?1")
                    .bind(id)
                    .bind(now_iso())
                    .execute(&mut *tx)
                    .await?;
                budgets.insert(bid);
                count += 1;
            }
        }
        tx.commit().await?;
        Ok(count)
    }

    pub async fn confirm_remove_transactions(
        &self,
        budget_id: &str,
        ids: &[String],
    ) -> Result<ConfirmRemoveResult, PlaidError> {
        if ids.is_empty() {
            return Ok(ConfirmRemoveResult {
                deleted_transaction_count: 0,
                undo_batch_id: None,
            });
        }
        let mut tx = self.pool().begin().await?;
        let mut rec = Recorder::new();
        let mut deleted = 0i64;
        let mut txn_rows = Vec::new();
        for id in ids {
            let pk = serde_json::json!({"id": id});
            if let Some(row) = fetch_row_by_pk(&mut tx, TableName::Transactions, &pk).await? {
                if row.get("budget_id").and_then(|v| v.as_str()) != Some(budget_id) {
                    continue;
                }
                txn_rows.push(row);
                deleted += 1;
            }
        }
        if deleted == 0 {
            tx.commit().await?;
            return Ok(ConfirmRemoveResult {
                deleted_transaction_count: 0,
                undo_batch_id: None,
            });
        }
        let split_rows = fetch_splits_for_txns(&mut tx, ids).await?;
        // Record deletes so undo re-inserts transactions (depth 2) before splits (depth 3).
        if !split_rows.is_empty() {
            rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
                table: TableName::TransactionSplits,
                rows: split_rows,
            });
        }
        rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
            table: TableName::Transactions,
            rows: txn_rows,
        });

        for id in ids {
            sqlx::query("DELETE FROM transactions WHERE id = ?1 AND budget_id = ?2")
                .bind(id)
                .bind(budget_id)
                .execute(&mut *tx)
                .await?;
        }
        let cb = finish_budget_mutation_tx(
            &mut tx,
            budget_id,
            &format!("Remove {deleted} bank-deleted transactions"),
            "user",
            rec,
        )
        .await?;
        tx.commit().await?;
        Ok(ConfirmRemoveResult {
            deleted_transaction_count: deleted,
            undo_batch_id: cb.map(|c| c.id),
        })
    }

    // -----------------------------------------------------------------------
    // PFC -> category mappings & recurring enrichment
    // -----------------------------------------------------------------------

    pub async fn list_pfc_mappings(
        &self,
        budget_id: &str,
    ) -> Result<PlaidPfcMappingsOverview, PlaidError> {
        let mappings_rows = sqlx::query(
            "SELECT m.pfc_primary, m.pfc_detailed, c.id AS category_id, c.name AS category_name, m.source, m.updated_at \
             FROM plaid_category_mappings m LEFT JOIN categories c ON c.id = m.category_id AND c.budget_id = ?1 \
             ORDER BY m.pfc_primary ASC, m.pfc_detailed ASC",
        )
        .bind(budget_id)
        .fetch_all(self.pool())
        .await?;
        let mut mappings = Vec::new();
        for r in mappings_rows {
            mappings.push(PfcMappingView {
                pfc_primary: r.try_get("pfc_primary")?,
                pfc_detailed: r.try_get("pfc_detailed")?,
                category_id: r.try_get("category_id")?,
                category_name: r.try_get("category_name")?,
                source: r.try_get("source")?,
                updated_at: r.try_get("updated_at")?,
            });
        }

        let seen_rows = sqlx::query(
            "SELECT t.plaid_pfc_primary AS p, COALESCE(t.plaid_pfc_detailed, '') AS d, COUNT(*) AS cnt, \
             (SELECT m.category_id FROM plaid_category_mappings m WHERE m.pfc_primary = t.plaid_pfc_primary AND m.pfc_detailed = COALESCE(t.plaid_pfc_detailed, '') \
               AND EXISTS (SELECT 1 FROM categories cc WHERE cc.id = m.category_id AND cc.budget_id = ?1) LIMIT 1) AS mapped_cat \
             FROM transactions t WHERE t.budget_id = ?1 AND t.plaid_pfc_primary IS NOT NULL AND t.source_deleted_at IS NULL \
             GROUP BY p, d ORDER BY cnt DESC LIMIT 60",
        )
        .bind(budget_id)
        .fetch_all(self.pool())
        .await?;
        let mut seen_pairs = Vec::new();
        for r in seen_rows {
            seen_pairs.push(PfcSeenPairView {
                pfc_primary: r.try_get("p")?,
                pfc_detailed: r.try_get("d")?,
                transaction_count: r.try_get("cnt")?,
                mapped_category_id: r.try_get("mapped_cat")?,
            });
        }
        Ok(PlaidPfcMappingsOverview {
            mappings,
            seen_pairs,
        })
    }

    pub async fn set_pfc_mapping(
        &self,
        pfc_primary: &str,
        pfc_detailed: Option<&str>,
        category_id: &str,
    ) -> Result<(), PlaidError> {
        if pfc_primary.trim().is_empty() || pfc_primary.chars().count() > 100 {
            return Err(PlaidError::InvalidInput("invalid PFC primary".into()));
        }
        let cat_exists: Option<(String,)> =
            sqlx::query_as("SELECT id FROM categories WHERE id = ?1")
                .bind(category_id)
                .fetch_optional(self.pool())
                .await?;
        if cat_exists.is_none() {
            return Err(PlaidError::InvalidInput(
                "category_id does not exist".into(),
            ));
        }
        sqlx::query(
            "INSERT INTO plaid_category_mappings (pfc_primary, pfc_detailed, category_id, source, updated_at) \
             VALUES (?1, ?2, ?3, 'user', ?4) \
             ON CONFLICT(pfc_primary, pfc_detailed) DO UPDATE SET category_id = excluded.category_id, source = 'user', updated_at = excluded.updated_at",
        )
        .bind(pfc_primary.trim())
        .bind(pfc_detailed.unwrap_or(""))
        .bind(category_id)
        .bind(now_iso())
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn delete_pfc_mapping(
        &self,
        pfc_primary: &str,
        pfc_detailed: Option<&str>,
    ) -> Result<(), PlaidError> {
        sqlx::query(
            "DELETE FROM plaid_category_mappings WHERE pfc_primary = ?1 AND pfc_detailed = ?2",
        )
        .bind(pfc_primary)
        .bind(pfc_detailed.unwrap_or(""))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn learn_from_categorization(
        &self,
        transaction_id: &str,
    ) -> Result<bool, PlaidError> {
        let mut tx = self.pool().begin().await?;
        let learned = learn_pfc_from_transaction_tx(&mut tx, transaction_id).await?;
        tx.commit().await?;
        Ok(learned)
    }

    pub async fn get_plaid_recurring_preview(
        &self,
        item_id: &str,
    ) -> Result<PlaidRecurringPreview, PlaidError> {
        let use_recurring: i64 =
            sqlx::query_scalar("SELECT use_plaid_recurring FROM plaid_settings WHERE id = 1")
                .fetch_one(self.pool())
                .await?;
        if use_recurring != 1 {
            return Err(PlaidError::InvalidInput(
                "Enable 'Plaid recurring enrichment' in Plaid settings first (may incur per-item fees)."
                    .into(),
            ));
        }
        let item = self.load_item(item_id).await?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        let api = self.client_for_env_str(&item.environment)?;
        let resp = api.recurring_get(&access_token).await?;
        let mut streams = Vec::new();
        for s in resp
            .outflows
            .into_iter()
            .map(|s| (s, "outflow"))
            .chain(resp.inflows.into_iter().map(|s| (s, "inflow")))
        {
            let (stream, kind) = s;
            let raw_minor = stream
                .average_amount
                .as_ref()
                .and_then(|m| m.amount.as_ref())
                .and_then(|n| balance_number_to_minor(n, false));
            let avg_minor = raw_minor.map(|v| if kind == "outflow" { v.abs() } else { -v.abs() });
            streams.push(PlaidRecurringStreamView {
                name: stream
                    .merchant_name
                    .or(stream.description)
                    .unwrap_or_else(|| "Unknown".into()),
                kind: kind.to_string(),
                frequency: stream.frequency,
                average_amount_minor: avg_minor,
                last_date: stream.last_date,
                next_date: stream.next_date,
                is_active: stream.is_active,
            });
        }
        Ok(PlaidRecurringPreview {
            item_id: item_id.to_string(),
            note: "Plaid recurring enrichment preview is read-only and never auto-creates local transactions."
                .into(),
            streams,
        })
    }

    pub async fn run_due_sync_pass(&self) -> Result<Vec<PlaidSyncSummary>, PlaidError> {
        let cfg = self.get_config().await?;
        if !cfg.auto_sync_enabled || !cfg.configured {
            return Ok(Vec::new());
        }
        sqlx::query("UPDATE plaid_settings SET last_auto_sync_at = ?1 WHERE id = 1")
            .bind(now_iso())
            .execute(self.pool())
            .await?;

        let now = Utc::now();
        let items = sqlx::query_as::<_, PlaidItemRow>(&format!(
            "SELECT {ITEM_COLS} FROM plaid_items WHERE status = 'active' AND environment = ?1 ORDER BY created_at ASC"
        ))
        .bind(&cfg.environment)
        .fetch_all(self.pool())
        .await?;

        let mut out = Vec::new();
        for it in items {
            let due = it
                .last_sync_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| {
                    now.signed_duration_since(t.with_timezone(&Utc))
                        >= ChronoDuration::minutes(cfg.sync_interval_minutes)
                })
                .unwrap_or(true);
            if !due {
                continue;
            }
            match self.sync_item(&it.item_id).await {
                Ok(s) => out.push(s),
                Err(err) => {
                    let summary = self.failed_sync_summary(&it.item_id, &err).await;
                    tracing::warn!(
                        item_id = %it.item_id,
                        error_code = ?summary.error_code,
                        error_message = ?summary.error_message,
                        "Plaid scheduled sync item failed"
                    );
                    out.push(summary);
                }
            }
            if self.runtime.inter_item_delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(
                    self.runtime.inter_item_delay_ms,
                ))
                .await;
            }
        }
        Ok(out)
    }

    pub async fn resume_waiting_link_sessions(&self) -> usize {
        // Sessions created or active in the last 6 hours (Plaid retains public_token 6h post-completion).
        let cutoff = (Utc::now() - ChronoDuration::hours(6)).to_rfc3339();
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM plaid_link_sessions WHERE status = 'waiting' AND created_at >= ?1",
        )
        .bind(&cutoff)
        .fetch_all(self.pool())
        .await
        .unwrap_or_default();
        let n = rows.len();
        for (sid,) in rows {
            self.spawn_session_poller(sid);
        }
        n
    }
}

pub fn row_status_finished(resp: &LinkTokenGetResponse) -> Option<&LinkSessionInfo> {
    resp.link_sessions.iter().rfind(|s| s.finished_at.is_some())
}

fn last4_of(s: &str) -> Option<String> {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let start = chars.len().saturating_sub(4);
    Some(chars[start..].iter().collect())
}

fn pr_name_or_label(pr: &sqlx::sqlite::SqliteRow, paid: &str) -> String {
    pr.try_get::<Option<String>, _>("name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            pr.try_get::<Option<String>, _>("subtype")
                .ok()
                .flatten()
                .map(|s| format!("Plaid {}", s))
        })
        .unwrap_or_else(|| format!("Plaid Account {}", &paid[..paid.len().min(8)]))
}

/// Learn a user's category assignment on a Plaid-imported row into explicit PFC mappings.
pub async fn learn_pfc_from_transaction_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    transaction_id: &str,
) -> Result<bool, PlaidError> {
    let enabled: i64 =
        sqlx::query_scalar("SELECT learn_pfc_mappings FROM plaid_settings WHERE id = 1")
            .fetch_one(&mut **tx)
            .await?;
    if enabled != 1 {
        return Ok(false);
    }
    let row = sqlx::query(
        "SELECT source, category_id, plaid_pfc_primary, COALESCE(plaid_pfc_detailed, '') AS pfc_d \
         FROM transactions WHERE id = ?1 AND source = 'plaid' AND category_id IS NOT NULL AND plaid_pfc_primary IS NOT NULL",
    )
    .bind(transaction_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(r) = row else { return Ok(false) };
    let category_id: String = r.try_get("category_id")?;
    let pfc_primary: String = r.try_get("plaid_pfc_primary")?;
    let pfc_detailed: String = r.try_get("pfc_d")?;
    // Never learn CC payment categories into generic mappings.
    let is_ccp: i64 =
        sqlx::query_scalar("SELECT is_credit_card_payment FROM categories WHERE id = ?1")
            .bind(&category_id)
            .fetch_one(&mut **tx)
            .await?;
    if is_ccp == 1 {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO plaid_category_mappings (pfc_primary, pfc_detailed, category_id, source, updated_at) \
         VALUES (?1, ?2, ?3, 'user', ?4) \
         ON CONFLICT(pfc_primary, pfc_detailed) DO UPDATE SET category_id = excluded.category_id, source = 'user', updated_at = excluded.updated_at",
    )
    .bind(pfc_primary)
    .bind(pfc_detailed)
    .bind(category_id)
    .bind(now_iso())
    .execute(&mut **tx)
    .await?;
    Ok(true)
}

impl From<DbError> for PlaidError {
    fn from(e: DbError) -> Self {
        PlaidError::InvalidInput(e.to_string())
    }
}
