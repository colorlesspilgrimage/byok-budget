use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Clone, Serialize)]
pub struct PlaidApiError {
    pub error_type: String,
    pub error_code: String,
    pub error_message: String,
    pub display_message: Option<String>,
    pub request_id: Option<String>,
    pub http_status: u16,
    pub retry_after_seconds: Option<u64>,
}

impl std::error::Error for PlaidApiError {}

impl std::fmt::Display for PlaidApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.error_code, self.display_text())?;
        if let Some(rid) = &self.request_id {
            write!(f, " (request_id: {rid})")?;
        }
        Ok(())
    }
}

impl PlaidApiError {
    pub fn display_text(&self) -> String {
        match self
            .display_message
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            Some(d) => format!("{d} ({})", self.error_message),
            None => self.error_message.clone(),
        }
    }

    pub fn is_retryable(&self) -> bool {
        if self.http_status == 429 || self.error_code == "RATE_LIMIT_EXCEEDED" {
            return true;
        }
        matches!(self.http_status, 408 | 500 | 502 | 503 | 504)
            || matches!(
                self.error_code.as_str(),
                "TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION"
                    | "INSTITUTION_NOT_RESPONDING"
                    | "INSTITUTION_UNAVAILABLE"
            )
    }

    pub fn is_reauth_required(&self) -> bool {
        self.error_code == "ITEM_LOGIN_REQUIRED" || self.error_code == "USER_PERMISSION_REVOKED"
    }
}

#[derive(Debug, Error)]
pub enum PlaidError {
    #[error("{0}")]
    Api(#[from] PlaidApiError),
    #[error("network error contacting Plaid: {0}")]
    Network(String),
    #[error("Plaid credentials are not configured (client_id and secret required for {0})")]
    NotConfigured(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("item requires re-authentication: {0}")]
    NeedsReauth(String),
    #[error("sandbox-only operation is disabled in production environment")]
    SandboxOnly,
    #[error("secret storage error: {0}")]
    Secret(String),
    #[error("browser open failed: {0}")]
    BrowserOpen(String),
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("ledger error: {0}")]
    Ledger(#[from] crate::ledger::LedgerError),
}

impl PlaidError {
    pub fn api_error_code(&self) -> Option<&str> {
        match self {
            Self::Api(e) => Some(&e.error_code),
            _ => None,
        }
    }

    pub fn is_mutation_during_pagination(&self) -> bool {
        self.api_error_code() == Some("TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION")
    }

    pub fn is_reauth_required(&self) -> bool {
        match self {
            Self::NeedsReauth(_) => true,
            Self::Api(e) => e.is_reauth_required(),
            _ => false,
        }
    }

    pub fn is_retryable_transient(&self) -> bool {
        match self {
            Self::Network(_) => true,
            Self::Api(e) => e.is_retryable(),
            _ => false,
        }
    }
}

impl From<crate::secrets::SecretError> for PlaidError {
    fn from(e: crate::secrets::SecretError) -> Self {
        PlaidError::Secret(e.to_string())
    }
}

impl From<crate::connectors::ingest::IngestError> for PlaidError {
    fn from(e: crate::connectors::ingest::IngestError) -> Self {
        match e {
            crate::connectors::ingest::IngestError::Sqlx(e) => PlaidError::Database(e),
            crate::connectors::ingest::IngestError::Ledger(e) => PlaidError::Ledger(e),
        }
    }
}

impl From<PlaidError> for crate::commands::core::CommandError {
    fn from(e: PlaidError) -> Self {
        let code = match &e {
            PlaidError::InvalidInput(_) => "validation_error",
            PlaidError::NotConfigured(_) => "plaid_not_configured",
            PlaidError::NeedsReauth(_) => "plaid_needs_reauth",
            PlaidError::SandboxOnly => "sandbox_only",
            PlaidError::Secret(_) => "secret_error",
            PlaidError::Network(_) => "network_error",
            PlaidError::BrowserOpen(_) => "browser_open_error",
            PlaidError::NotFound(_) => "not_found",
            PlaidError::Database(_) | PlaidError::Ledger(_) => "db_error",
            PlaidError::Api(api) => match api.http_status {
                429 => "plaid_rate_limited",
                _ => "plaid_api_error",
            },
        };
        // Build sanitized display string via PlaidError Display (messages are already sanitized).
        // `CommandError::new` is pub(crate); construct struct fields directly since fields are pub.
        crate::commands::core::CommandError {
            code: code.to_string(),
            message: e.to_string(),
        }
    }
}
