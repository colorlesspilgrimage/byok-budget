use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use sqlx::{Row, SqlitePool};
use tokio_util::sync::CancellationToken;

use crate::connectors::http::{
    sanitize_display_message, BrowserOpener, RetryPolicy, SystemBrowserOpener,
};
use crate::connectors::mapping::{
    local_account_in_budget_tx, new_bank_account_input, set_plaid_account_link_tx,
    valid_account_type,
};
use crate::connectors::sync::{run_due_pass, sync_due};
use crate::db::undo::{
    fetch_row_by_pk, fetch_splits_for_txns, finish_budget_mutation_tx, InverseOp, Recorder,
    TableName,
};
use crate::db::{Db, DbError};
use crate::jobs::JobRunner;
use crate::ledger::accounts::create_account_tx;
use crate::ledger::{new_id, now_iso};
use crate::secrets::SecretStore;

use super::client::{
    balance_number_to_minor, read_env_client_id, HttpPlaidClientFactory, PlaidApi,
    PlaidClientFactory, PlaidCredentials, StorePlaidCredentials,
};
use super::error::PlaidError;
use super::types::*;
use super::{access_token_key, client_secret_key, PlaidEnvironment};

mod accounts;
mod config;
mod disconnect;
mod items;
mod link;
mod pfc;
mod recurring;
mod removed;
mod sandbox;
mod sync_ops;

pub use crate::connectors::mapping::{map_plaid_account_type, plaid_type_compatible};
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
