use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

// ---------------------------------------------------------------------------
// Plaid REST API request/response types (never deny_unknown_fields on responses)
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
pub struct LinkTokenCreateRequest {
    pub client_name: String,
    pub user: LinkUser,
    pub language: String,
    pub country_codes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub products: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transactions: Option<LinkTransactionsOptions>,
    pub hosted_link: HostedLinkOptions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkUser {
    pub client_user_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkTransactionsOptions {
    pub days_requested: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostedLinkOptions {
    pub url_lifetime_seconds: i64,
    pub completion_redirect_uri: String,
}

#[derive(Clone, Deserialize)]
pub struct LinkTokenCreateResponse {
    pub link_token: String,
    #[serde(default)]
    pub hosted_link_url: Option<String>,
    #[serde(default)]
    pub expiration: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct LinkTokenGetResponse {
    #[serde(default)]
    pub link_sessions: Vec<LinkSessionInfo>,
    /// Legacy / defensive top-level fallback.
    #[serde(default)]
    pub public_token: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct LinkSessionInfo {
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub results: Option<LinkSessionResults>,
    #[serde(default)]
    pub public_token: Option<String>,
    #[serde(default)]
    pub events: Vec<LinkEvent>,
    #[serde(default)]
    pub status: Option<String>,
}

impl LinkSessionInfo {
    pub fn public_tokens(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(results) = &self.results {
            for r in &results.item_add_results {
                if let Some(pt) = &r.public_token {
                    if !pt.trim().is_empty() {
                        out.push(pt.clone());
                    }
                }
            }
        }
        if out.is_empty() {
            if let Some(pt) = &self.public_token {
                if !pt.trim().is_empty() {
                    out.push(pt.clone());
                }
            }
        }
        out
    }

    pub fn exit_reason(&self) -> Option<String> {
        for ev in self.events.iter().rev() {
            let name = ev.event_name.as_deref().unwrap_or("");
            if name.contains("EXIT") || name.contains("ERROR") || name.contains("CANCEL") {
                if let Some(err) = &ev.error_code {
                    if !err.is_empty() {
                        return Some(format!(
                            "{err}: {}",
                            ev.error_message.as_deref().unwrap_or("")
                        ));
                    }
                }
                if let Some(msg) = &ev.error_message {
                    return Some(msg.clone());
                }
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinkSessionResults {
    #[serde(default)]
    pub item_add_results: Vec<ItemAddResult>,
}

#[derive(Clone, Deserialize)]
pub struct ItemAddResult {
    #[serde(default)]
    pub public_token: Option<String>,
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub institution: Option<InstitutionBrief>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstitutionBrief {
    #[serde(default)]
    pub institution_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinkEvent {
    #[serde(default)]
    pub event_name: Option<String>,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct ExchangeTokenResponse {
    pub access_token: String,
    pub item_id: String,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemGetResponse {
    pub item: PlaidItemData,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidItemData {
    pub item_id: String,
    #[serde(default)]
    pub institution_id: Option<String>,
    #[serde(default)]
    pub consent_expiration_time: Option<String>,
    #[serde(default)]
    pub error: Option<PlaidItemError>,
    #[serde(default)]
    pub status: Option<PlaidItemStatus>,
    #[serde(default)]
    pub update_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidItemError {
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub display_message: Option<String>,
    #[serde(default)]
    pub error_code_reason: Option<String>,
}

impl PlaidItemError {
    pub fn display(&self) -> String {
        self.display_message
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.error_message.clone())
            .unwrap_or_else(|| "Bank re-authentication required".to_string())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidItemStatus {
    #[serde(default)]
    pub transactions: Option<PlaidTransactionsStatus>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidTransactionsStatus {
    #[serde(default)]
    pub last_successful_update: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountsGetResponse {
    #[serde(default)]
    pub accounts: Vec<PlaidAccount>,
    #[serde(default)]
    pub item: Option<ItemAccountsMeta>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemAccountsMeta {
    #[serde(default)]
    pub institution_id: Option<String>,
    #[serde(default)]
    pub institution_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidAccount {
    pub account_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub official_name: Option<String>,
    #[serde(default)]
    pub mask: Option<String>,
    #[serde(rename = "type")]
    pub account_type: String,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub balances: PlaidBalances,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlaidBalances {
    #[serde(default)]
    pub current: Option<Number>,
    #[serde(default)]
    pub available: Option<Number>,
    #[serde(default)]
    pub iso_currency_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionsSyncRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    pub count: u32,
    pub options: TransactionsSyncOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionsSyncOptions {
    pub include_original_description: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransactionsSyncResponse {
    #[serde(default)]
    pub added: Vec<PlaidTransaction>,
    #[serde(default)]
    pub modified: Vec<PlaidTransaction>,
    #[serde(default)]
    pub removed: Vec<RemovedTransaction>,
    pub next_cursor: String,
    pub has_more: bool,
    #[serde(default)]
    pub transactions_update_status: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemovedTransaction {
    pub transaction_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidTransaction {
    pub transaction_id: String,
    pub account_id: String,
    pub amount: Number,
    pub date: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub merchant_name: Option<String>,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub pending_transaction_id: Option<String>,
    #[serde(default)]
    pub iso_currency_code: Option<String>,
    #[serde(default)]
    pub personal_finance_category: Option<PlaidPfc>,
    #[serde(default)]
    pub category: Option<Vec<String>>,
    #[serde(default)]
    pub original_description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidPfc {
    #[serde(default)]
    pub primary: String,
    #[serde(default)]
    pub detailed: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstitutionsGetResponse {
    #[serde(default)]
    pub institutions: Vec<Value>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstitutionGetByIdResponse {
    pub institution: InstitutionGetByIdData,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstitutionGetByIdData {
    #[serde(default)]
    pub institution_id: Option<String>,
    pub name: String,
}

#[derive(Clone, Deserialize)]
pub struct SandboxPublicTokenResponse {
    pub public_token: String,
    #[serde(default)]
    pub institution_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidRecurringResponse {
    #[serde(default)]
    pub inflows: Vec<PlaidRecurringStream>,
    #[serde(default)]
    pub outflows: Vec<PlaidRecurringStream>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidRecurringStream {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub merchant_name: Option<String>,
    #[serde(default)]
    pub frequency: Option<String>,
    #[serde(default)]
    pub average_amount: Option<PlaidMoneyAmount>,
    #[serde(default)]
    pub last_amount: Option<PlaidMoneyAmount>,
    #[serde(default)]
    pub last_date: Option<String>,
    #[serde(default)]
    pub next_date: Option<String>,
    #[serde(default)]
    pub is_active: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlaidMoneyAmount {
    #[serde(default)]
    pub amount: Option<Number>,
    #[serde(default)]
    pub iso_currency_code: Option<String>,
}

// ---------------------------------------------------------------------------
// IPC view structs (never include secret, access_token, public_token, link_token)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidConfigView {
    pub environment: String,
    pub client_id: Option<String>,
    pub has_secret: bool,
    pub secret_last4: Option<String>,
    pub client_name: String,
    pub country_codes: Vec<String>,
    pub days_requested: i64,
    pub auto_sync_enabled: bool,
    pub sync_interval_minutes: i64,
    pub learn_pfc_mappings: bool,
    pub auto_ai_on_sync: bool,
    pub use_plaid_recurring: bool,
    pub configured: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidConfigPatch {
    pub environment: Option<String>,
    pub client_id: Option<String>,
    pub client_name: Option<String>,
    pub country_codes: Option<Vec<String>>,
    pub days_requested: Option<i64>,
    pub auto_sync_enabled: Option<bool>,
    pub sync_interval_minutes: Option<i64>,
    pub learn_pfc_mappings: Option<bool>,
    pub auto_ai_on_sync: Option<bool>,
    pub use_plaid_recurring: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidSecretStatus {
    pub has_secret: bool,
    pub last4: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidTestCredentialsResult {
    pub ok: bool,
    pub institution_sample_count: usize,
    pub environment: String,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidStartLinkResult {
    pub session_id: String,
    pub expires_at: String,
    pub hosted_link_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidLinkSessionStatus {
    pub session_id: String,
    pub kind: String,
    pub status: String,
    pub status_message: Option<String>,
    pub expires_at: String,
    pub items: Vec<PlaidLinkedItemDiscovery>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidLinkedItemDiscovery {
    pub item_id: String,
    pub institution_name: Option<String>,
    pub accounts: Vec<PlaidAccountMappingRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidAccountMappingRow {
    pub plaid_account_id: String,
    pub name: Option<String>,
    pub official_name: Option<String>,
    pub mask: Option<String>,
    pub plaid_type: String,
    pub subtype: Option<String>,
    /// Asset-positive convention (credit card debt negative).
    pub current_balance_minor: Option<i64>,
    pub available_balance_minor: Option<i64>,
    pub iso_currency_code: Option<String>,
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
pub struct PlaidMappingDecision {
    pub plaid_account_id: String,
    /// "link_existing" | "create_new" | "ignore"
    pub action: String,
    pub local_account_id: Option<String>,
    pub account_type: Option<String>,
    pub tracking_mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidAccountView {
    pub plaid_account_id: String,
    pub name: Option<String>,
    pub mask: Option<String>,
    pub plaid_type: String,
    pub subtype: Option<String>,
    pub current_balance_minor: Option<i64>,
    pub iso_currency_code: Option<String>,
    pub tracking_mode: String,
    pub linked_local_account_id: Option<String>,
    pub local_balance_minor: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidItemView {
    pub item_id: String,
    pub environment: String,
    pub institution_id: Option<String>,
    pub institution_name: Option<String>,
    pub status: String,
    pub consent_expiration_time: Option<String>,
    pub consent_expires_in_days: Option<i64>,
    pub consent_warning: bool,
    pub last_sync_at: Option<String>,
    pub last_successful_update: Option<String>,
    pub transactions_update_status: Option<String>,
    pub transactions_cursor_set: bool,
    pub consecutive_errors: i64,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
    pub linked_account_count: usize,
    pub accounts: Vec<PlaidAccountView>,
    pub last_sync_summary: Option<PlaidSyncSummary>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidSyncSummary {
    pub item_id: String,
    pub added_count: i64,
    pub modified_count: i64,
    pub removed_count: i64,
    pub merged_pending_count: i64,
    pub tombstoned_count: i64,
    pub skipped_account_count: i64,
    pub skipped_currency_count: i64,
    pub possible_manual_duplicates: i64,
    pub transactions_update_status: String,
    pub duration_ms: i64,
    pub already_in_progress: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidDisconnectResult {
    pub item_id: String,
    pub mode: String,
    pub deleted_transaction_count: i64,
    pub undo_batch_id: Option<String>,
    pub warning_if_plaid_remove_failed: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedTransactionView {
    pub id: String,
    pub budget_id: String,
    pub account_id: String,
    pub account_name: String,
    pub posted_date: String,
    pub amount_minor: i64,
    pub payee_name: String,
    pub category_name: Option<String>,
    pub source: String,
    pub pending: i64,
    pub source_deleted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmRemoveResult {
    pub deleted_transaction_count: i64,
    pub undo_batch_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidSandboxItemResult {
    pub item_id: String,
    pub accounts: Vec<PlaidAccountMappingRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PfcMappingView {
    pub pfc_primary: String,
    pub pfc_detailed: String,
    pub category_id: String,
    pub category_name: Option<String>,
    pub source: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PfcSeenPairView {
    pub pfc_primary: String,
    pub pfc_detailed: String,
    pub transaction_count: i64,
    pub mapped_category_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidPfcMappingsOverview {
    pub mappings: Vec<PfcMappingView>,
    pub seen_pairs: Vec<PfcSeenPairView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidRecurringStreamView {
    pub name: String,
    pub kind: String,
    pub frequency: Option<String>,
    pub average_amount_minor: Option<i64>,
    pub last_date: Option<String>,
    pub next_date: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaidRecurringPreview {
    pub item_id: String,
    pub note: String,
    pub streams: Vec<PlaidRecurringStreamView>,
}

// ---------------------------------------------------------------------------
// Savings goals & recurring bills IPC types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavingsGoalView {
    pub id: String,
    pub budget_id: String,
    pub category_id: String,
    pub category_name: String,
    pub name: String,
    pub target_minor: i64,
    pub target_date: Option<String>,
    pub is_archived: bool,
    pub month: String,
    pub funded_minor: i64,
    pub remaining_minor: i64,
    pub percent_complete: i64,
    pub monthly_needed_minor: Option<i64>,
    pub months_remaining: Option<i64>,
    pub overdue: bool,
    pub avg_monthly_spend_minor: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSavingsGoalInput {
    pub budget_id: String,
    pub name: String,
    pub category_id: String,
    pub target_minor: i64,
    pub target_date: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSavingsGoalInput {
    pub name: Option<String>,
    pub category_id: Option<String>,
    pub target_minor: Option<i64>,
    pub target_date: Option<String>,
    pub clear_target_date: Option<bool>,
    pub is_archived: Option<bool>,
}

impl std::fmt::Debug for LinkTokenCreateRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkTokenCreateRequest")
            .field("client_name", &self.client_name)
            .field("user", &self.user)
            .field("language", &self.language)
            .field("country_codes", &self.country_codes)
            .field("products", &self.products)
            .field("transactions", &self.transactions)
            .field("hosted_link", &self.hosted_link)
            .field("access_token", &self.access_token.as_ref().map(|_| "***"))
            .finish()
    }
}

impl std::fmt::Debug for LinkTokenCreateResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkTokenCreateResponse")
            .field("link_token", &"***")
            .field("hosted_link_url", &self.hosted_link_url)
            .field("expiration", &self.expiration)
            .field("request_id", &self.request_id)
            .finish()
    }
}

impl std::fmt::Debug for LinkTokenGetResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkTokenGetResponse")
            .field("link_sessions", &self.link_sessions)
            .field("public_token", &self.public_token.as_ref().map(|_| "***"))
            .field("request_id", &self.request_id)
            .finish()
    }
}

impl std::fmt::Debug for LinkSessionInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkSessionInfo")
            .field("finished_at", &self.finished_at)
            .field("results", &self.results)
            .field("public_token", &self.public_token.as_ref().map(|_| "***"))
            .field("events", &self.events)
            .field("status", &self.status)
            .finish()
    }
}

impl std::fmt::Debug for ItemAddResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemAddResult")
            .field("public_token", &self.public_token.as_ref().map(|_| "***"))
            .field("item_id", &self.item_id)
            .field("institution", &self.institution)
            .finish()
    }
}

impl std::fmt::Debug for ExchangeTokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExchangeTokenResponse")
            .field("access_token", &"***")
            .field("item_id", &self.item_id)
            .field("request_id", &self.request_id)
            .finish()
    }
}

impl std::fmt::Debug for SandboxPublicTokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxPublicTokenResponse")
            .field("public_token", &"***")
            .field("institution_id", &self.institution_id)
            .field("request_id", &self.request_id)
            .finish()
    }
}

#[cfg(test)]
mod debug_redaction_tests {
    use super::*;

    #[test]
    fn plaid_token_structs_never_leak_tokens_in_debug() {
        let s1 = format!(
            "{:?}",
            LinkTokenCreateResponse {
                link_token: "link-secret-xyz".into(),
                hosted_link_url: None,
                expiration: None,
                request_id: Some("req1".into())
            }
        );
        let s2 = format!(
            "{:?}",
            ExchangeTokenResponse {
                access_token: "access-secret-xyz".into(),
                item_id: "item1".into(),
                request_id: None
            }
        );
        let s3 = format!(
            "{:?}",
            SandboxPublicTokenResponse {
                public_token: "public-secret-xyz".into(),
                institution_id: None,
                request_id: None
            }
        );
        assert!(!s1.contains("link-secret-xyz"), "{s1}");
        assert!(!s2.contains("access-secret-xyz"), "{s2}");
        assert!(!s3.contains("public-secret-xyz"), "{s3}");
        assert!(s1.contains("***") && s2.contains("***") && s3.contains("***"));
    }

    #[test]
    fn plaid_sync_summary_serde_roundtrips_error_fields_and_omits_when_none() {
        let failed = PlaidSyncSummary {
            item_id: "item-1".into(),
            error_code: Some("INSTITUTION_UNAVAILABLE".into()),
            error_message: Some("Institution temporarily unavailable".into()),
            ..Default::default()
        };
        let v = serde_json::to_value(&failed).unwrap();
        assert_eq!(v["errorCode"], "INSTITUTION_UNAVAILABLE");
        assert_eq!(v["errorMessage"], "Institution temporarily unavailable");
        let back: PlaidSyncSummary = serde_json::from_value(v).unwrap();
        assert_eq!(back.error_code.as_deref(), Some("INSTITUTION_UNAVAILABLE"));
        assert_eq!(
            back.error_message.as_deref(),
            Some("Institution temporarily unavailable")
        );

        let ok = PlaidSyncSummary {
            item_id: "item-2".into(),
            ..Default::default()
        };
        let okv = serde_json::to_value(&ok).unwrap();
        assert!(okv.get("errorCode").is_none());
        assert!(okv.get("errorMessage").is_none());
        let legacy: PlaidSyncSummary = serde_json::from_value(serde_json::json!({
            "itemId": "item-3",
            "addedCount": 0,
            "modifiedCount": 0,
            "removedCount": 0,
            "mergedPendingCount": 0,
            "tombstonedCount": 0,
            "skippedAccountCount": 0,
            "skippedCurrencyCount": 0,
            "possibleManualDuplicates": 0,
            "transactionsUpdateStatus": "UPDATED",
            "durationMs": 1,
            "alreadyInProgress": false
        }))
        .unwrap();
        assert_eq!(legacy.error_code, None);
        assert_eq!(legacy.error_message, None);
    }
}
