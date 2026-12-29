#![allow(clippy::result_large_err)]

pub mod client;
pub mod error;
pub mod scheduler;
pub mod service;
pub mod sync;
pub mod types;

use serde::{Deserialize, Serialize};

pub use crate::connectors::http::{
    BrowserOpener, RecordingBrowserOpener, RetryPolicy, SystemBrowserOpener,
};
pub use client::{
    PlaidApi, PlaidClient, PlaidClientFactory, PlaidCredentials, StorePlaidCredentials,
};
pub use error::{PlaidApiError, PlaidError};
pub use service::{learn_pfc_from_transaction_tx, row_status_finished, PlaidRuntime, PlaidService};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaidEnvironment {
    Sandbox,
    Production,
}

impl PlaidEnvironment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Production => "production",
        }
    }

    pub fn base_url(self) -> &'static str {
        match self {
            Self::Sandbox => "https://sandbox.plaid.com",
            Self::Production => "https://production.plaid.com",
        }
    }

    pub fn parse(s: &str) -> Result<Self, error::PlaidError> {
        match s {
            "sandbox" => Ok(Self::Sandbox),
            "production" => Ok(Self::Production),
            other => Err(error::PlaidError::InvalidInput(format!(
                "invalid Plaid environment '{other}' (expected sandbox or production)"
            ))),
        }
    }
}

pub fn client_secret_key(env: PlaidEnvironment) -> String {
    format!("plaid:{}:client_secret", env.as_str())
}

pub fn access_token_key(env: PlaidEnvironment, item_id: &str) -> String {
    format!("plaid:{}:item:{item_id}:access_token", env.as_str())
}
