use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use sqlx::{Row, SqlitePool};
use tokio_util::sync::CancellationToken;

use crate::connectors::http::{
    sanitize_display_message, BrowserOpener, RetryPolicy, SystemBrowserOpener,
};
use crate::connectors::sync::{run_due_pass, sync_due};
use crate::db::undo::{
    fetch_row_by_pk, fetch_splits_for_txns, finish_budget_mutation_tx, InverseOp, Recorder,
    TableName,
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
    PlaidClientFactory, PlaidCredentials, StorePlaidCredentials,
};
use super::error::PlaidError;
use super::types::*;
use super::{access_token_key, client_secret_key, PlaidEnvironment};

mod link;
mod pfc;
mod recurring;
mod removed;
mod sandbox;

pub use link::row_status_finished;
pub use pfc::learn_pfc_from_transaction_tx;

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
        let mut local_pairs: Vec<(String, String)> = Vec::new();
        for row in local_accts {
            local_pairs.push((
                row.try_get::<String, _>("id")?,
                row.try_get::<String, _>("budget_id")?,
            ));
        }

        let now = now_iso();
        if mode == "delete_imported_history" {
            let (deleted, batch_id) = crate::connectors::disconnect::delete_source_history_tx(
                &mut tx,
                &local_pairs,
                "plaid",
                "Disconnect bank and delete {count} imported transactions",
                "plaid_sync",
            )
            .await?;
            deleted_count = deleted;
            undo_batch_id = batch_id;
        }
        // Clear bank links on surviving accounts.
        sqlx::query(
            "UPDATE accounts SET plaid_account_id = NULL, plaid_item_id = NULL, plaid_balance_current_minor = NULL, plaid_balance_updated_at = NULL, updated_at = ?2 WHERE plaid_item_id = ?1 OR plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
        )
        .bind(item_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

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
        let interval_secs = cfg.sync_interval_minutes * 60;
        let items = sqlx::query_as::<_, PlaidItemRow>(&format!(
            "SELECT {ITEM_COLS} FROM plaid_items WHERE status = 'active' AND environment = ?1 ORDER BY created_at ASC"
        ))
        .bind(&cfg.environment)
        .fetch_all(self.pool())
        .await?;

        let due: Vec<String> = items
            .into_iter()
            .filter(|it| sync_due(it.last_sync_at.as_deref(), now, interval_secs))
            .map(|it| it.item_id)
            .collect();
        let svc = self.clone();
        let out = run_due_pass(
            due,
            std::time::Duration::from_millis(self.runtime.inter_item_delay_ms),
            move |item_id| {
                let svc = svc.clone();
                async move {
                    match svc.sync_item(&item_id).await {
                        Ok(s) => Some(s),
                        Err(err) => {
                            let summary = svc.failed_sync_summary(&item_id, &err).await;
                            tracing::warn!(
                                item_id = %item_id,
                                error_code = ?summary.error_code,
                                error_message = ?summary.error_message,
                                "Plaid scheduled sync item failed"
                            );
                            Some(summary)
                        }
                    }
                }
            },
        )
        .await;
        Ok(out)
    }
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
impl From<DbError> for PlaidError {
    fn from(e: DbError) -> Self {
        PlaidError::InvalidInput(e.to_string())
    }
}
