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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_decision_deserializes_from_camel_case_ipc_json() {
        let json = r#"{
            "simplefinAccountId": "act-1",
            "action": "link_existing",
            "localAccountId": "acc-1",
            "accountType": "checking",
            "trackingMode": "budget"
        }"#;
        let d: SimplefinMappingDecision = serde_json::from_str(json).unwrap();
        assert_eq!(d.simplefin_account_id, "act-1");
        assert_eq!(d.action, "link_existing");
        assert_eq!(d.local_account_id.as_deref(), Some("acc-1"));
        assert_eq!(d.account_type.as_deref(), Some("checking"));
        assert_eq!(d.tracking_mode.as_deref(), Some("budget"));
    }

    #[test]
    fn mapping_decision_optional_fields_default_when_omitted_or_null() {
        let minimal: SimplefinMappingDecision =
            serde_json::from_str(r#"{"simplefinAccountId": "act-2", "action": "ignore"}"#).unwrap();
        assert!(minimal.local_account_id.is_none());
        assert!(minimal.account_type.is_none());
        assert!(minimal.tracking_mode.is_none());

        let nulls: SimplefinMappingDecision = serde_json::from_str(
            r#"{
                "simplefinAccountId": "act-3",
                "action": "create_new",
                "localAccountId": null,
                "accountType": "savings",
                "trackingMode": null
            }"#,
        )
        .unwrap();
        assert!(nulls.local_account_id.is_none());
        assert_eq!(nulls.account_type.as_deref(), Some("savings"));
        assert!(nulls.tracking_mode.is_none());
    }

    #[test]
    fn config_patch_deserializes_camel_case_with_partial_fields() {
        let patch: SimplefinConfigPatch =
            serde_json::from_str(r#"{"historyDays": 30, "autoSyncEnabled": false}"#).unwrap();
        assert_eq!(patch.history_days, Some(30));
        assert_eq!(patch.include_pending, None);
        assert_eq!(patch.auto_sync_enabled, Some(false));
        assert_eq!(patch.sync_interval_minutes, None);

        let empty: SimplefinConfigPatch = serde_json::from_str("{}").unwrap();
        assert!(empty.history_days.is_none());
        assert!(empty.include_pending.is_none());
        assert!(empty.auto_sync_enabled.is_none());
        assert!(empty.sync_interval_minutes.is_none());
    }

    #[test]
    fn view_structs_serialize_camel_case() {
        let config = SimplefinConfigView {
            history_days: 90,
            include_pending: false,
            auto_sync_enabled: true,
            sync_interval_minutes: 1440,
        };
        let v = serde_json::to_value(&config).unwrap();
        assert_eq!(v["historyDays"], 90);
        assert_eq!(v["includePending"], false);
        assert_eq!(v["autoSyncEnabled"], true);
        assert_eq!(v["syncIntervalMinutes"], 1440);

        let mapping = SimplefinAccountMappingRow {
            simplefin_account_id: "act-1".into(),
            name: Some("Checking".into()),
            institution_name: Some("Bank".into()),
            currency: Some("USD".into()),
            balance_minor: Some(100),
            available_balance_minor: Some(100),
            tracking_mode: "budget".into(),
            linked_local_account_id: None,
            local_balance_minor: None,
            suggested_action: "create_new".into(),
            suggested_local_account_id: None,
            suggested_account_type: "checking".into(),
            suggested_tracking_mode: "budget".into(),
            duplicate_warning: false,
        };
        let v = serde_json::to_value(&mapping).unwrap();
        assert_eq!(v["simplefinAccountId"], "act-1");
        assert_eq!(v["suggestedAction"], "create_new");
        assert_eq!(v["suggestedLocalAccountId"], Value::Null);
        assert_eq!(v["suggestedAccountType"], "checking");
        assert_eq!(v["suggestedTrackingMode"], "budget");
        assert_eq!(v["duplicateWarning"], false);
    }
}
