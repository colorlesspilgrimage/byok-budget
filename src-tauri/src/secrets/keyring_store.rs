use keyring::Entry;

use super::{validate_secret_key, SecretError, SecretStore, SERVICE_NAME};

#[derive(Debug, Default)]
pub struct KeyringSecretStore;

impl KeyringSecretStore {
    pub fn new() -> Self {
        Self
    }

    fn entry(&self, namespace_key: &str) -> Result<Entry, SecretError> {
        validate_secret_key(namespace_key)?;
        Entry::new(SERVICE_NAME, namespace_key)
            .map_err(|e| SecretError::KeyringUnavailable(e.to_string()))
    }

    /// Probe that the OS Secret Service is reachable and writable by doing a random roundtrip.
    pub fn probe(&self) -> Result<(), SecretError> {
        let probe_key = format!("probe:{}", uuid::Uuid::new_v4());
        let probe_value = format!("{}", uuid::Uuid::new_v4());
        self.set_secret(&probe_key, &probe_value)?;
        let read_back = self.get_secret(&probe_key);
        let _ = self.delete_secret(&probe_key);
        match read_back? {
            Some(v) if v == probe_value => Ok(()),
            _ => Err(SecretError::KeyringUnavailable(
                "keyring roundtrip probe value mismatch".to_string(),
            )),
        }
    }
}

impl SecretStore for KeyringSecretStore {
    fn set_secret(&self, namespace_key: &str, value: &str) -> Result<(), SecretError> {
        if value.is_empty() {
            return Err(SecretError::InvalidInput(
                "secret value must not be empty".to_string(),
            ));
        }
        self.entry(namespace_key)?
            .set_password(value)
            .map_err(|e| SecretError::Keyring(e.to_string()))
    }

    fn get_secret(&self, namespace_key: &str) -> Result<Option<String>, SecretError> {
        match self.entry(namespace_key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError::Keyring(e.to_string())),
        }
    }

    fn delete_secret(&self, namespace_key: &str) -> Result<(), SecretError> {
        match self.entry(namespace_key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError::Keyring(e.to_string())),
        }
    }
}
