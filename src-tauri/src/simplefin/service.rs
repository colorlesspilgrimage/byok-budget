use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use sqlx::{Row, SqlitePool};

use crate::connectors::http::{BrowserOpener, RecordingBrowserOpener, SystemBrowserOpener};
use crate::db::undo::Recorder;
use crate::db::Db;
use crate::jobs::JobRunner;
use crate::ledger::accounts::{create_account_tx, get_account_tx, ACCOUNT_TYPES};
use crate::ledger::models::CreateAccountInput;
use crate::ledger::{decimal_cents_rounded, new_id, now_iso};
use crate::secrets::SecretStore;

use super::client::HttpSimplefinApi;
use super::error::SimplefinError;
use super::types::*;

pub fn access_url_key(connection_id: &str) -> String {
    format!("simplefin:connection:{connection_id}:access_url")
}

#[derive(Clone)]
pub struct SimplefinRuntime {
    pub api: Arc<dyn super::client::SimplefinApi>,
    pub opener: Arc<dyn BrowserOpener>,
    pub inflight_syncs: Arc<Mutex<std::collections::HashSet<String>>>,
    pub last_summaries: Arc<Mutex<HashMap<String, SimplefinSyncSummary>>>,
}

impl SimplefinRuntime {
    pub fn production() -> Self {
        Self {
            api: Arc::new(HttpSimplefinApi::production()),
            opener: Arc::new(SystemBrowserOpener),
            inflight_syncs: Arc::new(Mutex::new(std::collections::HashSet::new())),
            last_summaries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn with_api(api: Arc<dyn super::client::SimplefinApi>) -> Self {
        Self {
            api,
            opener: Arc::new(RecordingBrowserOpener::new()),
            inflight_syncs: Arc::new(Mutex::new(std::collections::HashSet::new())),
            last_summaries: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SimplefinConnectionRow {
    pub connection_id: String,
    pub label: String,
    pub server_origin: String,
    pub status: String,
    pub last_sync_at: Option<String>,
    pub last_successful_update: Option<String>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
    pub consecutive_errors: i64,
    pub created_at: String,
    pub updated_at: String,
}

pub const CONNECTION_COLS: &str = "connection_id, label, server_origin, status, last_sync_at, last_successful_update, last_error_code, last_error_message, consecutive_errors, created_at, updated_at";

#[derive(Clone)]
pub struct SimplefinService {
    pub db: Db,
    pub secrets: Arc<dyn SecretStore>,
    pub runtime: SimplefinRuntime,
    pub jobs: Option<JobRunner>,
}

pub fn suggest_account_type(name: &str) -> String {
    let lower = name.to_lowercase();
    if lower.contains("credit")
        || lower.contains("card")
        || lower.contains("visa")
        || lower.contains("mastercard")
    {
        "credit_card".to_string()
    } else if lower.contains("saving") {
        "savings".to_string()
    } else if lower.contains("loan") || lower.contains("mortgage") || lower.contains("auto") {
        "loan".to_string()
    } else {
        "checking".to_string()
    }
}

pub fn institution_for_account(acct: &SfinAccount, set: &AccountSet) -> Option<String> {
    if let Some(conn) = set.connection_for_account(acct) {
        if let Some(n) = conn
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(n.to_string());
        }
        if let Some(n) = conn
            .org_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(n.to_string());
        }
    }
    acct.conn_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn institution_name_for_set(set: &AccountSet, fallback_host: &str) -> String {
    for a in &set.accounts {
        if let Some(name) = institution_for_account(a, set) {
            return name;
        }
    }
    for c in &set.connections {
        if let Some(n) = c
            .name
            .as_deref()
            .or(c.org_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return n.to_string();
        }
    }
    fallback_host.to_string()
}

pub(crate) async fn upsert_accounts_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    connection_id: &str,
    set: &AccountSet,
) -> Result<(), SimplefinError> {
    let now = now_iso();
    for a in &set.accounts {
        let balance_minor = a.balance.and_then(decimal_cents_rounded);
        let available_minor = a.available_balance.and_then(decimal_cents_rounded);
        let inst = institution_for_account(a, set);
        sqlx::query(
            "INSERT INTO simplefin_accounts \
             (connection_id, simplefin_account_id, institution_name, name, currency, balance_minor, \
              available_balance_minor, balance_date, tracking_mode, linked_local_account_id, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'budget', NULL, ?9) \
             ON CONFLICT(connection_id, simplefin_account_id) DO UPDATE SET \
              institution_name = COALESCE(excluded.institution_name, simplefin_accounts.institution_name), \
              name = COALESCE(excluded.name, simplefin_accounts.name), \
              currency = COALESCE(excluded.currency, simplefin_accounts.currency), \
              balance_minor = excluded.balance_minor, \
              available_balance_minor = excluded.available_balance_minor, \
              balance_date = excluded.balance_date, \
              updated_at = excluded.updated_at",
        )
        .bind(connection_id)
        .bind(&a.id)
        .bind(&inst)
        .bind(&a.name)
        .bind(&a.currency)
        .bind(balance_minor)
        .bind(available_minor)
        .bind(a.balance_date)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Cheap clone; all methods take `&self` and never hold a DB tx across HTTP.
impl SimplefinService {
    pub fn from_parts(
        db: Db,
        secrets: Arc<dyn SecretStore>,
        runtime: SimplefinRuntime,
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

    pub async fn load_connection(
        &self,
        connection_id: &str,
    ) -> Result<SimplefinConnectionRow, SimplefinError> {
        sqlx::query_as::<_, SimplefinConnectionRow>(&format!(
            "SELECT {CONNECTION_COLS} FROM simplefin_connections WHERE connection_id = ?1"
        ))
        .bind(connection_id)
        .fetch_optional(self.pool())
        .await?
        .ok_or_else(|| SimplefinError::NotFound(format!("SimpleFIN connection {connection_id}")))
    }

    // -----------------------------------------------------------------------
    // Configuration
    // -----------------------------------------------------------------------

    pub async fn get_config(&self) -> Result<SimplefinConfigView, SimplefinError> {
        let row = sqlx::query(
            "SELECT history_days, include_pending, auto_sync_enabled, sync_interval_minutes \
             FROM simplefin_settings WHERE id = 1",
        )
        .fetch_one(self.pool())
        .await?;
        Ok(SimplefinConfigView {
            history_days: row.try_get("history_days")?,
            include_pending: row.try_get::<i64, _>("include_pending")? != 0,
            auto_sync_enabled: row.try_get::<i64, _>("auto_sync_enabled")? != 0,
            sync_interval_minutes: row.try_get("sync_interval_minutes")?,
        })
    }

    pub async fn save_config(
        &self,
        patch: SimplefinConfigPatch,
    ) -> Result<SimplefinConfigView, SimplefinError> {
        if let Some(d) = patch.history_days {
            if !(1..=90).contains(&d) {
                return Err(SimplefinError::InvalidInput(
                    "history_days must be between 1 and 90 (SimpleFIN Bridge caps request windows at 90 days)"
                        .to_string(),
                ));
            }
        }
        if let Some(m) = patch.sync_interval_minutes {
            if m < 60 {
                return Err(SimplefinError::InvalidInput(
                    "sync_interval_minutes must be at least 60 to respect SimpleFIN Bridge's ~24 requests/day budget"
                        .to_string(),
                ));
            }
        }
        let current = self.get_config().await?;
        let history_days = patch.history_days.unwrap_or(current.history_days);
        let include_pending = patch.include_pending.unwrap_or(current.include_pending);
        let auto_sync_enabled = patch.auto_sync_enabled.unwrap_or(current.auto_sync_enabled);
        let sync_interval_minutes = patch
            .sync_interval_minutes
            .unwrap_or(current.sync_interval_minutes);
        sqlx::query(
            "UPDATE simplefin_settings SET history_days = ?1, include_pending = ?2, \
             auto_sync_enabled = ?3, sync_interval_minutes = ?4, updated_at = ?5 WHERE id = 1",
        )
        .bind(history_days)
        .bind(i64::from(include_pending))
        .bind(i64::from(auto_sync_enabled))
        .bind(sync_interval_minutes)
        .bind(now_iso())
        .execute(self.pool())
        .await?;
        self.get_config().await
    }

    // -----------------------------------------------------------------------
    // Connect / reconnect
    // -----------------------------------------------------------------------

    pub async fn connect_token(
        &self,
        token: &str,
        budget_id: Option<&str>,
    ) -> Result<SimplefinConnectResult, SimplefinError> {
        if let Some(bid) = budget_id {
            let exists: Option<String> = sqlx::query_scalar("SELECT id FROM budgets WHERE id = ?1")
                .bind(bid)
                .fetch_optional(self.pool())
                .await?;
            if exists.is_none() {
                return Err(SimplefinError::NotFound(format!("budget {bid}")));
            }
        }
        let claim_url = super::client::decode_setup_token_raw(token)?;
        let access_url = self
            .runtime
            .api
            .claim_access_url(claim_url.as_str())
            .await?;
        let parsed = url::Url::parse(access_url.trim()).map_err(|_| {
            SimplefinError::InvalidInput("SimpleFIN returned an invalid Access URL".to_string())
        })?;
        let server_origin = parsed.origin().ascii_serialization();
        let host = parsed
            .host_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("SimpleFIN")
            .to_string();

        let cfg = self.get_config().await?;
        let start_date = Utc::now().timestamp() - cfg.history_days.saturating_mul(86_400);
        let set = self
            .runtime
            .api
            .get_accounts(&access_url, start_date, cfg.include_pending)
            .await?;
        if let Some(auth_err) = set.auth_error() {
            let msg = if auth_err.msg.trim().is_empty() {
                "SimpleFIN connection requires re-authentication".to_string()
            } else {
                auth_err.msg.clone()
            };
            return Err(SimplefinError::NeedsReauth(
                crate::connectors::http::sanitize_display_message(&msg, &[access_url.as_str()]),
            ));
        }
        let institution_name = institution_name_for_set(&set, &host);
        let account_count = set.accounts.len() as i64;

        // Reuse an existing connection when the same Access URL is already stored for an origin.
        let existing: Vec<(String,)> = sqlx::query_as(
            "SELECT connection_id FROM simplefin_connections WHERE server_origin = ?1",
        )
        .bind(&server_origin)
        .fetch_all(self.pool())
        .await?;
        for (cid,) in existing {
            let stored = self.secrets.get_secret(&access_url_key(&cid))?;
            if stored.as_deref().map(str::trim) == Some(access_url.trim()) {
                let mut tx = self.pool().begin().await?;
                upsert_accounts_tx(&mut tx, &cid, &set).await?;
                tx.commit().await?;
                return Ok(SimplefinConnectResult {
                    connection_id: cid,
                    institution_name,
                    account_count,
                });
            }
        }

        let connection_id = new_id();
        let key = access_url_key(&connection_id);
        self.secrets.set_secret(&key, access_url.trim())?;
        let insert_result: Result<(), SimplefinError> = async {
            let mut tx = self.pool().begin().await?;
            let now = now_iso();
            let label = if host.trim().is_empty() {
                institution_name.clone()
            } else {
                host.clone()
            };
            sqlx::query(
                "INSERT INTO simplefin_connections \
                 (connection_id, label, server_origin, status, consecutive_errors, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'active', 0, ?4, ?4)",
            )
            .bind(&connection_id)
            .bind(&label)
            .bind(&server_origin)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            upsert_accounts_tx(&mut tx, &connection_id, &set).await?;
            tx.commit().await?;
            Ok(())
        }
        .await;
        if let Err(e) = insert_result {
            let _ = self.secrets.delete_secret(&key);
            return Err(e);
        }
        Ok(SimplefinConnectResult {
            connection_id,
            institution_name,
            account_count,
        })
    }

    pub async fn reconnect_token(
        &self,
        connection_id: &str,
        token: &str,
    ) -> Result<SimplefinSyncSummary, SimplefinError> {
        let conn = self.load_connection(connection_id).await?;
        let claim_url = super::client::decode_setup_token_raw(token)?;
        let access_url = self
            .runtime
            .api
            .claim_access_url(claim_url.as_str())
            .await?;
        let parsed = url::Url::parse(access_url.trim()).map_err(|_| {
            SimplefinError::InvalidInput("SimpleFIN returned an invalid Access URL".to_string())
        })?;
        let server_origin = parsed.origin().ascii_serialization();
        let key = access_url_key(connection_id);
        let old_secret = self.secrets.get_secret(&key)?;
        self.secrets.set_secret(&key, access_url.trim())?;
        let now = now_iso();
        let update_result = sqlx::query(
            "UPDATE simplefin_connections SET server_origin = ?2, status = 'active', \
             last_error_code = NULL, last_error_message = NULL, consecutive_errors = 0, \
             updated_at = ?3 WHERE connection_id = ?1",
        )
        .bind(connection_id)
        .bind(&server_origin)
        .bind(&now)
        .execute(self.pool())
        .await;
        if let Err(e) = update_result {
            // Restore previous credential so a failed DB write never loses the working connection.
            match old_secret {
                Some(old) => {
                    let _ = self.secrets.set_secret(&key, &old);
                }
                None => {
                    let _ = self.secrets.delete_secret(&key);
                }
            }
            return Err(SimplefinError::Database(e));
        }
        let _ = conn;
        self.sync_connection(connection_id).await
    }

    // -----------------------------------------------------------------------
    // Listing & account mapping
    // -----------------------------------------------------------------------

    pub async fn list_connections(&self) -> Result<Vec<SimplefinConnectionView>, SimplefinError> {
        let rows = sqlx::query_as::<_, SimplefinConnectionRow>(&format!(
            "SELECT {CONNECTION_COLS} FROM simplefin_connections WHERE status != 'removed' \
             ORDER BY created_at ASC"
        ))
        .fetch_all(self.pool())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let account_rows = sqlx::query(
                "SELECT simplefin_account_id, name, institution_name, currency, balance_minor, \
                 available_balance_minor, tracking_mode, linked_local_account_id \
                 FROM simplefin_accounts WHERE connection_id = ?1 \
                 ORDER BY simplefin_account_id ASC",
            )
            .bind(&r.connection_id)
            .fetch_all(self.pool())
            .await?;
            let mut accounts = Vec::new();
            let mut linked_count = 0i64;
            for ar in account_rows {
                let linked: Option<String> = ar.try_get("linked_local_account_id")?;
                let local_balance = match &linked {
                    Some(lid) => {
                        let sum: Option<i64> = sqlx::query_scalar(
                            "SELECT SUM(amount_minor) FROM transactions \
                             WHERE account_id = ?1 AND source_deleted_at IS NULL AND pending = 0",
                        )
                        .bind(lid)
                        .fetch_one(self.pool())
                        .await?;
                        Some(sum.unwrap_or(0))
                    }
                    None => None,
                };
                if linked.is_some() {
                    linked_count += 1;
                }
                accounts.push(SimplefinAccountView {
                    simplefin_account_id: ar.try_get("simplefin_account_id")?,
                    name: ar.try_get("name")?,
                    institution_name: ar.try_get("institution_name")?,
                    currency: ar.try_get("currency")?,
                    balance_minor: ar.try_get("balance_minor")?,
                    available_balance_minor: ar.try_get("available_balance_minor")?,
                    tracking_mode: ar.try_get("tracking_mode")?,
                    linked_local_account_id: linked,
                    local_balance_minor: local_balance,
                });
            }
            let last_summary = self
                .runtime
                .last_summaries
                .lock()
                .ok()
                .and_then(|m| m.get(&r.connection_id).cloned());
            out.push(SimplefinConnectionView {
                connection_id: r.connection_id,
                label: r.label,
                status: r.status,
                last_sync_at: r.last_sync_at,
                last_error_code: r.last_error_code,
                last_error_message: r.last_error_message,
                consecutive_errors: r.consecutive_errors,
                linked_account_count: linked_count,
                accounts,
                last_sync_summary: last_summary,
            });
        }
        Ok(out)
    }

    async fn resolve_budget_id(
        &self,
        connection_id: &str,
        override_budget: Option<&str>,
    ) -> Result<String, SimplefinError> {
        if let Some(b) = override_budget {
            let exists: Option<String> = sqlx::query_scalar("SELECT id FROM budgets WHERE id = ?1")
                .bind(b)
                .fetch_optional(self.pool())
                .await?;
            if exists.is_none() {
                return Err(SimplefinError::NotFound(format!("budget {b}")));
            }
            return Ok(b.to_string());
        }
        let linked: Option<String> = sqlx::query_scalar(
            "SELECT a.budget_id FROM simplefin_accounts sa \
             JOIN accounts a ON a.id = sa.linked_local_account_id \
             WHERE sa.connection_id = ?1 LIMIT 1",
        )
        .bind(connection_id)
        .fetch_optional(self.pool())
        .await?;
        if let Some(b) = linked {
            return Ok(b);
        }
        let budget = crate::db::budgets::ensure_default_budget(self.pool())
            .await
            .map_err(|e| SimplefinError::InvalidInput(e.to_string()))?;
        Ok(budget.id)
    }

    pub async fn list_account_mapping(
        &self,
        connection_id: &str,
        budget_id: Option<&str>,
    ) -> Result<Vec<SimplefinAccountMappingRow>, SimplefinError> {
        self.load_connection(connection_id).await?;
        let budget_id = self.resolve_budget_id(connection_id, budget_id).await?;
        let local_rows = sqlx::query(
            "SELECT a.id, a.type, a.name, a.include_in_budget, \
             COALESCE((SELECT SUM(t.amount_minor) FROM transactions t \
                       WHERE t.account_id = a.id AND t.source_deleted_at IS NULL AND t.pending = 0), 0) AS balance_minor \
             FROM accounts a WHERE a.budget_id = ?1 AND a.is_closed = 0 \
             ORDER BY a.sort_order ASC, a.name ASC",
        )
        .bind(&budget_id)
        .fetch_all(self.pool())
        .await?;
        let linked_rows = sqlx::query(
            "SELECT linked_local_account_id, connection_id, simplefin_account_id \
             FROM simplefin_accounts WHERE linked_local_account_id IS NOT NULL",
        )
        .fetch_all(self.pool())
        .await?;
        let mut linked_map: HashMap<String, (String, String)> = HashMap::new();
        for lr in linked_rows {
            let lid: String = lr.try_get("linked_local_account_id")?;
            linked_map.insert(
                lid,
                (
                    lr.try_get("connection_id")?,
                    lr.try_get("simplefin_account_id")?,
                ),
            );
        }

        let sf_rows = sqlx::query(
            "SELECT simplefin_account_id, name, institution_name, currency, balance_minor, \
             available_balance_minor, tracking_mode, linked_local_account_id \
             FROM simplefin_accounts WHERE connection_id = ?1 \
             ORDER BY simplefin_account_id ASC",
        )
        .bind(connection_id)
        .fetch_all(self.pool())
        .await?;

        let mut out = Vec::with_capacity(sf_rows.len());
        for sr in sf_rows {
            let sf_id: String = sr.try_get("simplefin_account_id")?;
            let name: Option<String> = sr.try_get("name")?;
            let tracking_mode: String = sr.try_get("tracking_mode")?;
            let linked_local: Option<String> = sr.try_get("linked_local_account_id")?;
            let heuristic_type = suggest_account_type(name.as_deref().unwrap_or(""));

            let local_balance_for = |lid: &str| -> Option<i64> {
                local_rows
                    .iter()
                    .find(|r| r.try_get::<String, _>("id").ok().as_deref() == Some(lid))
                    .and_then(|r| r.try_get::<i64, _>("balance_minor").ok())
            };

            let suggested_action;
            let mut suggested_local: Option<String> = None;
            let mut suggested_account_type = heuristic_type.clone();
            let mut suggested_tracking_mode = "budget".to_string();
            let mut duplicate_warning = false;

            if let Some(lid) = linked_local.clone() {
                suggested_action = "link_existing".to_string();
                suggested_local = Some(lid.clone());
                suggested_tracking_mode = tracking_mode.clone();
                if let Some(lr) = local_rows
                    .iter()
                    .find(|r| r.try_get::<String, _>("id").ok().as_deref() == Some(lid.as_str()))
                {
                    if let Ok(t) = lr.try_get::<String, _>("type") {
                        suggested_account_type = t;
                    }
                }
            } else {
                let sf_name_lower = name.as_deref().unwrap_or("").trim().to_lowercase();
                let resembles = |local_name: &str| -> bool {
                    if sf_name_lower.is_empty() {
                        return false;
                    }
                    let ln = local_name.trim().to_lowercase();
                    !ln.is_empty() && (ln.contains(&sf_name_lower) || sf_name_lower.contains(&ln))
                };
                let mut unlinked_candidate: Option<(String, String)> = None;
                let mut linked_match = false;
                for lr in &local_rows {
                    let lt: String = lr.try_get("type")?;
                    let lname: String = lr.try_get("name")?;
                    let inc: i64 = lr.try_get("include_in_budget")?;
                    let lid: String = lr.try_get("id")?;
                    if inc != 1 || lt != heuristic_type || !resembles(&lname) {
                        continue;
                    }
                    if linked_map.contains_key(&lid) {
                        linked_match = true;
                    } else if unlinked_candidate.is_none() {
                        unlinked_candidate = Some((lid, lt));
                    }
                }
                if let Some((lid, lt)) = unlinked_candidate {
                    suggested_action = "link_existing".to_string();
                    suggested_local = Some(lid);
                    suggested_account_type = lt;
                } else {
                    suggested_action = "create_new".to_string();
                    duplicate_warning = linked_match;
                }
            }
            // Re-bind to avoid unused-mut warnings.
            if suggested_action == "create_new" {
                suggested_local = None;
            }

            let local_balance = match &linked_local {
                Some(lid) => local_balance_for(lid),
                None => None,
            };

            out.push(SimplefinAccountMappingRow {
                simplefin_account_id: sf_id,
                name,
                institution_name: sr.try_get("institution_name")?,
                currency: sr.try_get("currency")?,
                balance_minor: sr.try_get("balance_minor")?,
                available_balance_minor: sr.try_get("available_balance_minor")?,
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
        connection_id: &str,
        decisions: Vec<SimplefinMappingDecision>,
        budget_id: Option<&str>,
    ) -> Result<SimplefinSyncSummary, SimplefinError> {
        self.load_connection(connection_id).await?;
        let budget_id = self.resolve_budget_id(connection_id, budget_id).await?;
        let mut tx = self.pool().begin().await?;
        let now = now_iso();
        for d in &decisions {
            let row = sqlx::query(
                "SELECT name, tracking_mode FROM simplefin_accounts \
                 WHERE connection_id = ?1 AND simplefin_account_id = ?2",
            )
            .bind(connection_id)
            .bind(&d.simplefin_account_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                SimplefinError::InvalidInput(format!(
                    "unknown SimpleFIN account {}",
                    d.simplefin_account_id
                ))
            })?;
            let sf_name: Option<String> = row.try_get("name")?;
            let current_tracking: String = row.try_get("tracking_mode")?;
            match d.action.as_str() {
                "link_existing" => {
                    let lid = d
                        .local_account_id
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            SimplefinError::InvalidInput(format!(
                                "local_account_id required to link {}",
                                d.simplefin_account_id
                            ))
                        })?;
                    let local = get_account_tx(&mut tx, &lid)
                        .await?
                        .filter(|a| a.budget_id == budget_id)
                        .ok_or_else(|| {
                            SimplefinError::NotFound(format!("local account {lid} in budget"))
                        })?;
                    let conflict: Option<(String, String)> = sqlx::query_as(
                        "SELECT connection_id, simplefin_account_id FROM simplefin_accounts \
                         WHERE linked_local_account_id = ?1 \
                         AND NOT (connection_id = ?2 AND simplefin_account_id = ?3) LIMIT 1",
                    )
                    .bind(&lid)
                    .bind(connection_id)
                    .bind(&d.simplefin_account_id)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if conflict.is_some() {
                        return Err(SimplefinError::InvalidInput(format!(
                            "local account {lid} is already linked to another SimpleFIN account"
                        )));
                    }
                    let tracking = match d.tracking_mode.as_deref() {
                        Some("off_budget") => "off_budget",
                        Some("budget") => "budget",
                        Some("ignored") => {
                            return Err(SimplefinError::InvalidInput(
                                "use the ignore action to ignore an account".to_string(),
                            ));
                        }
                        None => {
                            if current_tracking == "ignored" {
                                "budget"
                            } else {
                                current_tracking.as_str()
                            }
                        }
                        Some(other) => {
                            return Err(SimplefinError::InvalidInput(format!(
                                "invalid tracking mode '{other}'"
                            )));
                        }
                    };
                    let include_in_budget = match tracking {
                        "off_budget" => 0i64,
                        _ => 1i64,
                    };
                    sqlx::query(
                        "UPDATE accounts SET include_in_budget = ?2, updated_at = ?3 WHERE id = ?1",
                    )
                    .bind(&lid)
                    .bind(include_in_budget)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "UPDATE simplefin_accounts SET linked_local_account_id = ?2, tracking_mode = ?3, \
                         updated_at = ?4 WHERE connection_id = ?1 AND simplefin_account_id = ?5",
                    )
                    .bind(connection_id)
                    .bind(&lid)
                    .bind(tracking)
                    .bind(&now)
                    .bind(&d.simplefin_account_id)
                    .execute(&mut *tx)
                    .await?;
                    let _ = local;
                }
                "create_new" => {
                    let tracking_choice = d.tracking_mode.as_deref().unwrap_or("budget");
                    if !matches!(tracking_choice, "budget" | "off_budget") {
                        return Err(SimplefinError::InvalidInput(format!(
                            "invalid tracking mode '{tracking_choice}'"
                        )));
                    }
                    let account_type = d
                        .account_type
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| suggest_account_type(sf_name.as_deref().unwrap_or("")));
                    if !ACCOUNT_TYPES.contains(&account_type.as_str()) {
                        return Err(SimplefinError::InvalidInput(format!(
                            "invalid account type {account_type}"
                        )));
                    }
                    let include_in_budget = match tracking_choice {
                        "off_budget" => false,
                        _ => account_type != "loan",
                    };
                    let raw_name = sf_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(d.simplefin_account_id.as_str());
                    let name: String = raw_name.chars().take(100).collect();
                    let input = CreateAccountInput {
                        budget_id: budget_id.clone(),
                        account_type: account_type.clone(),
                        name,
                        mask: None,
                        starting_balance_minor: Some(0),
                        starting_balance_date: Some(Utc::now().format("%Y-%m-%d").to_string()),
                        include_in_budget: Some(include_in_budget),
                        sort_order: None,
                    };
                    let mut rec = Recorder::new();
                    let acct = create_account_tx(&mut tx, &input, &mut rec).await?;
                    let new_mode = if include_in_budget {
                        "budget"
                    } else {
                        "off_budget"
                    };
                    sqlx::query(
                        "UPDATE simplefin_accounts SET linked_local_account_id = ?2, tracking_mode = ?3, \
                         updated_at = ?4 WHERE connection_id = ?1 AND simplefin_account_id = ?5",
                    )
                    .bind(connection_id)
                    .bind(&acct.id)
                    .bind(new_mode)
                    .bind(&now)
                    .bind(&d.simplefin_account_id)
                    .execute(&mut *tx)
                    .await?;
                }
                "ignore" => {
                    sqlx::query(
                        "UPDATE simplefin_accounts SET linked_local_account_id = NULL, \
                         tracking_mode = 'ignored', updated_at = ?3 \
                         WHERE connection_id = ?1 AND simplefin_account_id = ?2",
                    )
                    .bind(connection_id)
                    .bind(&d.simplefin_account_id)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                }
                other => {
                    return Err(SimplefinError::InvalidInput(format!(
                        "unknown mapping action '{other}'"
                    )));
                }
            }
        }
        tx.commit().await?;

        match self.sync_connection(connection_id).await {
            Ok(summary) => Ok(summary),
            Err(_) => Ok(SimplefinSyncSummary {
                connection_id: connection_id.to_string(),
                status: "error".to_string(),
                ..Default::default()
            }),
        }
    }

    // -----------------------------------------------------------------------
    // Disconnect
    // -----------------------------------------------------------------------

    pub async fn disconnect_connection(
        &self,
        connection_id: &str,
        mode: &str,
    ) -> Result<SimplefinDisconnectResult, SimplefinError> {
        if !matches!(mode, "keep_history" | "delete_imported_history") {
            return Err(SimplefinError::InvalidInput(
                "mode must be keep_history or delete_imported_history".to_string(),
            ));
        }
        self.load_connection(connection_id).await?;
        let local_rows = sqlx::query(
            "SELECT DISTINCT a.id, a.budget_id FROM simplefin_accounts sa \
             JOIN accounts a ON a.id = sa.linked_local_account_id \
             WHERE sa.connection_id = ?1",
        )
        .bind(connection_id)
        .fetch_all(self.pool())
        .await?;
        let mut local_budgets: Vec<(String, String)> = Vec::new();
        for r in local_rows {
            local_budgets.push((r.try_get("id")?, r.try_get("budget_id")?));
        }

        let mut tx = self.pool().begin().await?;
        let mut deleted_count = 0i64;
        let mut undo_batch_id: Option<String> = None;
        if mode == "delete_imported_history" {
            let mut recs: std::collections::BTreeMap<String, Recorder> =
                std::collections::BTreeMap::new();
            for (lid, budget) in &local_budgets {
                let tx_ids: Vec<String> = sqlx::query_scalar(
                    "SELECT id FROM transactions WHERE account_id = ?1 AND source = 'simplefin'",
                )
                .bind(lid)
                .fetch_all(&mut *tx)
                .await?;
                if tx_ids.is_empty() {
                    continue;
                }
                deleted_count += tx_ids.len() as i64;
                let rec = recs.entry(budget.clone()).or_default();
                let split_rows = crate::db::undo::fetch_splits_for_txns(&mut tx, &tx_ids).await?;
                if !split_rows.is_empty() {
                    rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
                        table: crate::db::undo::TableName::TransactionSplits,
                        rows: split_rows,
                    });
                }
                let mut txn_rows = Vec::with_capacity(tx_ids.len());
                for tid in &tx_ids {
                    if let Some(r) = crate::db::undo::fetch_row_by_pk(
                        &mut tx,
                        crate::db::undo::TableName::Transactions,
                        &serde_json::json!({ "id": tid }),
                    )
                    .await?
                    {
                        txn_rows.push(r);
                    }
                }
                rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
                    table: crate::db::undo::TableName::Transactions,
                    rows: txn_rows,
                });
                sqlx::query(
                    "DELETE FROM transactions WHERE account_id = ?1 AND source = 'simplefin'",
                )
                .bind(lid)
                .execute(&mut *tx)
                .await?;
            }
            for (bid, rec) in recs {
                if rec.ops.is_empty() {
                    continue;
                }
                let cb = crate::db::undo::insert_change_batch(
                    &mut tx,
                    &bid,
                    "Disconnect SimpleFIN and delete imported transactions",
                    "import",
                    rec,
                    true,
                )
                .await?;
                if undo_batch_id.is_none() {
                    undo_batch_id = cb.map(|c| c.id);
                }
            }
        }
        sqlx::query("DELETE FROM simplefin_connections WHERE connection_id = ?1")
            .bind(connection_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        let key = access_url_key(connection_id);
        self.secrets.delete_secret(&key)?;
        if let Ok(mut m) = self.runtime.last_summaries.lock() {
            m.remove(connection_id);
        }
        Ok(SimplefinDisconnectResult {
            connection_id: connection_id.to_string(),
            mode: mode.to_string(),
            deleted_transaction_count: deleted_count,
            undo_batch_id,
            note: Some(
                "Local connection removed. Revoke byok-budget access in your SimpleFIN Bridge dashboard if you want to block future access there too."
                    .to_string(),
            ),
        })
    }
}
