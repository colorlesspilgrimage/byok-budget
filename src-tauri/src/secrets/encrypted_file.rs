use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{validate_secret_key, SecretError, SecretStore};

const FILE_VERSION: u32 = 1;
const VERIFIER_AAD: &[u8] = b"byok-budget:verifier:v1";
const VERIFIER_PLAIN: &[u8] = b"byok-budget-secret-vault-ok";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedBlob {
    nonce_b64: String,
    ciphertext_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedFileFormat {
    version: u32,
    salt_b64: String,
    verifier: Option<EncryptedBlob>,
    entries: HashMap<String, EncryptedBlob>,
}

struct VaultState {
    salt: [u8; 16],
    verifier: Option<EncryptedBlob>,
    entries: HashMap<String, EncryptedBlob>,
    key: Option<Zeroizing<[u8; 32]>>,
}

pub struct EncryptedFileSecretStore {
    path: PathBuf,
    state: Mutex<VaultState>,
}

impl EncryptedFileSecretStore {
    /// Open an existing `secrets.enc` file (locked until `unlock` is called), or initialize a
    /// fresh in-memory vault at `path` that will be written on first unlock.
    pub fn open(path: &Path) -> Result<Self, SecretError> {
        let state = if path.exists() {
            let raw = std::fs::read_to_string(path)?;
            let parsed: EncryptedFileFormat = serde_json::from_str(&raw)?;
            if parsed.version != FILE_VERSION {
                return Err(SecretError::InvalidInput(format!(
                    "unsupported secrets.enc version {}",
                    parsed.version
                )));
            }
            let salt_bytes = B64
                .decode(&parsed.salt_b64)
                .map_err(|e| SecretError::Crypto(format!("invalid salt base64: {e}")))?;
            if salt_bytes.len() != 16 {
                return Err(SecretError::Crypto("salt must be 16 bytes".to_string()));
            }
            let mut salt = [0u8; 16];
            salt.copy_from_slice(&salt_bytes);
            VaultState {
                salt,
                verifier: parsed.verifier,
                entries: parsed.entries,
                key: None,
            }
        } else {
            let mut salt = [0u8; 16];
            OsRng.fill_bytes(&mut salt);
            VaultState {
                salt,
                verifier: None,
                entries: HashMap::new(),
                key: None,
            }
        };

        Ok(Self {
            path: path.to_path_buf(),
            state: Mutex::new(state),
        })
    }

    pub fn create_with_passphrase(path: &Path, passphrase: &str) -> Result<Self, SecretError> {
        let store = Self::open(path)?;
        store.unlock(passphrase)?;
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_locked(&self) -> bool {
        self.state.lock().map(|s| s.key.is_none()).unwrap_or(true)
    }

    pub fn is_initialized(&self) -> bool {
        self.state
            .lock()
            .map(|s| s.verifier.is_some())
            .unwrap_or(false)
    }

    /// Unlock with Argon2id(passphrase, salt). Initializes the vault on first unlock.
    pub fn unlock(&self, passphrase: &str) -> Result<(), SecretError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| SecretError::Crypto("vault mutex poisoned".to_string()))?;
        if state.key.is_some() {
            if passphrase.is_empty() {
                return Err(SecretError::InvalidPassphrase);
            }
            let derived = derive_key(passphrase, &state.salt)?;
            let valid = if let Some(verifier) = &state.verifier {
                decrypt_blob(&derived, verifier, VERIFIER_AAD)
                    .map(|plain| plain == VERIFIER_PLAIN)
                    .unwrap_or(false)
            } else {
                state.key.as_ref().is_some_and(|k| **k == *derived)
            };
            return if valid {
                Ok(())
            } else {
                Err(SecretError::InvalidPassphrase)
            };
        }
        if passphrase.is_empty() {
            return Err(SecretError::InvalidPassphrase);
        }
        if state.verifier.is_none() && passphrase.chars().count() < 8 {
            return Err(SecretError::InvalidInput(
                "new vault passphrase must be at least 8 characters".to_string(),
            ));
        }

        let derived = derive_key(passphrase, &state.salt)?;
        if let Some(verifier) = &state.verifier {
            let plain = decrypt_blob(&derived, verifier, VERIFIER_AAD)
                .map_err(|_| SecretError::InvalidPassphrase)?;
            if plain != VERIFIER_PLAIN {
                return Err(SecretError::InvalidPassphrase);
            }
        } else {
            state.verifier = Some(encrypt_blob(&derived, VERIFIER_PLAIN, VERIFIER_AAD)?);
        }

        state.key = Some(derived);
        self.persist(&state)
    }

    fn persist(&self, state: &VaultState) -> Result<(), SecretError> {
        let format = EncryptedFileFormat {
            version: FILE_VERSION,
            salt_b64: B64.encode(state.salt),
            verifier: state.verifier.clone(),
            entries: state.entries.clone(),
        };
        let json = serde_json::to_vec_pretty(&format)?;
        let tmp = self.path.with_extension("enc.tmp");

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &self.path)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    fn active_key(state: &VaultState) -> Result<Zeroizing<[u8; 32]>, SecretError> {
        state.key.clone().ok_or(SecretError::Locked)
    }
}

impl SecretStore for EncryptedFileSecretStore {
    fn set_secret(&self, namespace_key: &str, value: &str) -> Result<(), SecretError> {
        validate_secret_key(namespace_key)?;
        if value.is_empty() {
            return Err(SecretError::InvalidInput(
                "secret value must not be empty".to_string(),
            ));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| SecretError::Crypto("vault mutex poisoned".to_string()))?;
        let key = Self::active_key(&state)?;
        let blob = encrypt_blob(&key, value.as_bytes(), namespace_key.as_bytes())?;
        state.entries.insert(namespace_key.to_string(), blob);
        self.persist(&state)
    }

    fn get_secret(&self, namespace_key: &str) -> Result<Option<String>, SecretError> {
        validate_secret_key(namespace_key)?;
        let state = self
            .state
            .lock()
            .map_err(|_| SecretError::Crypto("vault mutex poisoned".to_string()))?;
        let key = Self::active_key(&state)?;
        match state.entries.get(namespace_key) {
            Some(blob) => {
                let plain = decrypt_blob(&key, blob, namespace_key.as_bytes())?;
                String::from_utf8(plain)
                    .map(Some)
                    .map_err(|_| SecretError::Crypto("decrypted value is not UTF-8".to_string()))
            }
            None => Ok(None),
        }
    }

    fn delete_secret(&self, namespace_key: &str) -> Result<(), SecretError> {
        validate_secret_key(namespace_key)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| SecretError::Crypto("vault mutex poisoned".to_string()))?;
        Self::active_key(&state)?;
        state.entries.remove(namespace_key);
        self.persist(&state)
    }
}

fn derive_key(passphrase: &str, salt: &[u8; 16]) -> Result<Zeroizing<[u8; 32]>, SecretError> {
    // OWASP minimum Argon2id profile: 19 MiB memory, 2 iterations, 1 lane, 32-byte output.
    let params = Params::new(19_456, 2, 1, Some(32))
        .map_err(|e| SecretError::Crypto(format!("argon2 params: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *out)
        .map_err(|e| SecretError::Crypto(format!("argon2id kdf: {e}")))?;
    Ok(out)
}

fn encrypt_blob(
    key: &[u8; 32],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<EncryptedBlob, SecretError> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| SecretError::Crypto(format!("aes init: {e}")))?;
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|e| SecretError::Crypto(format!("aes-gcm encrypt: {e}")))?;
    Ok(EncryptedBlob {
        nonce_b64: B64.encode(nonce_bytes),
        ciphertext_b64: B64.encode(ct),
    })
}

fn decrypt_blob(key: &[u8; 32], blob: &EncryptedBlob, aad: &[u8]) -> Result<Vec<u8>, SecretError> {
    let nonce_bytes = B64
        .decode(&blob.nonce_b64)
        .map_err(|e| SecretError::Crypto(format!("nonce base64: {e}")))?;
    if nonce_bytes.len() != 12 {
        return Err(SecretError::Crypto("nonce must be 12 bytes".to_string()));
    }
    let ct = B64
        .decode(&blob.ciphertext_b64)
        .map_err(|e| SecretError::Crypto(format!("ciphertext base64: {e}")))?;
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| SecretError::Crypto(format!("aes init: {e}")))?;
    cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: ct.as_slice(),
                aad,
            },
        )
        .map_err(|_| SecretError::Crypto("ciphertext authentication failed".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_roundtrip_wrong_pass_delete_and_no_plaintext_on_disk() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("secrets.enc");
        let secret = "sk-live-ULTRA_SECRET_PLAINTEXT_VALUE_12345";

        {
            let store = EncryptedFileSecretStore::create_with_passphrase(&path, "correct horse")?;
            assert!(!store.is_locked());
            assert!(store.get_secret("ai:key").unwrap().is_none());
            store.set_secret("ai:key", secret)?;
            assert!(store.has_secret("ai:key")?);
            assert_eq!(store.get_secret("ai:key")?.as_deref(), Some(secret));

            // Persisted file must never contain plaintext.
            let raw = std::fs::read_to_string(&path)?;
            assert!(!raw.contains(secret));
            assert!(!raw.contains("ULTRA_SECRET"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    std::fs::metadata(&path)?.permissions().mode() & 0o777,
                    0o600
                );
            }

            store.delete_secret("ai:key")?;
            assert!(!store.has_secret("ai:key")?);
            store.set_secret("ai:key", secret)?;
        }

        // Reopen locked -> rejects access before unlock.
        let locked = EncryptedFileSecretStore::open(&path)?;
        assert!(locked.is_locked());
        assert!(matches!(
            locked.get_secret("ai:key"),
            Err(SecretError::Locked)
        ));

        // Wrong passphrase fails verification.
        assert!(matches!(
            locked.unlock("wrong passphrase"),
            Err(SecretError::InvalidPassphrase)
        ));
        assert!(locked.is_locked());

        // Correct passphrase unlocks and decrypts persisted ciphertext.
        locked.unlock("correct horse")?;
        assert_eq!(locked.get_secret("ai:key")?.as_deref(), Some(secret));

        // Already unlocked: a wrong second passphrase must still fail verification.
        assert!(matches!(
            locked.unlock("definitely wrong passphrase"),
            Err(SecretError::InvalidPassphrase)
        ));
        assert!(matches!(
            locked.unlock(""),
            Err(SecretError::InvalidPassphrase)
        ));
        assert_eq!(locked.get_secret("ai:key")?.as_deref(), Some(secret));
        // Correct second passphrase remains a no-op success.
        locked.unlock("correct horse")?;
        Ok(())
    }

    #[test]
    fn tampered_ciphertext_fails_authentication() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("secrets.enc");
        let store = EncryptedFileSecretStore::create_with_passphrase(&path, "password-123")?;
        store.set_secret("plaid:item1", "access-sandbox-abcdef")?;
        drop(store);

        // Flip a ciphertext byte in the JSON file (swap last char of ciphertext_b64).
        let mut parsed: EncryptedFileFormat =
            serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        let blob = parsed.entries.get_mut("plaid:item1").unwrap();
        let mut raw_ct = B64.decode(&blob.ciphertext_b64)?;
        raw_ct[0] ^= 0x01;
        blob.ciphertext_b64 = B64.encode(raw_ct);
        std::fs::write(&path, serde_json::to_vec_pretty(&parsed)?)?;

        let reopened = EncryptedFileSecretStore::open(&path)?;
        reopened.unlock("password-123")?;
        assert!(reopened.get_secret("plaid:item1").is_err());
        Ok(())
    }
}
