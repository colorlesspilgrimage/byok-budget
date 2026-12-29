use serde::Serialize;
use thiserror::Error;

use crate::connectors::http::sanitize_display_message;

#[derive(Debug, Clone, Serialize)]
pub struct SimplefinApiError {
    pub status: u16,
    pub message: String,
}

impl std::error::Error for SimplefinApiError {}

impl std::fmt::Display for SimplefinApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HTTP {}: {}", self.status, self.message)
    }
}

#[derive(Debug, Error)]
pub enum SimplefinError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("SimpleFIN is not configured: {0}")]
    NotConfigured(String),
    #[error("SimpleFIN requires re-authentication: {0}")]
    NeedsReauth(String),
    #[error("{0}")]
    PaymentRequired(String),
    #[error("SimpleFIN rate limited the request: {0}")]
    RateLimited(String),
    #[error("SimpleFIN API error ({0})")]
    Api(#[from] SimplefinApiError),
    #[error("network error contacting SimpleFIN: {0}")]
    Network(String),
    #[error("secret storage error: {0}")]
    Secret(String),
    #[error("browser open failed: {0}")]
    BrowserOpen(String),
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("database error: {0}")]
    Db(#[from] crate::db::DbError),
    #[error("ledger error: {0}")]
    Ledger(#[from] crate::ledger::LedgerError),
}

impl SimplefinError {
    pub fn api_status(&self) -> Option<u16> {
        match self {
            Self::Api(e) => Some(e.status),
            Self::PaymentRequired(_) => Some(402),
            Self::RateLimited(_) => Some(429),
            Self::NeedsReauth(_) => Some(403),
            _ => None,
        }
    }

    pub fn error_code(&self) -> Option<String> {
        match self {
            Self::Api(e) => Some(format!("HTTP_{}", e.status)),
            Self::PaymentRequired(_) => Some("HTTP_402".into()),
            Self::RateLimited(_) => Some("HTTP_429".into()),
            Self::NeedsReauth(_) => Some("HTTP_403".into()),
            Self::Network(_) => Some("NETWORK_ERROR".into()),
            _ => None,
        }
    }

    pub fn is_reauth_required(&self) -> bool {
        matches!(self, Self::NeedsReauth(_))
    }
}

impl From<crate::secrets::SecretError> for SimplefinError {
    fn from(e: crate::secrets::SecretError) -> Self {
        Self::Secret(e.to_string())
    }
}

impl From<crate::connectors::ingest::IngestError> for SimplefinError {
    fn from(e: crate::connectors::ingest::IngestError) -> Self {
        match e {
            crate::connectors::ingest::IngestError::Sqlx(e) => SimplefinError::Database(e),
            crate::connectors::ingest::IngestError::Ledger(e) => SimplefinError::Ledger(e),
        }
    }
}

impl From<SimplefinError> for crate::commands::core::CommandError {
    fn from(e: SimplefinError) -> Self {
        let code = match &e {
            SimplefinError::InvalidInput(_) => "validation_error",
            SimplefinError::NotFound(_) => "not_found",
            SimplefinError::NotConfigured(_) => "simplefin_not_configured",
            SimplefinError::NeedsReauth(_) => "simplefin_needs_reauth",
            SimplefinError::PaymentRequired(_) => "simplefin_payment_required",
            SimplefinError::RateLimited(_) => "simplefin_rate_limited",
            SimplefinError::Api(_) => "simplefin_api_error",
            SimplefinError::Network(_) => "network_error",
            SimplefinError::Secret(_) => "secret_error",
            SimplefinError::BrowserOpen(_) => "browser_open_error",
            SimplefinError::Database(_) | SimplefinError::Db(_) | SimplefinError::Ledger(_) => {
                "db_error"
            }
        };
        crate::commands::core::CommandError {
            code: code.to_string(),
            message: sanitize_display_message(&e.to_string(), &[]),
        }
    }
}
