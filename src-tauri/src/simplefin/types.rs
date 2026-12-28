use std::str::FromStr;

use rust_decimal::Decimal;
use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

fn decimal_from_value(v: &Value) -> Option<Decimal> {
    match v {
        Value::Null => None,
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Decimal::from_str(t).ok()
            }
        }
        Value::Number(n) => Decimal::from_str(&n.to_string()).ok(),
        _ => None,
    }
}

pub fn optional_decimal_from_value(v: &Value) -> Option<Decimal> {
    decimal_from_value(v)
}

fn de_opt_decimal<'de, D>(deserializer: D) -> Result<Option<Decimal>, D::Error>
where
    D: Deserializer<'de>,
{
    let v = Option::<Value>::deserialize(deserializer)?;
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(other) => {
            if decimal_from_value(&other).is_some() {
                Ok(decimal_from_value(&other))
            } else {
                Err(D::Error::custom(format!(
                    "invalid SimpleFIN decimal value: {other}"
                )))
            }
        }
    }
}

fn de_decimal_or_zero<'de, D>(deserializer: D) -> Result<Decimal, D::Error>
where
    D: Deserializer<'de>,
{
    let v = Option::<Value>::deserialize(deserializer)?;
    match v {
        None | Some(Value::Null) => Ok(Decimal::ZERO),
        Some(other) => match decimal_from_value(&other) {
            Some(d) => Ok(d),
            None => Err(D::Error::custom(format!(
                "invalid SimpleFIN decimal value: {other}"
            ))),
        },
    }
}

// ---------------------------------------------------------------------------
// IPC DTOs (camelCase JSON on the wire)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinConfigView {
    pub history_days: i64,
    pub include_pending: bool,
    pub auto_sync_enabled: bool,
    pub sync_interval_minutes: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinConfigPatch {
    #[serde(default)]
    pub history_days: Option<i64>,
    #[serde(default)]
    pub include_pending: Option<bool>,
    #[serde(default)]
    pub auto_sync_enabled: Option<bool>,
    #[serde(default)]
    pub sync_interval_minutes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinConnectResult {
    pub connection_id: String,
    pub institution_name: String,
    pub account_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinAccountView {
    pub simplefin_account_id: String,
    pub name: Option<String>,
    pub institution_name: Option<String>,
    pub currency: Option<String>,
    pub balance_minor: Option<i64>,
    pub available_balance_minor: Option<i64>,
    pub tracking_mode: String,
    pub linked_local_account_id: Option<String>,
    pub local_balance_minor: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinConnectionView {
    pub connection_id: String,
    pub label: String,
    pub status: String,
    pub last_sync_at: Option<String>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
    pub consecutive_errors: i64,
    pub linked_account_count: i64,
    pub accounts: Vec<SimplefinAccountView>,
    pub last_sync_summary: Option<SimplefinSyncSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinAccountMappingRow {
    pub simplefin_account_id: String,
    pub name: Option<String>,
    pub institution_name: Option<String>,
    pub currency: Option<String>,
    pub balance_minor: Option<i64>,
    pub available_balance_minor: Option<i64>,
    pub tracking_mode: String,
    pub linked_local_account_id: Option<String>,
    pub local_balance_minor: Option<i64>,
    pub suggested_action: String,
    pub suggested_local_account_id: Option<String>,
    pub suggested_account_type: String,
    pub suggested_tracking_mode: String,
    pub duplicate_warning: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinMappingDecision {
    pub simplefin_account_id: String,
    pub action: String,
    #[serde(default)]
    pub local_account_id: Option<String>,
    #[serde(default)]
    pub account_type: Option<String>,
    #[serde(default)]
    pub tracking_mode: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinSyncSummary {
    pub connection_id: String,
    pub added_count: i64,
    pub modified_count: i64,
    pub merged_pending_count: i64,
    pub skipped_account_count: i64,
    pub skipped_currency_count: i64,
    pub possible_manual_duplicates: i64,
    pub status: String,
    pub duration_ms: i64,
    pub already_in_progress: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimplefinDisconnectResult {
    pub connection_id: String,
    pub mode: String,
    pub deleted_transaction_count: i64,
    pub undo_batch_id: Option<String>,
    pub note: Option<String>,
}

// ---------------------------------------------------------------------------
// SimpleFIN wire types (tolerate v1 and v2 draft shapes, ignore unknown fields)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SfinError {
    #[serde(default)]
    pub code: String,
    #[serde(default, alias = "message")]
    pub msg: String,
    #[serde(default)]
    pub conn_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SfinConnection {
    #[serde(default)]
    pub conn_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub org_name: Option<String>,
    #[serde(default)]
    pub org_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SfinTransaction {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub posted: i64,
    #[serde(default, deserialize_with = "de_decimal_or_zero")]
    pub amount: Decimal,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub transacted_at: Option<i64>,
    #[serde(default)]
    pub pending: Option<bool>,
}

impl SfinTransaction {
    pub fn is_pending(&self) -> bool {
        self.pending == Some(true) || self.posted == 0
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SfinAccount {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub conn_id: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default, deserialize_with = "de_opt_decimal")]
    pub balance: Option<Decimal>,
    #[serde(
        rename = "available-balance",
        default,
        deserialize_with = "de_opt_decimal"
    )]
    pub available_balance: Option<Decimal>,
    #[serde(rename = "balance-date", default)]
    pub balance_date: Option<i64>,
    #[serde(default)]
    pub transactions: Vec<SfinTransaction>,
    #[serde(default)]
    pub conn_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccountSet {
    #[serde(default)]
    pub errlist: Option<Vec<SfinError>>,
    #[serde(default)]
    pub errors: Option<Vec<SfinError>>,
    #[serde(default)]
    pub connections: Vec<SfinConnection>,
    #[serde(default)]
    pub accounts: Vec<SfinAccount>,
}

impl AccountSet {
    pub fn all_errors(&self) -> Vec<SfinError> {
        let mut out = Vec::new();
        if let Some(v) = &self.errlist {
            out.extend(v.iter().cloned());
        }
        if let Some(v) = &self.errors {
            out.extend(v.iter().cloned());
        }
        out
    }

    pub fn auth_error(&self) -> Option<SfinError> {
        self.all_errors()
            .into_iter()
            .find(|e| e.code.starts_with("con.auth") || e.code.starts_with("inst.auth"))
    }

    pub fn connection_for_account(&self, account: &SfinAccount) -> Option<&SfinConnection> {
        let conn_id = account.conn_id.as_deref()?;
        self.connections.iter().find(|c| c.conn_id == conn_id)
    }
}
