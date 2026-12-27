use std::sync::Mutex;

use super::{validate_secret_key, SecretError, SecretStore};

/// Deterministic in-memory store for unit tests and non-keychain CI environments.
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    entries: Mutex<std::collections::HashMap<String, String>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.lock().map(|m| m.is_empty()).unwrap_or(true)
    }
}

impl SecretStore for MemorySecretStore {
    fn set_secret(&self, namespace_key: &str, value: &str) -> Result<(), SecretError> {
        validate_secret_key(namespace_key)?;
        if value.is_empty() {
            return Err(SecretError::InvalidInput(
                "secret value must not be empty".to_string(),
            ));
        }
        let mut map = self
            .entries
            .lock()
            .map_err(|_| SecretError::Crypto("memory store mutex poisoned".to_string()))?;
        map.insert(namespace_key.to_string(), value.to_string());
        Ok(())
    }

    fn get_secret(&self, namespace_key: &str) -> Result<Option<String>, SecretError> {
        validate_secret_key(namespace_key)?;
        let map = self
            .entries
            .lock()
            .map_err(|_| SecretError::Crypto("memory store mutex poisoned".to_string()))?;
        Ok(map.get(namespace_key).cloned())
    }

    fn delete_secret(&self, namespace_key: &str) -> Result<(), SecretError> {
        validate_secret_key(namespace_key)?;
        let mut map = self
            .entries
            .lock()
            .map_err(|_| SecretError::Crypto("memory store mutex poisoned".to_string()))?;
        map.remove(namespace_key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::SecretStore;

    #[test]
    fn memory_roundtrip_and_delete() {
        let store = MemorySecretStore::new();
        assert!(store.get_secret("ai:openai").unwrap().is_none());
        store.set_secret("ai:openai", "sk-test-12345678").unwrap();
        assert!(store.has_secret("ai:openai").unwrap());
        assert_eq!(
            store.get_secret("ai:openai").unwrap().as_deref(),
            Some("sk-test-12345678")
        );
        store.delete_secret("ai:openai").unwrap();
        assert!(!store.has_secret("ai:openai").unwrap());
        store.delete_secret("ai:openai").unwrap(); // idempotent
        assert!(store.set_secret("bad key", "x").is_err());
    }
}
