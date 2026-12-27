pub mod encrypted;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::{Row as _, SqlitePool, TypeInfo};

use crate::db::budgets::Budget;
use crate::importer::compute_import_hash;
use crate::ledger::{new_id, now_iso, LedgerError};

pub const FULL_JSON_FORMAT_VERSION: u32 = 1;

const ACCT_COLS_ARR: &[&str] = &[
    "id",
    "budget_id",
    "type",
    "name",
    "mask",
    "currency_code",
    "starting_balance_minor",
    "starting_balance_date",
    "is_closed",
    "include_in_budget",
    "plaid_account_id",
    "plaid_item_id",
    "plaid_balance_current_minor",
    "plaid_balance_updated_at",
    "sort_order",
    "created_at",
    "updated_at",
];
const GROUP_COLS_ARR: &[&str] = &["id", "budget_id", "name", "sort_order", "is_archived"];
const CAT_COLS_ARR: &[&str] = &[
    "id",
    "budget_id",
    "group_id",
    "name",
    "is_income",
    "is_credit_card_payment",
    "account_id",
    "sort_order",
    "is_archived",
];
const PAYEE_COLS_ARR: &[&str] = &[
    "id",
    "budget_id",
    "display_name",
    "normalized_name",
    "default_category_id",
];
const TXN_COLS_ARR: &[&str] = &[
    "id",
    "budget_id",
    "account_id",
    "posted_date",
    "amount_minor",
    "payee_id",
    "raw_payee",
    "normalized_payee",
    "memo",
    "is_cleared",
    "is_reconciled",
    "pending",
    "source",
    "is_opening_balance",
    "external_id",
    "pending_transaction_id",
    "import_hash",
    "import_batch_id",
    "transfer_pair_id",
    "category_id",
    "plaid_pfc_primary",
    "plaid_pfc_detailed",
    "user_edited_fields_json",
    "source_deleted_at",
    "review_status",
    "suggested_category_id",
    "suggested_payee",
    "ai_confidence",
    "ai_dismissed",
    "ai_suggested_at",
    "created_at",
    "updated_at",
];
const SPLIT_COLS_ARR: &[&str] = &[
    "id",
    "transaction_id",
    "category_id",
    "amount_minor",
    "memo",
    "sort_order",
];
const BM_COLS_ARR: &[&str] = &["id", "budget_id", "month", "income_held_minor", "notes"];
const ALLOC_COLS_ARR: &[&str] = &["budget_month_id", "category_id", "budgeted_minor"];
const RULES_COLS_ARR: &[&str] = &[
    "id",
    "budget_id",
    "priority",
    "name",
    "conditions_json",
    "actions_json",
    "enabled",
    "source",
    "hit_count",
    "created_at",
    "updated_at",
];
const MEM_COLS_ARR: &[&str] = &[
    "id",
    "budget_id",
    "normalized_payee",
    "category_id",
    "confirmed_count",
    "last_used_at",
    "created_at",
];

fn row_to_json_map(row: &sqlx::sqlite::SqliteRow, cols: &[&str]) -> Result<Value, LedgerError> {
    use sqlx::ValueRef;
    let mut map = Map::new();
    for &col in cols {
        let raw = row.try_get_raw(col)?;
        if raw.is_null() {
            map.insert(col.to_string(), Value::Null);
        } else {
            let tname = raw.type_info().name().to_string();
            if tname == "INTEGER" {
                let v: i64 = row.try_get(col)?;
                map.insert(col.to_string(), Value::from(v));
            } else if tname == "REAL" || tname == "FLOAT" || tname == "DOUBLE" {
                let v: f64 = row.try_get(col)?;
                map.insert(
                    col.to_string(),
                    serde_json::Number::from_f64(v)
                        .map(Value::from)
                        .unwrap_or(Value::Null),
                );
            } else {
                let v: String = row.try_get(col)?;
                map.insert(col.to_string(), Value::String(v));
            }
        }
    }
    Ok(Value::Object(map))
}

async fn query_json_rows(
    pool: &SqlitePool,
    table: &str,
    cols: &[&str],
    budget_id: &str,
) -> Result<Vec<Value>, LedgerError> {
    let sql = format!(
        "SELECT {} FROM {table} WHERE budget_id = ?1 ORDER BY rowid",
        cols.join(", ")
    );
    let rows = sqlx::query(&sql).bind(budget_id).fetch_all(pool).await?;
    rows.iter().map(|r| row_to_json_map(r, cols)).collect()
}

fn format_minor(amount_minor: i64) -> String {
    let neg = amount_minor < 0;
    let abs = amount_minor.unsigned_abs();
    format!(
        "{}{}.{:02}",
        if neg { "-" } else { "" },
        abs / 100,
        abs % 100
    )
}

fn write_owner_only(path: &Path, bytes: &[u8]) -> Result<(), LedgerError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| LedgerError::validation(format!("create directory failed: {e}")))?;
    }
    let tmp_name = format!(
        ".{}.tmp-{}",
        path.file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default(),
        new_id()
    );
    let tmp_path: PathBuf = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    };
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
            .open(&tmp_path)
            .map_err(|e| LedgerError::validation(format!("write export failed: {e}")))?;
        f.write_all(bytes)
            .and_then(|_| f.sync_all())
            .map_err(|e| LedgerError::validation(format!("write export failed: {e}")))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp_path, path)
        .map_err(|e| LedgerError::validation(format!("finalize export failed: {e}")))?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub path: String,
    pub row_count: usize,
}

/// Neutralizes spreadsheet formula injection on untrusted text cells (OWASP CSV Injection).
/// Numeric amounts (formatted separately) must never be passed through this guard.
pub(crate) fn guard_csv_formula(s: &str) -> String {
    let first = s.chars().next();
    let after_ws = s.trim_start().chars().next();
    let risky = matches!(first, Some('=' | '+' | '-' | '@' | '\t' | '\r'))
        || (first.is_some_and(|c| c.is_whitespace())
            && matches!(after_ws, Some('=' | '+' | '-' | '@')));
    if risky {
        format!("'{s}")
    } else {
        s.to_string()
    }
}

/// Export transactions to CSV: ONE ROW PER TRANSACTION (splits summarized in `splits` column
/// and `category` set to `"Split"`). Columns include account,date,payee,category,memo,cleared,
/// amount,transfer_id plus splits. Amount is balance impact on the account (decimal string).
pub async fn export_transactions_csv_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    path: &str,
) -> Result<ExportResult, LedgerError> {
    let accounts: Vec<(String, String)> =
        sqlx::query_as("SELECT id, name FROM accounts WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_all(&mut **tx)
            .await?;
    let acct_map: HashMap<String, String> = accounts.into_iter().collect();
    let cats: Vec<(String, String)> =
        sqlx::query_as("SELECT id, name FROM categories WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_all(&mut **tx)
            .await?;
    let cat_map: HashMap<String, String> = cats.into_iter().collect();
    let payees: Vec<(String, String)> =
        sqlx::query_as("SELECT id, display_name FROM payees WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_all(&mut **tx)
            .await?;
    let payee_map: HashMap<String, String> = payees.into_iter().collect();

    type TxnExportRow = (
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        Option<String>,
        i64,
        Option<String>,
    );
    let txns: Vec<TxnExportRow> = sqlx::query_as(
        "SELECT id, account_id, posted_date, payee_id, raw_payee, memo, category_id, amount_minor, transfer_pair_id \
         FROM transactions WHERE budget_id = ?1 AND source_deleted_at IS NULL ORDER BY posted_date ASC, rowid ASC",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;

    let mut wtr = csv::Writer::from_writer(Vec::<u8>::new());
    wtr.write_record([
        "account",
        "date",
        "payee",
        "category",
        "memo",
        "cleared",
        "amount",
        "splits",
        "transfer_id",
    ])
    .map_err(|e| LedgerError::validation(format!("CSV write error: {e}")))?;

    let mut count = 0usize;
    for (id, aid, date, pid, raw_payee, memo, cat_id, amount, transfer_id) in txns {
        let payee = pid
            .as_ref()
            .and_then(|p| payee_map.get(p).cloned())
            .unwrap_or(raw_payee);
        let splits: Vec<(Option<String>, i64)> = sqlx::query_as(
            "SELECT category_id, amount_minor FROM transaction_splits WHERE transaction_id = ?1 ORDER BY sort_order ASC",
        )
        .bind(&id)
        .fetch_all(&mut **tx)
        .await?;
        let (category_str, splits_str) = if splits.is_empty() {
            (
                cat_id
                    .as_ref()
                    .and_then(|c| cat_map.get(c).cloned())
                    .unwrap_or_default(),
                String::new(),
            )
        } else {
            let breakdown = splits
                .iter()
                .map(|(cid, amt)| {
                    let name = cid
                        .as_ref()
                        .and_then(|c| cat_map.get(c).cloned())
                        .unwrap_or_else(|| "Uncategorized".to_string());
                    format!("{name}: {}", format_minor(*amt))
                })
                .collect::<Vec<_>>()
                .join("; ");
            ("Split".to_string(), breakdown)
        };
        let cleared: i64 = sqlx::query_scalar("SELECT is_cleared FROM transactions WHERE id = ?1")
            .bind(&id)
            .fetch_one(&mut **tx)
            .await?;
        let c_acct = guard_csv_formula(acct_map.get(&aid).map(String::as_str).unwrap_or(""));
        let c_payee = guard_csv_formula(&payee);
        let c_cat = guard_csv_formula(&category_str);
        let c_memo = guard_csv_formula(&memo);
        let c_splits = guard_csv_formula(&splits_str);
        let c_transfer = guard_csv_formula(transfer_id.as_deref().unwrap_or(""));
        let amount_str = format_minor(amount);
        wtr.write_record([
            c_acct.as_str(),
            date.as_str(),
            c_payee.as_str(),
            c_cat.as_str(),
            c_memo.as_str(),
            if cleared == 1 { "true" } else { "false" },
            amount_str.as_str(),
            c_splits.as_str(),
            c_transfer.as_str(),
        ])
        .map_err(|e| LedgerError::validation(format!("CSV write error: {e}")))?;
        count += 1;
    }

    let data = wtr
        .into_inner()
        .map_err(|e| LedgerError::validation(format!("CSV finalize error: {e}")))?;
    write_owner_only(Path::new(path), &data)?;
    Ok(ExportResult {
        path: path.to_string(),
        row_count: count,
    })
}

/// Export budget allocations for a month or [month, end_month] inclusive range.
pub async fn export_budget_allocations_csv_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    path: &str,
    month: Option<&str>,
    end_month: Option<&str>,
) -> Result<ExportResult, LedgerError> {
    let mut wtr = csv::WriterBuilder::new().from_writer(Vec::<u8>::new());
    wtr.write_record(["month", "category_group", "category", "budgeted"])
        .map_err(|e| LedgerError::validation(format!("CSV write error: {e}")))?;

    let rows: Vec<(String, String, String, i64)> = match month {
        Some(m) => {
            let end = end_month.unwrap_or(m);
            sqlx::query_as(
                "SELECT substr(bm.month, 1, 7), g.name, c.name, ba.budgeted_minor FROM budget_allocations ba \
                 JOIN budget_months bm ON bm.id = ba.budget_month_id \
                 JOIN categories c ON c.id = ba.category_id \
                 JOIN category_groups g ON g.id = c.group_id \
                 WHERE bm.budget_id = ?1 AND substr(bm.month, 1, 7) >= ?2 AND substr(bm.month, 1, 7) <= ?3 \
                 ORDER BY bm.month ASC, g.sort_order ASC, c.sort_order ASC",
            )
            .bind(budget_id)
            .bind(m)
            .bind(end)
            .fetch_all(&mut **tx)
            .await?
        }
        None => {
            sqlx::query_as(
                "SELECT substr(bm.month, 1, 7), g.name, c.name, ba.budgeted_minor FROM budget_allocations ba \
                 JOIN budget_months bm ON bm.id = ba.budget_month_id \
                 JOIN categories c ON c.id = ba.category_id \
                 JOIN category_groups g ON g.id = c.group_id \
                 WHERE bm.budget_id = ?1 \
                 ORDER BY bm.month ASC, g.sort_order ASC, c.sort_order ASC",
            )
            .bind(budget_id)
            .fetch_all(&mut **tx)
            .await?
        }
    };
    let count = rows.len();
    for (m, g, c, amt) in rows {
        wtr.write_record([
            m.as_str(),
            guard_csv_formula(&g).as_str(),
            guard_csv_formula(&c).as_str(),
            format_minor(amt).as_str(),
        ])
        .map_err(|e| LedgerError::validation(format!("CSV write error: {e}")))?;
    }
    let data = wtr
        .into_inner()
        .map_err(|e| LedgerError::validation(format!("CSV finalize error: {e}")))?;
    write_owner_only(Path::new(path), &data)?;
    Ok(ExportResult {
        path: path.to_string(),
        row_count: count,
    })
}

pub async fn export_categories_csv_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    path: &str,
) -> Result<ExportResult, LedgerError> {
    let rows: Vec<(String, String, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT g.name, c.name, c.is_income, c.is_credit_card_payment, c.is_archived, c.sort_order \
         FROM categories c JOIN category_groups g ON g.id = c.group_id \
         WHERE c.budget_id = ?1 ORDER BY g.sort_order ASC, c.sort_order ASC",
    )
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut wtr = csv::WriterBuilder::new().from_writer(Vec::<u8>::new());
    wtr.write_record([
        "group",
        "category",
        "is_income",
        "is_credit_card_payment",
        "is_archived",
        "sort_order",
    ])
    .map_err(|e| LedgerError::validation(format!("CSV write error: {e}")))?;
    for (g, c, inc, ccp, arch, sort) in &rows {
        let gs = guard_csv_formula(g);
        let cs = guard_csv_formula(c);
        let sort_str = sort.to_string();
        wtr.write_record([
            gs.as_str(),
            cs.as_str(),
            if *inc == 1 { "true" } else { "false" },
            if *ccp == 1 { "true" } else { "false" },
            if *arch == 1 { "true" } else { "false" },
            sort_str.as_str(),
        ])
        .map_err(|e| LedgerError::validation(format!("CSV write error: {e}")))?;
    }
    let count = rows.len();
    let data = wtr
        .into_inner()
        .map_err(|e| LedgerError::validation(format!("CSV finalize error: {e}")))?;
    write_owner_only(Path::new(path), &data)?;
    Ok(ExportResult {
        path: path.to_string(),
        row_count: count,
    })
}

// ---------------------------------------------------------------------------
// Full JSON export / import (versioned envelope, NO secrets, remapped PKs/FKs).
// ---------------------------------------------------------------------------

pub async fn export_full_json_value(
    pool: &SqlitePool,
    budget_id: &str,
    app_version: &str,
) -> Result<Value, LedgerError> {
    let budget = sqlx::query_as::<_, Budget>(
        "SELECT id, name, currency_code, created_at, settings_json, revision, epoch_month FROM budgets WHERE id = ?1",
    )
    .bind(budget_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| LedgerError::NotFound(format!("budget {budget_id}")))?;

    let budget_row = json!({
        "id": budget.id,
        "name": budget.name,
        "currency_code": budget.currency_code,
        "created_at": budget.created_at,
        "settings_json": budget.settings_json,
        "revision": budget.revision,
        "epoch_month": budget.epoch_month,
    });

    let accounts = query_json_rows(pool, "accounts", ACCT_COLS_ARR, budget_id).await?;
    let groups = query_json_rows(pool, "category_groups", GROUP_COLS_ARR, budget_id).await?;
    let categories = query_json_rows(pool, "categories", CAT_COLS_ARR, budget_id).await?;
    let payees = query_json_rows(pool, "payees", PAYEE_COLS_ARR, budget_id).await?;
    let mut transactions = query_json_rows(pool, "transactions", TXN_COLS_ARR, budget_id).await?;

    // Attach splits inside each transaction object.
    let split_rows = sqlx::query(&format!(
        "SELECT s.{} FROM transaction_splits s JOIN transactions t ON t.id = s.transaction_id WHERE t.budget_id = ?1 ORDER BY s.sort_order ASC",
        SPLIT_COLS_ARR.join(", s.")
    ))
    .bind(budget_id)
    .fetch_all(pool)
    .await?;
    let mut splits_by_txn: HashMap<String, Vec<Value>> = HashMap::new();
    for r in &split_rows {
        let v = row_to_json_map(r, SPLIT_COLS_ARR)?;
        if let Some(tid) = v.get("transaction_id").and_then(Value::as_str) {
            splits_by_txn.entry(tid.to_string()).or_default().push(v);
        }
    }
    for t in &mut transactions {
        let id = t
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let s = splits_by_txn.remove(&id).unwrap_or_default();
        if let Some(obj) = t.as_object_mut() {
            obj.insert("splits".to_string(), Value::Array(s));
        }
    }

    let budget_months = query_json_rows(pool, "budget_months", BM_COLS_ARR, budget_id).await?;
    let alloc_rows = sqlx::query(
        "SELECT ba.budget_month_id, ba.category_id, ba.budgeted_minor FROM budget_allocations ba \
         JOIN budget_months bm ON bm.id = ba.budget_month_id WHERE bm.budget_id = ?1 ORDER BY bm.month ASC",
    )
    .bind(budget_id)
    .fetch_all(pool)
    .await?;
    let mut allocs = Vec::with_capacity(alloc_rows.len());
    for r in &alloc_rows {
        allocs.push(row_to_json_map(r, ALLOC_COLS_ARR)?);
    }

    let rules = query_json_rows(pool, "rules", RULES_COLS_ARR, budget_id).await?;
    let memory = query_json_rows(pool, "merchant_memory", MEM_COLS_ARR, budget_id).await?;

    Ok(json!({
        "format_version": FULL_JSON_FORMAT_VERSION,
        "exported_at": now_iso(),
        "app_version": app_version,
        "budget": budget_row,
        "accounts": accounts,
        "category_groups": groups,
        "categories": categories,
        "payees": payees,
        "transactions": transactions,
        "budget_months": budget_months,
        "budget_allocations": allocs,
        "rules": rules,
        "merchant_memory": memory,
    }))
}

use serde_json::json;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportFullJsonPreview {
    pub format_version: u32,
    pub source_budget_name: String,
    pub currency_code: String,
    pub account_count: usize,
    pub category_count: usize,
    pub transaction_count: usize,
    pub split_count: usize,
    pub rule_count: usize,
}

fn validate_envelope(v: &Value) -> Result<(), LedgerError> {
    let fv = v
        .get("format_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            LedgerError::validation(
                "file is not a BYOK Budget JSON export (missing format_version)",
            )
        })?;
    if fv != u64::from(FULL_JSON_FORMAT_VERSION) {
        return Err(LedgerError::validation(format!(
            "unsupported JSON export format_version {fv} (expected {FULL_JSON_FORMAT_VERSION})"
        )));
    }
    for key in ["budget", "accounts", "categories", "transactions"] {
        if v.get(key).is_none() {
            return Err(LedgerError::validation(format!(
                "JSON export missing '{key}'"
            )));
        }
    }
    Ok(())
}

pub const MAX_JSON_IMPORT_BYTES: u64 = 128 * 1024 * 1024;

pub fn read_json_envelope_file(path: &str) -> Result<Value, LedgerError> {
    use std::io::Read;

    let meta = std::fs::metadata(path)
        .map_err(|e| LedgerError::validation(format!("cannot read JSON file '{path}': {e}")))?;
    if meta.len() > MAX_JSON_IMPORT_BYTES {
        return Err(LedgerError::validation(format!(
            "JSON import file exceeds {} MiB size limit",
            MAX_JSON_IMPORT_BYTES / (1024 * 1024)
        )));
    }
    let file = std::fs::File::open(path)
        .map_err(|e| LedgerError::validation(format!("cannot read JSON file '{path}': {e}")))?;
    let mut bytes = Vec::new();
    file.take(MAX_JSON_IMPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| LedgerError::validation(format!("cannot read JSON file '{path}': {e}")))?;
    if bytes.len() as u64 > MAX_JSON_IMPORT_BYTES {
        return Err(LedgerError::validation(format!(
            "JSON import file exceeds {} MiB size limit",
            MAX_JSON_IMPORT_BYTES / (1024 * 1024)
        )));
    }
    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|e| LedgerError::validation(format!("invalid JSON file: {e}")))?;
    validate_envelope(&v)?;
    Ok(v)
}

pub fn preview_full_json_value(v: &Value) -> Result<ImportFullJsonPreview, LedgerError> {
    validate_envelope(v)?;
    let arr_len = |k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0)
    };
    let txns = v.get("transactions").and_then(Value::as_array);
    let split_count: usize = txns
        .map(|list| {
            list.iter()
                .filter_map(|t| t.get("splits").and_then(Value::as_array))
                .map(Vec::len)
                .sum()
        })
        .unwrap_or(0);
    let source_budget_name = v
        .get("budget")
        .and_then(|b| b.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("Imported Budget")
        .to_string();
    let currency_code = v
        .get("budget")
        .and_then(|b| b.get("currency_code"))
        .and_then(Value::as_str)
        .unwrap_or("USD")
        .to_string();
    Ok(ImportFullJsonPreview {
        format_version: FULL_JSON_FORMAT_VERSION,
        source_budget_name,
        currency_code,
        account_count: arr_len("accounts"),
        category_count: arr_len("categories"),
        transaction_count: arr_len("transactions"),
        split_count,
        rule_count: arr_len("rules"),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportFullJsonResult {
    pub budget_id: String,
    pub budget_name: String,
    pub account_count: usize,
    pub transaction_count: usize,
}

fn str_field(v: &Value, k: &str) -> Result<String, LedgerError> {
    v.get(k)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            LedgerError::validation(format!("missing string field '{k}' in JSON import"))
        })
}

fn opt_str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn i64_field(v: &Value, k: &str, default: i64) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(default)
}

fn remap_req(map: &HashMap<String, String>, old: &str, what: &str) -> Result<String, LedgerError> {
    map.get(old)
        .cloned()
        .ok_or_else(|| LedgerError::validation(format!("{what} references unmapped id '{old}'")))
}

async fn insert_remapped_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    table: &str,
    cols: &[&str],
    row: &Value,
) -> Result<(), LedgerError> {
    let col_list = cols.join(", ");
    let placeholders = (1..=cols.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("INSERT INTO {table} ({col_list}) VALUES ({placeholders})");
    let mut q = sqlx::query(&sql);
    for c in cols {
        let v = row.get(*c).unwrap_or(&Value::Null);
        q = match v {
            Value::Null => q.bind(None::<i64>),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    q.bind(i)
                } else {
                    q.bind(n.as_f64().unwrap_or(0.0))
                }
            }
            Value::Bool(b) => q.bind(i64::from(*b)),
            Value::String(s) => q.bind(s.clone()),
            other => q.bind(other.to_string()),
        };
    }
    q.execute(&mut **tx)
        .await
        .map_err(|e| LedgerError::validation(format!("import insert into {table} failed: {e}")))?;
    Ok(())
}

pub async fn import_full_json_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    envelope: &Value,
    new_name: Option<&str>,
) -> Result<ImportFullJsonResult, LedgerError> {
    validate_envelope(envelope)?;
    let b = envelope.get("budget").cloned().unwrap_or(Value::Null);
    let currency = str_field(&b, "currency_code")?.to_uppercase();
    let budget_name = new_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let base = b.get("name").and_then(Value::as_str).unwrap_or("Budget");
            format!("{base} (Imported)")
        });
    if budget_name.chars().count() > 100 {
        return Err(LedgerError::validation(
            "budget name must be <= 100 characters",
        ));
    }

    let settings_str = b
        .get("settings_json")
        .and_then(Value::as_str)
        .unwrap_or("{}");
    let mut settings: Map<String, Value> = serde_json::from_str::<Value>(settings_str)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    // Never carry the demo flag onto an imported copy of a demo budget.
    settings.remove("isDemo");

    let old_budget_id = str_field(&b, "id")?;
    let budget_id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO budgets (id, name, currency_code, created_at, settings_json, revision, epoch_month) \
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)",
    )
    .bind(&budget_id)
    .bind(&budget_name)
    .bind(&currency)
    .bind(b.get("created_at").and_then(Value::as_str).unwrap_or(&now))
    .bind(Value::Object(settings).to_string())
    .bind(b.get("epoch_month").and_then(Value::as_str))
    .execute(&mut **tx)
    .await?;

    let arr = |k: &str| -> Vec<Value> {
        envelope
            .get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };

    // Accounts.
    let mut acct_map = HashMap::new();
    for a in arr("accounts") {
        let old_id = str_field(&a, "id")?;
        let new_aid = new_id();
        acct_map.insert(old_id, new_aid.clone());
        let row = json!({
            "id": new_aid, "budget_id": budget_id,
            "type": str_field(&a, "type")?,
            "name": str_field(&a, "name")?,
            "mask": a.get("mask").cloned().unwrap_or(Value::Null),
            "currency_code": a.get("currency_code").and_then(Value::as_str).unwrap_or(&currency),
            "starting_balance_minor": i64_field(&a, "starting_balance_minor", 0),
            "starting_balance_date": a.get("starting_balance_date").and_then(Value::as_str).unwrap_or("1970-01-01"),
            "is_closed": i64_field(&a, "is_closed", 0),
            "include_in_budget": i64_field(&a, "include_in_budget", 1),
            // Plaid linkage intentionally NOT copied into a new budget to avoid cross-budget UNIQUE conflicts.
            "plaid_account_id": Value::Null,
            "plaid_item_id": Value::Null,
            "plaid_balance_current_minor": Value::Null,
            "plaid_balance_updated_at": Value::Null,
            "sort_order": i64_field(&a, "sort_order", 0),
            "created_at": a.get("created_at").and_then(Value::as_str).unwrap_or(&now),
            "updated_at": a.get("updated_at").and_then(Value::as_str).unwrap_or(&now),
        });
        insert_remapped_row(tx, "accounts", ACCT_COLS_ARR, &row).await?;
    }

    // Category groups.
    let mut group_map = HashMap::new();
    for g in arr("category_groups") {
        let old_id = str_field(&g, "id")?;
        let new_gid = new_id();
        group_map.insert(old_id, new_gid.clone());
        let row = json!({
            "id": new_gid, "budget_id": budget_id,
            "name": str_field(&g, "name")?,
            "sort_order": i64_field(&g, "sort_order", 0),
            "is_archived": i64_field(&g, "is_archived", 0),
        });
        insert_remapped_row(tx, "category_groups", GROUP_COLS_ARR, &row).await?;
    }

    // Categories (insert non-CC first, then CC categories so account FK satisfied either way).
    let mut cat_map = HashMap::new();
    let cats = arr("categories");
    for pass in [0, 1] {
        for c in &cats {
            let is_ccp = i64_field(c, "is_credit_card_payment", 0) == 1;
            if (pass == 0 && is_ccp) || (pass == 1 && !is_ccp) {
                continue;
            }
            let old_id = str_field(c, "id")?;
            let new_cid = new_id();
            cat_map.insert(old_id, new_cid.clone());
            let old_acct = opt_str_field(c, "account_id");
            let new_acct = match old_acct.as_deref() {
                Some(oa) => Some(remap_req(&acct_map, oa, "category.account_id")?),
                None => None,
            };
            let row = json!({
                "id": new_cid, "budget_id": budget_id,
                "group_id": remap_req(&group_map, &str_field(c, "group_id")?, "category.group_id")?,
                "name": str_field(c, "name")?,
                "is_income": i64_field(c, "is_income", 0),
                "is_credit_card_payment": i64_field(c, "is_credit_card_payment", 0),
                "account_id": new_acct,
                "sort_order": i64_field(c, "sort_order", 0),
                "is_archived": i64_field(c, "is_archived", 0),
            });
            insert_remapped_row(tx, "categories", CAT_COLS_ARR, &row).await?;
        }
    }

    // Payees (two passes if default_category_id points to a category that references... categories done, so fine).
    let mut payee_map = HashMap::new();
    for p in arr("payees") {
        let old_id = str_field(&p, "id")?;
        let new_pid = new_id();
        payee_map.insert(old_id, new_pid.clone());
        let def_cat = match opt_str_field(&p, "default_category_id").as_deref() {
            Some(oc) => cat_map.get(oc).cloned(),
            None => None,
        };
        let row = json!({
            "id": new_pid, "budget_id": budget_id,
            "display_name": str_field(&p, "display_name")?,
            "normalized_name": str_field(&p, "normalized_name")?,
            "default_category_id": def_cat,
        });
        insert_remapped_row(tx, "payees", PAYEE_COLS_ARR, &row).await?;
    }

    // Budget months & allocations.
    let mut month_map = HashMap::new();
    for bm in arr("budget_months") {
        let old_id = str_field(&bm, "id")?;
        let new_mid = new_id();
        month_map.insert(old_id, new_mid.clone());
        let row = json!({
            "id": new_mid, "budget_id": budget_id,
            "month": str_field(&bm, "month")?,
            "income_held_minor": bm.get("income_held_minor").cloned().unwrap_or(Value::Null),
            "notes": bm.get("notes").and_then(Value::as_str).unwrap_or(""),
        });
        insert_remapped_row(tx, "budget_months", BM_COLS_ARR, &row).await?;
    }
    for ba in arr("budget_allocations") {
        let old_mid = str_field(&ba, "budget_month_id")?;
        let old_cid = str_field(&ba, "category_id")?;
        let (Ok(nm), Some(nc)) = (
            remap_req(&month_map, &old_mid, "allocation.budget_month_id"),
            cat_map.get(&old_cid),
        ) else {
            continue;
        };
        let row = json!({
            "budget_month_id": nm, "category_id": nc,
            "budgeted_minor": i64_field(&ba, "budgeted_minor", 0),
        });
        insert_remapped_row(tx, "budget_allocations", ALLOC_COLS_ARR, &row).await?;
    }

    // Transactions + splits. Remap pair ids, account ids, categories, payees.
    let mut txn_map = HashMap::new();
    let mut pair_map: HashMap<String, String> = HashMap::new();
    let mut imported_txns = Vec::new();
    for t in arr("transactions") {
        let old_tid = str_field(&t, "id")?;
        let new_tid = new_id();
        txn_map.insert(old_tid, new_tid.clone());
        let old_aid = str_field(&t, "account_id")?;
        let new_aid = remap_req(&acct_map, &old_aid, "transaction.account_id")?;
        let date = str_field(&t, "posted_date")?;
        let amount = i64_field(&t, "amount_minor", 0);
        let norm_payee =
            opt_str_field(&t, "normalized_payee").unwrap_or_else(|| normalize_payee_str(&t));
        let import_hash = if t.get("import_hash").and_then(Value::as_str).is_some() {
            Some(compute_import_hash(&new_aid, &date, amount, &norm_payee))
        } else {
            None
        };
        let pair_id = match opt_str_field(&t, "transfer_pair_id") {
            Some(op) => {
                let mapped = pair_map.entry(op).or_insert_with(new_id).clone();
                Some(mapped)
            }
            None => None,
        };
        let cat_id = match opt_str_field(&t, "category_id") {
            Some(oc) => cat_map.get(&oc).cloned(),
            None => None,
        };
        let payee_id = match opt_str_field(&t, "payee_id") {
            Some(op) => payee_map.get(&op).cloned(),
            None => None,
        };
        imported_txns.push((t.clone(), new_tid.clone()));
        let suggested_cat_id = match opt_str_field(&t, "suggested_category_id") {
            Some(oc) => cat_map.get(&oc).cloned(),
            None => None,
        };
        let row = json!({
            "id": new_tid, "budget_id": budget_id,
            "account_id": new_aid,
            "posted_date": date,
            "amount_minor": amount,
            "payee_id": payee_id,
            "raw_payee": t.get("raw_payee").and_then(Value::as_str).unwrap_or(""),
            "normalized_payee": opt_str_field(&t, "normalized_payee"),
            "memo": t.get("memo").and_then(Value::as_str).unwrap_or(""),
            "is_cleared": i64_field(&t, "is_cleared", 0),
            "is_reconciled": i64_field(&t, "is_reconciled", 0),
            "pending": i64_field(&t, "pending", 0),
            "source": t.get("source").and_then(Value::as_str).unwrap_or("manual"),
            "is_opening_balance": i64_field(&t, "is_opening_balance", 0),
            "external_id": Value::Null,
            "pending_transaction_id": Value::Null,
            "import_hash": import_hash,
            "import_batch_id": Value::Null,
            "transfer_pair_id": pair_id,
            "category_id": cat_id,
            "plaid_pfc_primary": t.get("plaid_pfc_primary").cloned().unwrap_or(Value::Null),
            "plaid_pfc_detailed": t.get("plaid_pfc_detailed").cloned().unwrap_or(Value::Null),
            "user_edited_fields_json": t.get("user_edited_fields_json").and_then(Value::as_str).unwrap_or("[]"),
            "source_deleted_at": t.get("source_deleted_at").cloned().unwrap_or(Value::Null),
            "review_status": t.get("review_status").and_then(Value::as_str).unwrap_or("ok"),
            "suggested_category_id": suggested_cat_id,
            "suggested_payee": t.get("suggested_payee").cloned().unwrap_or(Value::Null),
            "ai_confidence": t.get("ai_confidence").cloned().unwrap_or(Value::Null),
            "ai_dismissed": i64_field(&t, "ai_dismissed", 0),
            "ai_suggested_at": t.get("ai_suggested_at").cloned().unwrap_or(Value::Null),
            "created_at": t.get("created_at").and_then(Value::as_str).unwrap_or(&now),
            "updated_at": t.get("updated_at").and_then(Value::as_str).unwrap_or(&now),
        });
        insert_remapped_row(tx, "transactions", TXN_COLS_ARR, &row).await?;
    }

    for (t, new_tid) in &imported_txns {
        if let Some(splits) = t.get("splits").and_then(Value::as_array) {
            for s in splits {
                let cid = match opt_str_field(s, "category_id") {
                    Some(oc) => cat_map.get(&oc).cloned(),
                    None => None,
                };
                let row = json!({
                    "id": new_id(),
                    "transaction_id": new_tid,
                    "category_id": cid,
                    "amount_minor": i64_field(s, "amount_minor", 0),
                    "memo": s.get("memo").and_then(Value::as_str).unwrap_or(""),
                    "sort_order": i64_field(s, "sort_order", 0),
                });
                insert_remapped_row(tx, "transaction_splits", SPLIT_COLS_ARR, &row).await?;
            }
        }
    }

    // Rules (remap actions.category_id and account_id conditions to new IDs).
    for r in arr("rules") {
        let mut actions: Value = r
            .get("actions_json")
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!({}));
        if let Some(cid) = actions
            .get("category_id")
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            if let Some(new_cid) = cat_map.get(&cid) {
                actions["category_id"] = Value::String(new_cid.clone());
            }
        }
        let mut conds: Value = r
            .get("conditions_json")
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!({"match": "all", "conditions": []}));
        if let Some(list) = conds.get_mut("conditions").and_then(Value::as_array_mut) {
            for cond in list {
                if cond.get("field").and_then(Value::as_str) == Some("account_id") {
                    if let Some(val) = cond
                        .get("value")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                    {
                        if let Some(na) = acct_map.get(&val) {
                            cond["value"] = Value::String(na.clone());
                        }
                    }
                    let arr_v = cond.get("value").and_then(Value::as_array).cloned();
                    if let Some(arr_v) = arr_v {
                        let mapped: Vec<Value> = arr_v
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|s| {
                                Value::String(
                                    acct_map.get(s).cloned().unwrap_or_else(|| s.to_string()),
                                )
                            })
                            .collect();
                        cond["value"] = Value::Array(mapped);
                    }
                }
            }
        }
        let row = json!({
            "id": new_id(),
            "budget_id": budget_id,
            "priority": i64_field(&r, "priority", 100),
            "name": r.get("name").and_then(Value::as_str).unwrap_or(""),
            "conditions_json": serde_json::to_string(&conds).unwrap_or_else(|_| r.get("conditions_json").and_then(Value::as_str).unwrap_or("{}").to_string()),
            "actions_json": serde_json::to_string(&actions).unwrap_or_else(|_| "{}".to_string()),
            "enabled": i64_field(&r, "enabled", 1),
            "source": r.get("source").and_then(Value::as_str).unwrap_or("user"),
            "hit_count": i64_field(&r, "hit_count", 0),
            "created_at": r.get("created_at").and_then(Value::as_str).unwrap_or(&now),
            "updated_at": r.get("updated_at").and_then(Value::as_str).unwrap_or(&now),
        });
        insert_remapped_row(tx, "rules", RULES_COLS_ARR, &row).await?;
    }

    // Merchant memory.
    for m in arr("merchant_memory") {
        let Some(new_cid) = cat_map.get(&str_field(&m, "category_id")?).cloned() else {
            continue;
        };
        let row = json!({
            "id": new_id(),
            "budget_id": budget_id,
            "normalized_payee": str_field(&m, "normalized_payee")?,
            "category_id": new_cid,
            "confirmed_count": i64_field(&m, "confirmed_count", 1),
            "last_used_at": m.get("last_used_at").and_then(Value::as_str).unwrap_or(&now),
            "created_at": m.get("created_at").and_then(Value::as_str).unwrap_or(&now),
        });
        insert_remapped_row(tx, "merchant_memory", MEM_COLS_ARR, &row).await?;
    }

    crate::budget::engine::refresh_budget_cache_tx(tx, &budget_id).await?;

    let _ = old_budget_id;
    Ok(ImportFullJsonResult {
        budget_id,
        budget_name,
        account_count: acct_map.len(),
        transaction_count: imported_txns.len(),
    })
}

fn normalize_payee_str(t: &Value) -> String {
    crate::ledger::payees::normalize_payee(t.get("raw_payee").and_then(Value::as_str).unwrap_or(""))
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn csv_formula_guard_prefixes_dangerous_prefixes_only() {
        for input in [
            "=HYPERLINK(\"http://evil\",\"x\")",
            "+1",
            "-cmd",
            "@SUM(A1:A2)",
            "\t=SUM(1,2)",
            "\r=1+1",
            "  =2+2",
        ] {
            let g = guard_csv_formula(input);
            assert!(g.starts_with("'"), "{input:?} -> {g:?}");
        }
        assert_eq!(guard_csv_formula("Groceries"), "Groceries");
        assert_eq!(guard_csv_formula("Store - Main"), "Store - Main");
        assert_eq!(guard_csv_formula(""), "");
        // Numeric negative amounts formatted via format_minor are not passed to guard.
        assert_eq!(format_minor(-12345), "-123.45");
    }

    #[test]
    fn json_import_size_cap_rejects_sparse_oversize_file() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("huge.json");
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(MAX_JSON_IMPORT_BYTES + 1).unwrap();
        drop(f);
        let err = read_json_envelope_file(p.to_str().unwrap()).unwrap_err();
        assert!(err.to_string().contains("128 MiB"), "{err}");
    }
}
