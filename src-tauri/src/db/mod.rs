pub mod budgets;
mod migrations;
pub mod schema;
pub mod undo;

use std::path::{Path, PathBuf};
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;
use thiserror::Error;

pub use migrations::MIGRATOR;

pub(crate) fn sqlite_row_to_json(
    row: &sqlx::sqlite::SqliteRow,
    cols: &[&str],
) -> Result<serde_json::Value, sqlx::Error> {
    use serde_json::{Map, Value};
    use sqlx::{Row, TypeInfo, ValueRef};
    let mut map = Map::new();
    for &col in cols {
        let raw = row.try_get_raw(col)?;
        let type_name = raw.type_info().name().to_string();
        if raw.is_null() {
            map.insert(col.to_string(), Value::Null);
        } else if type_name == "INTEGER" {
            let n: i64 = row.try_get(col)?;
            map.insert(col.to_string(), serde_json::json!(n));
        } else if type_name == "REAL" || type_name == "FLOAT" || type_name == "DOUBLE" {
            let v: f64 = row.try_get(col)?;
            map.insert(
                col.to_string(),
                serde_json::Number::from_f64(v)
                    .map(Value::Number)
                    .unwrap_or(Value::Null),
            );
        } else {
            let s: String = row.try_get(col)?;
            map.insert(col.to_string(), Value::String(s));
        }
    }
    Ok(Value::Object(map))
}

#[derive(Debug, Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database path has no parent directory: {0}")]
    InvalidPath(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Db {
    pool: SqlitePool,
    db_path: PathBuf,
    app_data_dir: PathBuf,
}

impl Db {
    /// Open a SQLite database at an arbitrary path (used by tests and production startup).
    /// Applies WAL, foreign_keys=ON, synchronous=NORMAL, cache_size=-16384 (16 MiB), busy_timeout=5000, single-writer pool,
    /// pre-migration VACUUM INTO backup, and embedded migrations.
    pub async fn open_at(db_path: &Path) -> Result<Self, DbError> {
        let app_data_dir = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| DbError::InvalidPath(db_path.to_path_buf()))?
            .to_path_buf();

        ensure_private_dir(&app_data_dir)?;

        let options = SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .synchronous(SqliteSynchronous::Normal)
            .pragma("cache_size", "-16384")
            .busy_timeout(Duration::from_millis(5000));

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;

        let db = Self {
            pool: pool.clone(),
            db_path: db_path.to_path_buf(),
            app_data_dir,
        };
        db.set_file_permissions()?;
        db.migrate_with_backup().await?;
        db.set_file_permissions()?;
        Ok(db)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn app_data_dir(&self) -> &Path {
        &self.app_data_dir
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }

    pub async fn migration_count(&self) -> Result<i64, DbError> {
        let count: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&self.pool)
                .await?;
        Ok(count.0)
    }

    pub async fn has_table(&self, table_name: &str) -> Result<bool, DbError> {
        let row: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1")
                .bind(table_name)
                .fetch_one(&self.pool)
                .await?;
        Ok(row.0 > 0)
    }

    async fn migrate_with_backup(&self) -> Result<(), DbError> {
        let user_tables: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations'",
        )
        .fetch_one(&self.pool)
        .await?;

        let has_migrations_table = self.has_table("_sqlx_migrations").await?;
        let applied_versions: Vec<i64> = if has_migrations_table {
            sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1")
                .fetch_all(&self.pool)
                .await?
        } else {
            Vec::new()
        };

        let has_pending = MIGRATOR
            .iter()
            .any(|m| !applied_versions.contains(&m.version));

        if user_tables.0 > 0 && has_pending {
            self.backup_before_migration().await?;
        }

        MIGRATOR.run(&self.pool).await?;
        Ok(())
    }

    async fn backup_before_migration(&self) -> Result<PathBuf, DbError> {
        let backups_dir = self.app_data_dir.join("backups");
        ensure_private_dir(&backups_dir)?;

        let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ").to_string();
        let mut backup_path = backups_dir.join(format!("pre-migration-{stamp}.sqlite"));
        let mut counter = 0u32;
        while backup_path.exists() {
            counter += 1;
            backup_path = backups_dir.join(format!("pre-migration-{stamp}-{counter}.sqlite"));
        }

        let escaped = backup_path.to_string_lossy().replace('\'', "''");
        sqlx::query(&format!("VACUUM INTO '{escaped}'"))
            .execute(&self.pool)
            .await?;

        set_owner_only_file(&backup_path)?;
        Ok(backup_path)
    }

    fn set_file_permissions(&self) -> Result<(), DbError> {
        set_owner_only_file(&self.db_path)?;
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = self.db_path.as_os_str().to_os_string();
            sidecar.push(suffix);
            let sidecar_path = PathBuf::from(sidecar);
            if sidecar_path.exists() {
                set_owner_only_file(&sidecar_path)?;
            }
        }
        Ok(())
    }
}

fn ensure_private_dir(dir: &Path) -> Result<(), DbError> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn set_owner_only_file(path: &Path) -> Result<(), DbError> {
    if path.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_db_creates_tables_and_pragmas() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = Db::open_at(&tmp.path().join("nested").join("budget.db")).await?;

        assert!(db.has_table("budgets").await?);
        assert!(db.has_table("app_settings").await?);
        assert_eq!(db.migration_count().await?, 11);
        assert!(!db.has_table("budget_month_category_cache").await?);
        assert!(!db.has_table("budget_month_summary_cache").await?);

        let mode: (String,) = sqlx::query_as("PRAGMA journal_mode")
            .fetch_one(db.pool())
            .await?;
        assert_eq!(mode.0.to_lowercase(), "wal");
        let fk: (i64,) = sqlx::query_as("PRAGMA foreign_keys")
            .fetch_one(db.pool())
            .await?;
        assert_eq!(fk.0, 1);
        let sync: (i64,) = sqlx::query_as("PRAGMA synchronous")
            .fetch_one(db.pool())
            .await?;
        assert_eq!(sync.0, 1); // NORMAL (WAL)
        let busy: (i64,) = sqlx::query_as("PRAGMA busy_timeout")
            .fetch_one(db.pool())
            .await?;
        assert_eq!(busy.0, 5000);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(db.db_path())?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            let dir_mode = std::fs::metadata(db.app_data_dir())?.permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
        }

        Ok(())
    }

    #[tokio::test]
    async fn pre_migration_backup_created_and_preserves_data() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("budget.db");

        // Simulate a pre-M0 (v0) database containing a user table and data, without M0 schema.
        {
            let options = SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true);
            let raw_pool = SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options)
                .await?;
            sqlx::query("CREATE TABLE legacy_notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)")
                .execute(&raw_pool)
                .await?;
            sqlx::query("INSERT INTO legacy_notes (body) VALUES ('keep me')")
                .execute(&raw_pool)
                .await?;
            raw_pool.close().await;
        }

        let db2 = Db::open_at(&path).await?;
        let body: (String,) = sqlx::query_as("SELECT body FROM legacy_notes WHERE id = 1")
            .fetch_one(db2.pool())
            .await?;
        assert_eq!(body.0, "keep me");

        let backups: Vec<_> = std::fs::read_dir(db2.app_data_dir().join("backups"))?
            .map(|e| e.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            backups.len(),
            1,
            "expected exactly one pre-migration backup"
        );
        assert!(backups[0]
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("pre-migration-")));
        assert_eq!(db2.migration_count().await?, 11);

        // The backup itself must be a pre-migration snapshot (has legacy data, not new tables).
        let backup_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(&backups[0]))
            .await?;
        let backed_up: (String,) = sqlx::query_as("SELECT body FROM legacy_notes WHERE id = 1")
            .fetch_one(&backup_pool)
            .await?;
        assert_eq!(backed_up.0, "keep me");
        let new_table_in_backup: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'budgets'",
        )
        .fetch_one(&backup_pool)
        .await?;
        assert_eq!(new_table_in_backup.0, 0);
        backup_pool.close().await;
        db2.close().await;

        // Reopen is idempotent: no pending migrations -> no extra backup.
        let db3 = Db::open_at(&path).await?;
        assert_eq!(db3.migration_count().await?, 11);
        let backups_after: usize = std::fs::read_dir(db3.app_data_dir().join("backups"))?.count();
        assert_eq!(backups_after, 1);
        Ok(())
    }

    #[tokio::test]
    async fn fresh_db_skips_backup() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = Db::open_at(&tmp.path().join("budget.db")).await?;
        assert!(!db.app_data_dir().join("backups").exists());
        Ok(())
    }
}
