use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use crate::db::Db;
use crate::ledger::{new_id, now_iso, LedgerError};

pub const BACKUP_MAGIC: &[u8; 8] = b"BBKP0001";
pub const ARGON2_M_COST: u32 = 19_456; // 19 MiB
pub const ARGON2_T_COST: u32 = 2;
pub const ARGON2_P_COST: u32 = 1;
const MAX_MANIFEST_BYTES: u32 = 64 * 1024;
const MAX_ENCRYPTED_BACKUP_BYTES: u64 = 512 * 1024 * 1024;
pub const MIN_BACKUP_PASSPHRASE_CHARS: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupKdfParams {
    pub algo: String,
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub app_version: String,
    pub created_at: String,
    pub schema_version: i64,
    pub kdf: BackupKdfParams,
    pub salt_b64: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBackupResult {
    pub path: String,
    pub size_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInspection {
    pub app_version: String,
    pub created_at: String,
    pub schema_version: i64,
    pub budget_names: Vec<String>,
    pub budget_count: i64,
    pub account_count: i64,
    pub transaction_count: i64,
    pub category_count: i64,
    pub earliest_txn_date: Option<String>,
    pub latest_txn_date: Option<String>,
    pub file_size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub mode: String,
    pub pre_restore_backup_path: String,
    pub restored_budget_names: Vec<String>,
    pub restored_budget_count: i64,
    pub restored_transaction_count: i64,
}

fn derive_key(
    passphrase: &str,
    salt: &[u8; 16],
    kdf: &BackupKdfParams,
) -> Result<[u8; 32], LedgerError> {
    if kdf.algo != "argon2id" {
        return Err(LedgerError::validation(format!(
            "unsupported backup KDF '{}'",
            kdf.algo
        )));
    }
    // Bound KDF parameters from untrusted manifests to avoid memory/CPU exhaustion.
    if kdf.m_cost < 8_192
        || kdf.m_cost > 262_144
        || kdf.t_cost < 1
        || kdf.t_cost > 10
        || kdf.p_cost < 1
        || kdf.p_cost > 4
    {
        return Err(LedgerError::validation(
            "unsupported Argon2 KDF parameters in backup manifest",
        ));
    }
    let params = Params::new(kdf.m_cost, kdf.t_cost, kdf.p_cost, Some(32))
        .map_err(|e| LedgerError::validation(format!("argon2 params: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; 32];
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut out)
        .map_err(|e| LedgerError::validation(format!("argon2id key derivation failed: {e}")))?;
    Ok(out)
}

struct DecryptedBackup {
    manifest: BackupManifest,
    bytes: Vec<u8>,
    file_size: u64,
}

fn parse_and_decrypt(path: &str, passphrase: &str) -> Result<DecryptedBackup, LedgerError> {
    if passphrase.is_empty() {
        return Err(LedgerError::validation("passphrase must not be empty"));
    }
    let meta = std::fs::metadata(path)
        .map_err(|e| LedgerError::validation(format!("cannot read backup file '{path}': {e}")))?;
    if meta.len() > MAX_ENCRYPTED_BACKUP_BYTES {
        return Err(LedgerError::validation(
            "backup file is too large (max 512 MiB)",
        ));
    }
    let raw = std::fs::read(path)
        .map_err(|e| LedgerError::validation(format!("cannot read backup file '{path}': {e}")))?;
    if raw.len() < 8 + 4 + 12 + 16 {
        return Err(LedgerError::validation(
            "file is too small to be a valid BBKP0001 backup",
        ));
    }
    if &raw[..8] != BACKUP_MAGIC {
        return Err(LedgerError::validation(
            "corrupted backup header: bad magic (expected BBKP0001)",
        ));
    }
    let mlen = u32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]);
    if mlen == 0 || mlen > MAX_MANIFEST_BYTES {
        return Err(LedgerError::validation("corrupted backup manifest length"));
    }
    let header_end = 12usize + mlen as usize;
    if header_end + 12 + 16 > raw.len() {
        return Err(LedgerError::validation(
            "corrupted backup: truncated manifest or payload",
        ));
    }
    let header_bytes = &raw[..header_end];
    let manifest: BackupManifest = serde_json::from_slice(&raw[12..header_end])
        .map_err(|e| LedgerError::validation(format!("corrupted backup manifest JSON: {e}")))?;
    if manifest.kdf.algo != "argon2id" {
        return Err(LedgerError::validation(
            "unsupported KDF in backup manifest",
        ));
    }
    let salt_vec = B64
        .decode(&manifest.salt_b64)
        .map_err(|_| LedgerError::validation("corrupted backup manifest salt"))?;
    if salt_vec.len() != 16 {
        return Err(LedgerError::validation(
            "corrupted backup manifest salt length",
        ));
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&salt_vec);

    let nonce_bytes = &raw[header_end..header_end + 12];
    let ciphertext = &raw[header_end + 12..];
    let key = derive_key(passphrase, &salt, &manifest.kdf)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| LedgerError::validation(format!("cipher init failed: {e}")))?;
    let plain = cipher
        .decrypt(
            Nonce::from_slice(nonce_bytes),
            Payload {
                msg: ciphertext,
                aad: header_bytes,
            },
        )
        .map_err(|_| {
            LedgerError::validation(
                "decryption failed: wrong passphrase or tampered/corrupted backup data",
            )
        })?;
    if plain.len() < 100 || &plain[..15] != b"SQLite format 3" {
        return Err(LedgerError::validation(
            "decrypted payload is not a valid SQLite database",
        ));
    }
    Ok(DecryptedBackup {
        manifest,
        bytes: plain,
        file_size: raw.len() as u64,
    })
}

fn set_mode(path: &Path, mode: u32) -> Result<(), LedgerError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|e| {
            LedgerError::validation(format!("chmod failed for {}: {e}", path.display()))
        })?;
    }
    Ok(())
}

fn private_tempdir_in(parent: &Path, prefix: &str) -> Result<tempfile::TempDir, LedgerError> {
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(parent)
        .map_err(|e| LedgerError::validation(format!("create temp dir failed: {e}")))?;
    set_mode(dir.path(), 0o700)?;
    Ok(dir)
}

/// Write decrypted bytes to a private (0600) file inside a 0700 TempDir.
/// The returned TempDir is an RAII guard: dropping it removes the plaintext DB on ALL paths.
fn write_plaintext_temp(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, LedgerError> {
    let path = dir.join(name);
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&path)
            .map_err(|e| LedgerError::validation(format!("write temp db failed: {e}")))?;
        f.write_all(bytes)
            .and_then(|_| f.sync_all())
            .map_err(|e| LedgerError::validation(format!("write temp db failed: {e}")))?;
    }
    set_mode(&path, 0o600)?;
    Ok(path)
}

async fn open_immutable_sqlite(path: &Path) -> Result<sqlx::SqlitePool, LedgerError> {
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .immutable(true)
        .create_if_missing(false);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .map_err(|e| LedgerError::validation(format!("open decrypted SQLite failed: {e}")))
}

pub async fn create_encrypted_backup(
    db: &Db,
    app_version: &str,
    path: &str,
    passphrase: &str,
) -> Result<CreateBackupResult, LedgerError> {
    if passphrase.chars().count() < MIN_BACKUP_PASSPHRASE_CHARS {
        return Err(LedgerError::validation(format!(
            "passphrase must be at least {MIN_BACKUP_PASSPHRASE_CHARS} characters"
        )));
    }
    let dest = PathBuf::from(path);
    if dest.as_os_str().is_empty() {
        return Err(LedgerError::validation(
            "backup destination path is required",
        ));
    }
    let dest_parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dest_parent)
        .map_err(|e| LedgerError::validation(format!("cannot create destination folder: {e}")))?;

    // Snapshot via VACUUM INTO into a private temp directory (never raw-copy a live WAL DB).
    let tmp_dir = private_tempdir_in(db.app_data_dir(), ".bbkp-snapshot-")?;
    let snap_path = tmp_dir.path().join("snapshot.sqlite");
    let escaped = snap_path.to_string_lossy().replace('\'', "''");
    sqlx::query(&format!("VACUUM INTO '{escaped}'"))
        .execute(db.pool())
        .await?;
    set_mode(&snap_path, 0o600)?;
    let schema_version: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
    )
    .fetch_one(db.pool())
    .await?;

    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let kdf = BackupKdfParams {
        algo: "argon2id".to_string(),
        m_cost: ARGON2_M_COST,
        t_cost: ARGON2_T_COST,
        p_cost: ARGON2_P_COST,
    };
    let manifest = BackupManifest {
        app_version: app_version.to_string(),
        created_at: now_iso(),
        schema_version,
        kdf: kdf.clone(),
        salt_b64: B64.encode(salt),
    };
    let manifest_bytes = serde_json::to_vec(&manifest)
        .map_err(|e| LedgerError::validation(format!("serialize manifest failed: {e}")))?;
    let mlen = manifest_bytes.len() as u32;

    let mut header = Vec::with_capacity(12 + manifest_bytes.len());
    header.extend_from_slice(BACKUP_MAGIC);
    header.extend_from_slice(&mlen.to_be_bytes());
    header.extend_from_slice(&manifest_bytes);

    let pass_owned = passphrase.to_string();
    let dest_parent_cb = dest_parent.clone();
    let dest_cb = dest.clone();
    let res_pair = tokio::task::spawn_blocking(move || -> Result<(u64, String), LedgerError> {
        let plain = std::fs::read(&snap_path)
            .map_err(|e| LedgerError::validation(format!("read snapshot failed: {e}")))?;
        let key = derive_key(&pass_owned, &salt, &kdf)?;
        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|e| LedgerError::validation(format!("cipher init failed: {e}")))?;
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &plain,
                    aad: &header,
                },
            )
            .map_err(|e| LedgerError::validation(format!("backup encryption failed: {e}")))?;
        drop(plain);

        let mut out_bytes = header;
        out_bytes.extend_from_slice(&nonce_bytes);
        out_bytes.extend_from_slice(&ciphertext);
        let out_len = out_bytes.len() as u64;

        let tmp_out = dest_parent_cb.join(format!(".bbkp-out-{}.tmp", new_id()));
        write_plaintext_temp(
            tmp_out.parent().unwrap_or_else(|| Path::new(".")),
            tmp_out.file_name().unwrap().to_str().unwrap(),
            &out_bytes,
        )?;
        std::fs::rename(&tmp_out, &dest_cb)
            .map_err(|e| LedgerError::validation(format!("finalize backup write failed: {e}")))?;
        set_mode(&dest_cb, 0o600)?;
        Ok((out_len, manifest.created_at.clone()))
    })
    .await
    .map_err(|e| LedgerError::validation(format!("backup encrypt task failed: {e}")))??;
    drop(tmp_dir); // removes plaintext snapshot immediately
    let (size_bytes, created_at) = res_pair;

    Ok(CreateBackupResult {
        path: dest.to_string_lossy().into_owned(),
        size_bytes,
        created_at,
    })
}

pub async fn inspect_encrypted_backup(
    db: &Db,
    path: &str,
    passphrase: &str,
) -> Result<BackupInspection, LedgerError> {
    // Private 0700 temp dir + 0600 decrypted DB, removed by RAII on all exit paths.
    let tmp_dir = private_tempdir_in(db.app_data_dir(), ".bbkp-inspect-")?;
    let tmp_path = tmp_dir.path().to_path_buf();
    let p_owned = path.to_string();
    let pass_owned = passphrase.to_string();
    let (snap_path, manifest, file_size) = tokio::task::spawn_blocking(
        move || -> Result<(PathBuf, BackupManifest, u64), LedgerError> {
            let decrypted = parse_and_decrypt(&p_owned, &pass_owned)?;
            let size = decrypted.file_size;
            let man = decrypted.manifest.clone();
            let p = write_plaintext_temp(&tmp_path, "inspect.sqlite", &decrypted.bytes)?;
            Ok((p, man, size))
        },
    )
    .await
    .map_err(|e| LedgerError::validation(format!("backup inspect task failed: {e}")))??;

    let pool = open_immutable_sqlite(&snap_path).await?;
    let meta_result: Result<BackupInspection, LedgerError> = async {
        let budgets: Vec<String> = sqlx::query_scalar("SELECT name FROM budgets ORDER BY created_at ASC")
            .fetch_all(&pool)
            .await?;
        let budget_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM budgets")
            .fetch_one(&pool)
            .await?;
        let account_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts")
            .fetch_one(&pool)
            .await?;
        let transaction_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM transactions")
            .fetch_one(&pool)
            .await?;
        let category_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories")
            .fetch_one(&pool)
            .await?;
        let dates: (Option<String>, Option<String>) =
            sqlx::query_as("SELECT MIN(posted_date), MAX(posted_date) FROM transactions WHERE source_deleted_at IS NULL")
                .fetch_one(&pool)
                .await?;
        Ok(BackupInspection {
            app_version: manifest.app_version.clone(),
            created_at: manifest.created_at.clone(),
            schema_version: manifest.schema_version,
            budget_names: budgets,
            budget_count,
            account_count,
            transaction_count,
            category_count,
            earliest_txn_date: dates.0,
            latest_txn_date: dates.1,
            file_size_bytes: file_size,
        })
    }
    .await;

    pool.close().await;
    drop(tmp_dir); // secure cleanup even if metadata query failed
    meta_result
}

/// Atomically replace the live database content from an encrypted backup without changing
/// `AppState.db` (uses the single pooled connection, ATTACH + DELETE/INSERT in one transaction,
/// with `PRAGMA foreign_key_check` validation before commit).
///
/// A pre-restore `VACUUM INTO` safety snapshot is always taken first into
/// `app_data_dir/backups/pre-restore-<timestamp>.sqlite` (0600 in a 0700 directory).
pub async fn restore_encrypted_backup(
    db: &Db,
    path: &str,
    passphrase: &str,
    mode: &str,
) -> Result<RestoreResult, LedgerError> {
    if !matches!(mode, "replace_current_database" | "replace") {
        return Err(LedgerError::validation(format!(
            "unsupported restore mode '{mode}' (only 'replace_current_database' is supported)"
        )));
    }
    // 1. Verify schema compatibility of decrypted snapshot before touching live data.
    let tmp_dir = private_tempdir_in(db.app_data_dir(), ".bbkp-restore-")?;
    let tmp_path = tmp_dir.path().to_path_buf();
    let p_owned = path.to_string();
    let pass_owned = passphrase.to_string();
    let plain_path = tokio::task::spawn_blocking(move || -> Result<PathBuf, LedgerError> {
        let decrypted = parse_and_decrypt(&p_owned, &pass_owned)?;
        write_plaintext_temp(&tmp_path, "decrypted.sqlite", &decrypted.bytes)
    })
    .await
    .map_err(|e| LedgerError::validation(format!("backup restore decrypt task failed: {e}")))??;
    let current_max_version: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
    )
    .fetch_one(db.pool())
    .await?;

    {
        let pool = open_immutable_sqlite(&plain_path).await?;
        let has_budgets: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'budgets'",
        )
        .fetch_one(&pool)
        .await?;
        let has_mig_table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
        )
        .fetch_one(&pool)
        .await?;
        if has_budgets != 1 || has_mig_table != 1 {
            pool.close().await;
            return Err(LedgerError::validation(
                "backup is not a compatible BYOK Budget database (missing core tables)",
            ));
        }
        let src_max: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
        )
        .fetch_one(&pool)
        .await?;
        pool.close().await;
        if src_max > current_max_version {
            return Err(LedgerError::validation(format!(
                "backup schema version {src_max} is newer than this app supports ({current_max_version}); update the app first"
            )));
        }
    }

    // 2. Pre-restore safety snapshot via VACUUM INTO.
    let backups_dir = db.app_data_dir().join("backups");
    std::fs::create_dir_all(&backups_dir)
        .map_err(|e| LedgerError::validation(format!("create backups dir failed: {e}")))?;
    set_mode(&backups_dir, 0o700)?;
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut safety_path = backups_dir.join(format!("pre-restore-{stamp}.sqlite"));
    let mut n = 0u32;
    while safety_path.exists() {
        n += 1;
        safety_path = backups_dir.join(format!("pre-restore-{stamp}-{n}.sqlite"));
    }
    let escaped_safety = safety_path.to_string_lossy().replace('\'', "''");
    sqlx::query(&format!("VACUUM INTO '{escaped_safety}'"))
        .execute(db.pool())
        .await?;
    set_mode(&safety_path, 0o600)?;

    // 3. Copy data from attached decrypted snapshot into main DB inside one transaction.
    let escaped_plain = plain_path.to_string_lossy().replace('\'', "''");
    let mut conn = db.pool().acquire().await?;

    let restore_result: Result<(), LedgerError> = async {
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&mut *conn)
            .await?;
        sqlx::query(&format!("ATTACH DATABASE '{escaped_plain}' AS src"))
            .execute(&mut *conn)
            .await?;

        // Perform transaction work via a raw transaction bound to this single connection.
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;

        let main_tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM main.sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations'",
        )
        .fetch_all(&mut *tx)
        .await?;

        for t in &main_tables {
            let in_src: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM src.sqlite_master WHERE type = 'table' AND name = ?1",
            )
            .bind(t)
            .fetch_one(&mut *tx)
            .await?;
            if in_src == 0 {
                continue; // newer table added after backup was taken; stays empty
            }
            let q_main_cols = format!("SELECT name FROM pragma_table_info('{t}', 'main')");
            let q_src_cols = format!("SELECT name FROM pragma_table_info('{t}', 'src')");
            let main_cols: Vec<String> = sqlx::query_scalar(&q_main_cols)
                .fetch_all(&mut *tx)
                .await?;
            let src_cols: Vec<String> = sqlx::query_scalar(&q_src_cols)
                .fetch_all(&mut *tx)
                .await?;
            let common: Vec<&String> = main_cols.iter().filter(|c| src_cols.contains(c)).collect();
            if common.is_empty() {
                continue;
            }
            let quoted_cols = common
                .iter()
                .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(", ");
            let quoted_table = format!("\"{}\"", t.replace('"', "\"\""));
            sqlx::query(&format!("DELETE FROM main.{quoted_table}"))
                .execute(&mut *tx)
                .await?;
            sqlx::query(&format!(
                "INSERT INTO main.{quoted_table} ({quoted_cols}) SELECT {quoted_cols} FROM src.{quoted_table}"
            ))
            .execute(&mut *tx)
            .await?;
        }

        // Refresh derived caches deterministically for the restored budgets.
        let bids: Vec<String> = sqlx::query_scalar("SELECT id FROM budgets")
            .fetch_all(&mut *tx)
            .await?;
        for bid in &bids {
            crate::budget::engine::refresh_budget_cache_tx(&mut tx, bid).await?;
        }

        // Verify referential integrity of the restored dataset before committing.
        let fk_rows = sqlx::query("PRAGMA main.foreign_key_check")
            .fetch_all(&mut *tx)
            .await?;
        if !fk_rows.is_empty() {
            return Err(LedgerError::validation(format!(
                "backup restore aborted: {} foreign key constraint violation(s) in backup",
                fk_rows.len()
            )));
        }

        tx.commit().await?;
        Ok(())
    }
    .await;

    // Always detach + re-enable foreign keys on the pooled connection before returning it to the pool.
    let cleanup_detach = sqlx::query("DETACH DATABASE src").execute(&mut *conn).await;
    let cleanup_fk = sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&mut *conn)
        .await;
    let fk_enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&mut *conn)
        .await
        .unwrap_or(0);

    if restore_result.is_err() || fk_enabled != 1 || cleanup_detach.is_err() || cleanup_fk.is_err()
    {
        if fk_enabled != 1 {
            // Ensure broken connection never returns to pool.
            let _ = conn.close().await;
        }
        let e = restore_result.err().unwrap_or_else(|| {
            LedgerError::validation("failed to restore foreign_keys pragma after restore")
        });
        return Err(e);
    }
    restore_result?;
    drop(conn);
    drop(tmp_dir); // RAII deletes decrypted plaintext DB on success too

    // Collect summary of restored live database.
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM budgets ORDER BY created_at ASC")
        .fetch_all(db.pool())
        .await?;
    let bcount: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM budgets")
        .fetch_one(db.pool())
        .await?;
    let tcount: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM transactions")
        .fetch_one(db.pool())
        .await?;

    Ok(RestoreResult {
        mode: "replace_current_database".to_string(),
        pre_restore_backup_path: safety_path.to_string_lossy().into_owned(),
        restored_budget_names: names,
        restored_budget_count: bcount,
        restored_transaction_count: tcount,
    })
}
