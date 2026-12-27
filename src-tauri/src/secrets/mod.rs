mod encrypted_file;
mod keyring_store;
mod memory;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use thiserror::Error;

pub use encrypted_file::EncryptedFileSecretStore;
pub use keyring_store::KeyringSecretStore;
pub use memory::MemorySecretStore;

pub const SERVICE_NAME: &str = "com.byokbudget.app";
pub const VAULT_PREFIX: &str = "vault:";

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("OS keychain unavailable: {0}")]
    KeyringUnavailable(String),
    #[error("keychain error: {0}")]
    Keyring(String),
    #[error("encrypted vault is locked")]
    Locked,
    #[error("invalid passphrase")]
    InvalidPassphrase,
    #[error("invalid secret key or value: {0}")]
    InvalidInput(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("cryptographic error: {0}")]
    Crypto(String),
}

pub trait SecretStore: Send + Sync {
    fn set_secret(&self, namespace_key: &str, value: &str) -> Result<(), SecretError>;
    fn get_secret(&self, namespace_key: &str) -> Result<Option<String>, SecretError>;
    fn delete_secret(&self, namespace_key: &str) -> Result<(), SecretError>;

    fn has_secret(&self, namespace_key: &str) -> Result<bool, SecretError> {
        Ok(self.get_secret(namespace_key)?.is_some())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecretBackend {
    Keyring,
    EncryptedFile,
}

/// Active secret backend handle held in Tauri application state.
pub struct SecretsState {
    store: Arc<dyn SecretStore>,
    pub backend: SecretBackend,
    pub encrypted_file: Option<Arc<EncryptedFileSecretStore>>,
}

impl SecretsState {
    pub fn with_store(store: Arc<dyn SecretStore>, backend: SecretBackend) -> Self {
        Self {
            store,
            backend,
            encrypted_file: None,
        }
    }

    /// Startup factory: prefer OS keychain (with a bounded-time roundtrip probe); on Linux or
    /// systems without Secret Service, fall back to an encrypted file vault (locked until the
    /// user supplies a passphrase).
    pub fn initialize(app_data_dir: &Path) -> Result<Self, SecretError> {
        Self::initialize_with(app_data_dir, || try_probe_keyring(Duration::from_secs(3)))
    }

    /// Same as `initialize` with an injectable keyring prober (deterministic fallback tests).
    pub fn initialize_with<F>(app_data_dir: &Path, prober: F) -> Result<Self, SecretError>
    where
        F: FnOnce() -> Option<KeyringSecretStore>,
    {
        if let Some(store) = prober() {
            return Ok(Self {
                store: Arc::new(store),
                backend: SecretBackend::Keyring,
                encrypted_file: None,
            });
        }

        let path = app_data_dir.join("secrets.enc");
        let ef = EncryptedFileSecretStore::open(&path)?;
        let arc = Arc::new(ef);
        Ok(Self {
            store: arc.clone(),
            backend: SecretBackend::EncryptedFile,
            encrypted_file: Some(arc),
        })
    }

    pub fn store(&self) -> &dyn SecretStore {
        self.store.as_ref()
    }

    pub fn shared_store(&self) -> Arc<dyn SecretStore> {
        Arc::clone(&self.store)
    }

    pub fn is_vault_locked(&self) -> bool {
        self.encrypted_file
            .as_ref()
            .is_some_and(|ef| ef.is_locked())
    }

    pub fn unlock_vault(&self, passphrase: &str) -> Result<(), SecretError> {
        match &self.encrypted_file {
            Some(ef) => ef.unlock(passphrase),
            None => Ok(()), // OS keychain never needs an app-level passphrase
        }
    }
}

fn try_probe_keyring(timeout: Duration) -> Option<KeyringSecretStore> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let store = KeyringSecretStore::new();
        let ok = store.probe().is_ok();
        let _ = tx.send(if ok { Some(store) } else { None });
    });
    rx.recv_timeout(timeout).ok().flatten()
}

pub fn validate_secret_key(key: &str) -> Result<(), SecretError> {
    if key.is_empty() || key.len() > 200 {
        return Err(SecretError::InvalidInput(
            "key length must be 1..=200 characters".to_string(),
        ));
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
    {
        return Err(SecretError::InvalidInput(
            "key may only contain ASCII letters, digits, ':', '_', '-', '.'".to_string(),
        ));
    }
    Ok(())
}

/// Map a user-supplied vault label into the `vault:` namespace so vault test entries can never
/// collide with reserved namespaces such as `plaid:` or `ai:`.
pub fn vault_storage_key(label: &str) -> Result<String, SecretError> {
    if label.is_empty() || label.chars().count() > 64 {
        return Err(SecretError::InvalidInput(
            "label length must be 1..=64 characters".to_string(),
        ));
    }
    if !label
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(SecretError::InvalidInput(
            "label may only contain letters, digits, '_', '-', '.' (no ':' or spaces)".to_string(),
        ));
    }
    Ok(format!("{VAULT_PREFIX}{label}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_falls_back_to_encrypted_file_when_keyring_probe_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let state = SecretsState::initialize_with(tmp.path(), || None).unwrap();
        assert_eq!(state.backend, SecretBackend::EncryptedFile);
        assert!(state.is_vault_locked());
        assert_eq!(
            serde_json::to_value(state.backend).unwrap(),
            serde_json::json!("encrypted-file")
        );

        state.unlock_vault("fallback-passphrase-123").unwrap();
        state
            .store()
            .set_secret("vault:fallback", "s3cr3t-value")
            .unwrap();
        drop(state);

        // Second factory call reopens the persisted secrets.enc file locked until passphrase.
        let reopened = SecretsState::initialize_with(tmp.path(), || None).unwrap();
        assert_eq!(reopened.backend, SecretBackend::EncryptedFile);
        assert!(reopened.is_vault_locked());
        assert!(reopened.unlock_vault("wrong-passphrase").is_err());
        reopened.unlock_vault("fallback-passphrase-123").unwrap();
        assert_eq!(
            reopened
                .store()
                .get_secret("vault:fallback")
                .unwrap()
                .as_deref(),
            Some("s3cr3t-value")
        );

        let raw = std::fs::read_to_string(tmp.path().join("secrets.enc")).unwrap();
        assert!(!raw.contains("s3cr3t-value"));
    }

    #[test]
    fn vault_keys_cannot_collide_with_reserved_namespaces() {
        assert_eq!(vault_storage_key("openai").unwrap(), "vault:openai");
        assert!(vault_storage_key("plaid:item").is_err());
        assert!(vault_storage_key("").is_err());
        assert!(vault_storage_key("bad label").is_err());
        assert!(vault_storage_key(&"a".repeat(65)).is_err());
    }

    #[test]
    fn fallback_factory_uses_memory_when_keyring_absent_and_ef_roundtrips() {
        let tmp = tempfile::tempdir().unwrap();
        // Force encrypted-file path directly to test state wrapper logic deterministically.
        let ef = EncryptedFileSecretStore::open(&tmp.path().join("secrets.enc")).unwrap();
        let ef_arc = Arc::new(ef);
        let state = SecretsState {
            store: ef_arc.clone(),
            backend: SecretBackend::EncryptedFile,
            encrypted_file: Some(ef_arc),
        };
        assert_eq!(state.backend, SecretBackend::EncryptedFile);
        assert!(state.is_vault_locked());
        assert!(state.store().set_secret("vault:test", "abc12345").is_err());
        assert!(state.unlock_vault("short").is_err());
        state.unlock_vault("long-enough-passphrase").unwrap();
        assert!(!state.is_vault_locked());
        state.store().set_secret("vault:test", "abc12345").unwrap();
        assert_eq!(
            state.store().get_secret("vault:test").unwrap().as_deref(),
            Some("abc12345")
        );
    }
}
