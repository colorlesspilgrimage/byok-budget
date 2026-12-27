use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::Value;
use sqlx::SqlitePool;

use crate::db::undo::{
    fetch_row_by_pk, fetch_rows_by_ids, finish_budget_mutation_tx, InverseOp, Recorder, TableName,
};
use crate::ledger::accounts::get_account_tx;
use crate::ledger::models::{CreateTransactionInput, TransactionRow};
use crate::ledger::payees::normalize_payee;
use crate::ledger::transactions::create_transaction_tx;
use crate::ledger::transactions::TXN_COLS_UNPREFIXED;
use crate::ledger::{new_id, now_iso, LedgerError};
use crate::rules::service::ImportCategorizer;
use crate::rules::RuleSubject;

use super::{
    compute_import_hash, decode_csv_bytes, detect_date_format, effective_mapping,
    levenshtein_ratio, normalize_sign_convention, parse_amount_minor, parse_date_str,
    parse_delimiter_opt, sniff_delimiter, CommitCsvImportInput, CommitCsvImportResult, CsvMapping,
    CsvPreview, CsvRowPreview, ImportBatch, ImportBatchRollbackReport, SkippedRollbackRow,
    MAX_CSV_BYTES, MAX_CSV_ROWS,
};

const IMPORT_BATCH_COLS: &str =
    "id, budget_id, source_type, label, row_count, imported_count, skipped_duplicate_count, status, rollback_json, mapping_json, change_batch_id, created_at, rolled_back_at";

const HEADER_KEYWORDS: &[&str] = &[
    "date",
    "transaction date",
    "posted date",
    "post date",
    "trans. date",
    "trans date",
    "effective date",
    "description",
    "payee",
    "amount",
    "debit",
    "credit",
    "outflow",
    "inflow",
    "memo",
    "merchant",
    "reference",
    "category",
    "balance",
    "type",
];

fn norm_header(s: &str) -> String {
    s.trim().trim_matches('\u{feff}').to_lowercase()
}

fn header_score(row: &[String], mapping: &CsvMapping) -> usize {
    let mut score = 0usize;
    for cell in row {
        let n = norm_header(cell);
        if HEADER_KEYWORDS.contains(&n.as_str()) {
            score += 1;
        }
        for explicit in [
            &mapping.date,
            &mapping.payee,
            &mapping.amount,
            &mapping.debit,
            &mapping.credit,
        ]
        .into_iter()
        .flatten()
        {
            if !explicit.trim().is_empty() && n == norm_header(explicit) {
                score += 1;
            }
        }
    }
    score
}

struct ParsedCsv {
    encoding: &'static str,
    delimiter: char,
    headers: Vec<String>,
    header_row_index: usize,
    data_rows: Vec<Vec<String>>,
    resolved: CsvMapping,
    date_format: String,
    sign_convention: String,
}

fn find_header_col(headers: &[String], names: &[&str]) -> Option<String> {
    for want in names {
        if let Some(h) = headers
            .iter()
            .find(|h| norm_header(h) == want.to_lowercase())
        {
            return Some(h.clone());
        }
    }
    None
}

fn resolve_col_index(headers: &[String], spec: &str) -> Option<usize> {
    let s = spec.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((idx, _)) = headers.iter().enumerate().find(|(_, h)| h.trim() == s) {
        return Some(idx);
    }
    if let Some((idx, _)) = headers
        .iter()
        .enumerate()
        .find(|(_, h)| norm_header(h) == norm_header(s))
    {
        return Some(idx);
    }
    if let Ok(idx) = s.parse::<usize>() {
        if idx < headers.len() {
            return Some(idx);
        }
    }
    None
}

fn parse_csv_records(text: &str, delim: char) -> Result<Vec<Vec<String>>, LedgerError> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim as u8)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut out = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|e| LedgerError::validation(format!("malformed CSV: {e}")))?;
        let row: Vec<String> = rec.iter().map(|s| s.to_string()).collect();
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        out.push(row);
        if out.len() > MAX_CSV_ROWS {
            return Err(LedgerError::validation(format!(
                "CSV exceeds maximum of {MAX_CSV_ROWS} rows"
            )));
        }
    }
    Ok(out)
}

fn parse_csv_text_resolved(
    text: &str,
    encoding: &'static str,
    mapping: &CsvMapping,
) -> Result<ParsedCsv, LedgerError> {
    let resolved_in = effective_mapping(mapping);
    let delimiter = parse_delimiter_opt(resolved_in.delimiter.as_deref())
        .unwrap_or_else(|| sniff_delimiter(text));
    let all_rows = parse_csv_records(text, delimiter)?;
    if all_rows.is_empty() {
        return Err(LedgerError::validation("CSV contains no data rows"));
    }
    let max_width = all_rows.iter().map(Vec::len).max().unwrap_or(0).max(1);

    let has_header = resolved_in.has_header.unwrap_or(true);
    let header_row_index = if !has_header {
        0
    } else if let Some(idx) = resolved_in.header_row {
        if idx >= all_rows.len() {
            return Err(LedgerError::validation(format!(
                "header_row {idx} out of range (CSV has {} non-empty rows)",
                all_rows.len()
            )));
        }
        idx
    } else {
        let mut best_idx = 0usize;
        let mut best_score = 0usize;
        for (idx, row) in all_rows.iter().take(10).enumerate() {
            let s = header_score(row, &resolved_in);
            if s > best_score {
                best_score = s;
                best_idx = idx;
            }
        }
        if best_score < 2 {
            0
        } else {
            best_idx
        }
    };

    let headers: Vec<String> = if !has_header {
        (0..max_width)
            .map(|i| format!("Column {}", i + 1))
            .collect()
    } else {
        let mut h = all_rows[header_row_index].clone();
        h.resize(max_width, String::new());
        for (i, cell) in h.iter_mut().enumerate() {
            if cell.trim().is_empty() {
                *cell = format!("Column {}", i + 1);
            }
        }
        h
    };

    let data_rows: Vec<Vec<String>> = if has_header {
        if header_row_index + 1 >= all_rows.len() {
            Vec::new()
        } else {
            all_rows[header_row_index + 1..].to_vec()
        }
    } else {
        all_rows.clone()
    };

    let explicit_or_auto = |spec: &Option<String>, names: &[&str]| -> Option<String> {
        if let Some(s) = spec.as_deref().filter(|s| !s.trim().is_empty()) {
            if let Some(idx) = resolve_col_index(&headers, s) {
                return Some(headers[idx].clone());
            }
        }
        find_header_col(&headers, names)
    };

    let date_col = explicit_or_auto(
        &resolved_in.date,
        &[
            "date",
            "transaction date",
            "posted date",
            "post date",
            "trans. date",
            "trans date",
            "effective date",
            "booking date",
            "value date",
        ],
    )
    .ok_or_else(|| {
        LedgerError::validation(
            "could not find a date column; map a Date column in the mapping step",
        )
    })?;

    let payee_col = explicit_or_auto(
        &resolved_in.payee,
        &[
            "payee",
            "description",
            "merchant",
            "payee/description",
            "details",
            "name",
            "counterparty",
        ],
    );
    let memo_col = explicit_or_auto(
        &resolved_in.memo,
        &["memo", "notes", "reference", "reference number"],
    );

    let mut amount_col = resolved_in
        .amount
        .as_deref()
        .and_then(|s| resolve_col_index(&headers, s))
        .map(|i| headers[i].clone());
    let mut debit_col = resolved_in
        .debit
        .as_deref()
        .and_then(|s| resolve_col_index(&headers, s))
        .map(|i| headers[i].clone());
    let mut credit_col = resolved_in
        .credit
        .as_deref()
        .and_then(|s| resolve_col_index(&headers, s))
        .map(|i| headers[i].clone());

    if amount_col.is_none() && (debit_col.is_none() || credit_col.is_none()) {
        let auto_debit = find_header_col(
            &headers,
            &[
                "debit",
                "debit amount",
                "outflow",
                "withdrawal",
                "withdrawals",
            ],
        );
        let auto_credit = find_header_col(
            &headers,
            &["credit", "credit amount", "inflow", "deposit", "deposits"],
        );
        if let (Some(d), Some(c)) = (auto_debit, auto_credit) {
            debit_col = Some(d);
            credit_col = Some(c);
        }
    }
    if amount_col.is_none() && !(debit_col.is_some() && credit_col.is_some()) {
        amount_col = find_header_col(&headers, &["amount", "transaction amount", "amt", "value"]);
    }
    if amount_col.is_none() && !(debit_col.is_some() && credit_col.is_some()) {
        return Err(LedgerError::validation(
            "could not find an Amount column or Debit + Credit columns; map amount fields",
        ));
    }

    let date_idx = resolve_col_index(&headers, &date_col).unwrap();
    let date_samples: Vec<String> = data_rows
        .iter()
        .take(100)
        .filter_map(|r| r.get(date_idx).cloned())
        .collect();
    let date_format = match resolved_in.date_format.as_deref().map(str::trim) {
        Some(f) if !f.is_empty() && !f.eq_ignore_ascii_case("auto") => {
            let sample_ok = date_samples
                .iter()
                .filter(|s| !s.trim().is_empty())
                .take(20)
                .any(|s| parse_date_str(s, Some(f)).is_ok());
            if sample_ok || date_samples.iter().all(|s| s.trim().is_empty()) {
                f.to_string()
            } else {
                detect_date_format(&date_samples)
            }
        }
        _ => detect_date_format(&date_samples),
    };

    let sign_convention = normalize_sign_convention(resolved_in.sign_convention.as_deref());
    let resolved_memo = memo_col.filter(|m| Some(m) != payee_col.as_ref());

    Ok(ParsedCsv {
        encoding,
        delimiter,
        headers,
        header_row_index,
        data_rows,
        resolved: CsvMapping {
            date: Some(date_col),
            payee: payee_col,
            memo: resolved_memo,
            amount: amount_col,
            debit: debit_col,
            credit: credit_col,
            account: resolved_in.account.clone(),
            preset_id: resolved_in.preset_id.clone(),
            delimiter: Some(delimiter.to_string()),
            has_header: Some(has_header),
            header_row: Some(header_row_index),
            date_format: Some(date_format.clone()),
            sign_convention: Some(sign_convention.clone()),
        },
        date_format,
        sign_convention,
    })
}

struct ExistingTxn {
    id: String,
    date: NaiveDate,
    amount_minor: i64,
    import_hash: Option<String>,
    norm_payee: String,
}

async fn load_existing_for_account<'e, E: sqlx::Executor<'e, Database = sqlx::Sqlite>>(
    executor: E,
    account_id: &str,
) -> Result<Vec<ExistingTxn>, LedgerError> {
    type ExistingRow = (String, String, i64, Option<String>, Option<String>, String);
    let rows: Vec<ExistingRow> = sqlx::query_as(
        "SELECT id, posted_date, amount_minor, import_hash, normalized_payee, raw_payee FROM transactions WHERE account_id = ?1 AND source_deleted_at IS NULL",
    )
    .bind(account_id)
    .fetch_all(executor)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, d, amt, h, np, raw)| {
            let date = NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?;
            let norm = np
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| normalize_payee(&raw));
            Some(ExistingTxn {
                id,
                date,
                amount_minor: amt,
                import_hash: h,
                norm_payee: norm,
            })
        })
        .collect())
}

fn payee_similar(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || levenshtein_ratio(a, b) >= 0.85
}

fn classify_rows_for_account(
    account_id: &str,
    parsed: &ParsedCsv,
    existing: &[ExistingTxn],
) -> Vec<CsvRowPreview> {
    fn cell(row: &[String], idx: Option<usize>) -> &str {
        idx.and_then(|i| row.get(i))
            .map(String::as_str)
            .unwrap_or("")
    }
    let date_idx = resolve_col_index(
        &parsed.headers,
        parsed.resolved.date.as_deref().unwrap_or(""),
    )
    .unwrap_or(0);
    let payee_idx = parsed
        .resolved
        .payee
        .as_ref()
        .and_then(|s| resolve_col_index(&parsed.headers, s));
    let memo_idx = parsed
        .resolved
        .memo
        .as_ref()
        .and_then(|s| resolve_col_index(&parsed.headers, s));
    let amount_idx = parsed
        .resolved
        .amount
        .as_ref()
        .and_then(|s| resolve_col_index(&parsed.headers, s));
    let debit_idx = parsed
        .resolved
        .debit
        .as_ref()
        .and_then(|s| resolve_col_index(&parsed.headers, s));
    let credit_idx = parsed
        .resolved
        .credit
        .as_ref()
        .and_then(|s| resolve_col_index(&parsed.headers, s));

    let existing_hashes: HashSet<&str> = existing
        .iter()
        .filter_map(|e| e.import_hash.as_deref())
        .collect();
    let legacy_exact: HashSet<(NaiveDate, i64, &str)> = existing
        .iter()
        .filter(|e| e.import_hash.is_none())
        .map(|e| (e.date, e.amount_minor, e.norm_payee.as_str()))
        .collect();

    // Prebuilt indexes preserve exact first-match order while avoiding O(existing) scans per row.
    let mut by_hash: HashMap<&str, usize> = HashMap::new();
    let mut by_exact_tuple: HashMap<(NaiveDate, i64, &str), usize> = HashMap::new();
    let mut by_abs_amount: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, e) in existing.iter().enumerate() {
        if let Some(h) = e.import_hash.as_deref() {
            by_hash.entry(h).or_insert(i);
        }
        by_exact_tuple
            .entry((e.date, e.amount_minor, e.norm_payee.as_str()))
            .or_insert(i);
        by_abs_amount
            .entry(e.amount_minor.unsigned_abs())
            .or_default()
            .push(i);
    }

    let mut seen_file_hashes: HashSet<String> = HashSet::new();
    let mut earlier: Vec<(NaiveDate, i64, String, usize)> = Vec::new();
    let mut earlier_by_abs: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut out = Vec::with_capacity(parsed.data_rows.len());

    for (row_index, raw_row) in parsed.data_rows.iter().enumerate() {
        let date_res = parse_date_str(cell(raw_row, Some(date_idx)), Some(&parsed.date_format));
        let payee_raw = cell(raw_row, payee_idx).trim().to_string();
        let memo = cell(raw_row, memo_idx).trim().to_string();
        let effective_payee = if !payee_raw.is_empty() {
            payee_raw.clone()
        } else {
            memo.clone()
        };

        let amount_res: Result<i64, String> = (|| {
            if let Some(ai) = amount_idx {
                let v = parse_amount_minor(cell(raw_row, Some(ai)))?
                    .ok_or_else(|| "amount is empty".to_string())?;
                Ok(if parsed.sign_convention == "positive_is_outflow" {
                    -v
                } else {
                    v
                })
            } else {
                let dv = parse_amount_minor(cell(raw_row, debit_idx))?
                    .unwrap_or(0)
                    .abs();
                let cv = parse_amount_minor(cell(raw_row, credit_idx))?
                    .unwrap_or(0)
                    .abs();
                if dv == 0 && cv == 0 {
                    Err("debit and credit amounts are both empty".to_string())
                } else {
                    Ok(cv - dv)
                }
            }
        })();

        let date_iso_opt = date_res.clone().ok();
        match (date_res, amount_res) {
            (Ok(date_iso), Ok(amount_minor)) => {
                let norm_payee = normalize_payee(&effective_payee);
                let hash = compute_import_hash(account_id, &date_iso, amount_minor, &norm_payee);
                let row_date = NaiveDate::parse_from_str(&date_iso, "%Y-%m-%d").unwrap();

                let base = |kind: &str, message: Option<String>, matched_id: Option<String>| {
                    CsvRowPreview {
                        row_index,
                        date: Some(date_iso.clone()),
                        payee: effective_payee.clone(),
                        memo: memo.clone(),
                        balance_impact_minor: Some(amount_minor),
                        amount_minor: Some(amount_minor),
                        kind: kind.to_string(),
                        message,
                        matched_transaction_id: matched_id,
                    }
                };

                if existing_hashes.contains(hash.as_str())
                    || legacy_exact.contains(&(row_date, amount_minor, norm_payee.as_str()))
                {
                    out.push(base(
                        "exact",
                        Some("Already imported (exact match)".to_string()),
                        match (
                            by_hash.get(hash.as_str()).copied(),
                            by_exact_tuple
                                .get(&(row_date, amount_minor, norm_payee.as_str()))
                                .copied(),
                        ) {
                            (Some(a), Some(b)) => Some(existing[a.min(b)].id.clone()),
                            (Some(a), None) => Some(existing[a].id.clone()),
                            (None, Some(b)) => Some(existing[b].id.clone()),
                            (None, None) => None,
                        },
                    ));
                    continue;
                }
                if !seen_file_hashes.insert(hash.clone()) {
                    out.push(base(
                        "exact",
                        Some("Duplicate row within this CSV file".to_string()),
                        None,
                    ));
                    continue;
                }

                // Possible duplicate: same magnitude amount, ±3 days, similar payee vs DB or same file.
                let abs_amt = amount_minor.unsigned_abs();
                let db_match = by_abs_amount.get(&abs_amt).and_then(|cands| {
                    cands.iter().map(|&i| &existing[i]).find(|e| {
                        (e.date - row_date).num_days().abs() <= 3
                            && payee_similar(&e.norm_payee, &norm_payee)
                    })
                });
                if let Some(m) = db_match {
                    out.push(base(
                        "possible",
                        Some(format!(
                            "Possible duplicate of existing transaction on {} (±3 days, similar payee)",
                            m.date.format("%Y-%m-%d")
                        )),
                        Some(m.id.clone()),
                    ));
                    continue;
                }
                let file_match = earlier_by_abs.get(&abs_amt).and_then(|cands| {
                    cands
                        .iter()
                        .copied()
                        .map(|ei| &earlier[ei])
                        .find(|(d, _, np, _)| {
                            (*d - row_date).num_days().abs() <= 3 && payee_similar(np, &norm_payee)
                        })
                });
                if let Some((d, _, _, idx)) = file_match {
                    out.push(base(
                        "possible",
                        Some(format!(
                            "Possible duplicate of row {} in this file ({d})",
                            idx + 1
                        )),
                        None,
                    ));
                    continue;
                }

                earlier_by_abs
                    .entry(abs_amt)
                    .or_default()
                    .push(earlier.len());
                earlier.push((row_date, amount_minor, norm_payee, row_index));
                out.push(base("new", None, None));
            }
            (Err(e), _) | (_, Err(e)) => {
                out.push(CsvRowPreview {
                    row_index,
                    date: date_iso_opt,
                    payee: effective_payee,
                    memo,
                    balance_impact_minor: None,
                    amount_minor: None,
                    kind: "error".to_string(),
                    message: Some(e),
                    matched_transaction_id: None,
                });
            }
        }
    }
    out
}

fn build_preview(parsed: ParsedCsv, rows: Vec<CsvRowPreview>) -> CsvPreview {
    let mut new_count = 0;
    let mut exact_count = 0;
    let mut possible_count = 0;
    let mut error_count = 0;
    for r in &rows {
        match r.kind.as_str() {
            "new" => new_count += 1,
            "exact" => exact_count += 1,
            "possible" => possible_count += 1,
            _ => error_count += 1,
        }
    }
    CsvPreview {
        headers: parsed.headers,
        delimiter: parsed.delimiter.to_string(),
        header_row: parsed.header_row_index,
        encoding: parsed.encoding.to_string(),
        mapping: parsed.resolved,
        date_format: parsed.date_format,
        sign_convention: parsed.sign_convention,
        total_rows: rows.len(),
        new_count,
        exact_count,
        possible_count,
        error_count,
        rows,
    }
}

fn parse_preview_bytes(bytes: &[u8], mapping: &CsvMapping) -> Result<ParsedCsv, LedgerError> {
    let (text, enc) = decode_csv_bytes(bytes)?;
    parse_csv_text_resolved(&text, enc, mapping)
}

async fn preview_parsed_pool(
    pool: &SqlitePool,
    account_id: &str,
    parsed: ParsedCsv,
) -> Result<CsvPreview, LedgerError> {
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM accounts WHERE id = ?1")
        .bind(account_id)
        .fetch_optional(pool)
        .await?;
    if exists.is_none() {
        return Err(LedgerError::NotFound(format!("account {account_id}")));
    }
    let existing = load_existing_for_account(pool, account_id).await?;
    let aid = account_id.to_string();
    tokio::task::spawn_blocking(move || {
        let rows = classify_rows_for_account(&aid, &parsed, &existing);
        build_preview(parsed, rows)
    })
    .await
    .map_err(|e| LedgerError::validation(format!("CSV classify task failed: {e}")))
}

/// Preview a CSV file without holding a database transaction during file read, parse, or matching.
pub async fn preview_csv_file_pool(
    pool: &SqlitePool,
    path: &str,
    account_id: &str,
    mapping: &CsvMapping,
) -> Result<CsvPreview, LedgerError> {
    let path_owned = path.to_string();
    let bytes = tokio::task::spawn_blocking(move || read_file_bytes(&path_owned))
        .await
        .map_err(|e| LedgerError::validation(format!("CSV read task failed: {e}")))??;
    let mapping_owned = mapping.clone();
    let parsed = tokio::task::spawn_blocking(move || parse_preview_bytes(&bytes, &mapping_owned))
        .await
        .map_err(|e| LedgerError::validation(format!("CSV parse task failed: {e}")))??;
    preview_parsed_pool(pool, account_id, parsed).await
}

pub async fn preview_csv_text_pool(
    pool: &SqlitePool,
    text: &str,
    account_id: &str,
    mapping: &CsvMapping,
) -> Result<CsvPreview, LedgerError> {
    let text_owned = text.to_string();
    let mapping_owned = mapping.clone();
    let parsed = tokio::task::spawn_blocking(move || {
        let (text, enc) = decode_csv_bytes(text_owned.as_bytes())?;
        parse_csv_text_resolved(&text, enc, &mapping_owned)
    })
    .await
    .map_err(|e| LedgerError::validation(format!("CSV parse task failed: {e}")))??;
    preview_parsed_pool(pool, account_id, parsed).await
}

fn read_file_bytes(path: &str) -> Result<Vec<u8>, LedgerError> {
    if path.trim().is_empty() {
        return Err(LedgerError::validation("file path must not be empty"));
    }
    let p = Path::new(path);
    let meta = std::fs::metadata(p)
        .map_err(|e| LedgerError::validation(format!("cannot read CSV file '{path}': {e}")))?;
    if meta.len() as usize > MAX_CSV_BYTES {
        return Err(LedgerError::validation("CSV file exceeds 64 MB limit"));
    }
    std::fs::read(p)
        .map_err(|e| LedgerError::validation(format!("cannot read CSV file '{path}': {e}")))
}

/// Commit a CSV import atomically. Reads and parses the CSV outside the write transaction,
/// then re-validates dedupe hashes inside the transaction before inserting.
pub async fn commit_csv_import_pool(
    pool: &SqlitePool,
    input: &CommitCsvImportInput,
) -> Result<CommitCsvImportResult, LedgerError> {
    let input_owned = input.clone();
    let parsed = tokio::task::spawn_blocking(move || -> Result<ParsedCsv, LedgerError> {
        let bytes: Vec<u8> = match (&input_owned.text, &input_owned.path) {
            (Some(t), _) if !t.is_empty() => t.as_bytes().to_vec(),
            (_, Some(p)) if !p.is_empty() => read_file_bytes(p)?,
            _ => {
                return Err(LedgerError::validation(
                    "either CSV text or a CSV file path is required",
                ))
            }
        };
        let (text, encoding) = decode_csv_bytes(&bytes)?;
        parse_csv_text_resolved(&text, encoding, &input_owned.mapping)
    })
    .await
    .map_err(|e| LedgerError::validation(format!("CSV parse task failed: {e}")))??;

    let mut tx = pool.begin().await?;
    let res = commit_csv_import_parsed_tx(&mut tx, input, parsed).await?;
    tx.commit().await?;
    Ok(res)
}

async fn commit_csv_import_parsed_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    input: &CommitCsvImportInput,
    parsed: ParsedCsv,
) -> Result<CommitCsvImportResult, LedgerError> {
    let acct = get_account_tx(tx, &input.account_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("account {}", input.account_id)))?;
    let budget_id = acct.budget_id.clone();

    // Re-validate dedupe state inside the write transaction.
    let existing = load_existing_for_account(&mut **tx, &input.account_id).await?;
    let preview_rows = classify_rows_for_account(&input.account_id, &parsed, &existing);

    let import_possible = input.import_possible_duplicates.unwrap_or(false);
    let apply_rules = input.apply_rules.unwrap_or(true);
    let selected_filter: Option<HashSet<usize>> = input
        .selected_row_indices
        .as_ref()
        .map(|ids| ids.iter().copied().collect());

    let mut categorizer = if apply_rules {
        Some(ImportCategorizer::load_tx(tx, &budget_id).await?)
    } else {
        None
    };

    let batch_id = new_id();
    let now = now_iso();
    let label = input
        .label
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            input
                .path
                .as_deref()
                .and_then(|p| Path::new(p).file_name())
                .map(|s| s.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "CSV import".to_string());

    let mapping_json = serde_json::to_string(&parsed.resolved)
        .map_err(|e| LedgerError::validation(format!("serialize mapping: {e}")))?;
    sqlx::query(
        "INSERT INTO import_batches (id, budget_id, source_type, label, row_count, imported_count, skipped_duplicate_count, status, rollback_json, mapping_json, change_batch_id, created_at, rolled_back_at) \
         VALUES (?1, ?2, 'csv', ?3, ?4, 0, 0, 'committed', '[]', ?5, NULL, ?6, NULL)",
    )
    .bind(&batch_id)
    .bind(&budget_id)
    .bind(&label)
    .bind(preview_rows.len() as i64)
    .bind(&mapping_json)
    .bind(&now)
    .execute(&mut **tx)
    .await?;

    let mut rec = Recorder::new();
    let mut imported_count = 0usize;
    let mut created_ids: Vec<String> = Vec::new();
    let mut skipped_exact = 0usize;
    let mut skipped_possible = 0usize;
    let mut error_row_count = 0usize;
    let mut rule_hits: BTreeMap<String, i64> = BTreeMap::new();

    for row in &preview_rows {
        let should_import = match row.kind.as_str() {
            "new" => true,
            "exact" => {
                skipped_exact += 1;
                false
            }
            "possible" => {
                if import_possible {
                    true
                } else {
                    skipped_possible += 1;
                    false
                }
            }
            _ => {
                error_row_count += 1;
                false
            }
        };
        if !should_import {
            continue;
        }
        if let Some(sel) = &selected_filter {
            if !sel.contains(&row.row_index) {
                if row.kind == "exact" || row.kind == "possible" {
                    // Already counted above; selection excludes from import.
                }
                continue;
            }
        }

        let posted_date = row.date.clone().ok_or_else(|| {
            LedgerError::validation(format!("row {} missing parsed date", row.row_index))
        })?;
        let amount_minor = row.balance_impact_minor.ok_or_else(|| {
            LedgerError::validation(format!("row {} missing amount", row.row_index))
        })?;

        let mut resolved_cat: Option<String> = None;
        if let Some(cat) = categorizer.as_mut() {
            let subj = RuleSubject {
                payee_display: row.payee.clone(),
                raw_payee: row.payee.clone(),
                memo: row.memo.clone(),
                amount_minor,
                account_id: input.account_id.clone(),
                account_type: acct.account_type.clone(),
            };
            let norm_payee = normalize_payee(&row.payee);
            if let Some((cid, rule_id_opt)) = cat.resolve(&subj, &norm_payee) {
                resolved_cat = Some(cid);
                if let Some(rid) = rule_id_opt {
                    *rule_hits.entry(rid).or_insert(0) += 1;
                }
            }
        }

        let review_status = if resolved_cat.is_some() || acct.include_in_budget == 0 {
            "ok"
        } else {
            "needs_review"
        };
        let created = create_transaction_tx(
            tx,
            &CreateTransactionInput {
                budget_id: budget_id.clone(),
                account_id: input.account_id.clone(),
                posted_date,
                amount_minor,
                payee_name: if row.payee.trim().is_empty() {
                    None
                } else {
                    Some(row.payee.clone())
                },
                payee_id: None,
                memo: if row.memo.is_empty() {
                    None
                } else {
                    Some(row.memo.clone())
                },
                category_id: resolved_cat,
                is_cleared: None,
                source: Some("csv".to_string()),
                review_status: Some(review_status.to_string()),
                splits: None,
            },
            &mut rec,
        )
        .await?;

        let import_hash = compute_import_hash(
            &input.account_id,
            &created.posted_date,
            amount_minor,
            created.normalized_payee.as_deref().unwrap_or(""),
        );
        sqlx::query("UPDATE transactions SET import_hash = ?2, import_batch_id = ?3 WHERE id = ?1")
            .bind(&created.id)
            .bind(&import_hash)
            .bind(&batch_id)
            .execute(&mut **tx)
            .await?;

        created_ids.push(created.id);
        imported_count += 1;
    }

    // Batch-fetch final transaction rows once (for import_hash/batch_id) and coalesce per-row
    // CreateRows entries into a single inverse op at the position of the last inserted txn.
    if !created_ids.is_empty() {
        let fresh_rows = fetch_rows_by_ids(tx, TableName::Transactions, &created_ids).await?;
        let mut by_id: HashMap<String, Value> = fresh_rows
            .into_iter()
            .filter_map(|v| {
                let id = v.get("id").and_then(Value::as_str)?.to_string();
                Some((id, v))
            })
            .collect();
        let ordered_rows: Vec<Value> = created_ids
            .iter()
            .filter_map(|id| by_id.remove(id))
            .collect();
        let mut last_pos: Option<usize> = None;
        let mut i = 0usize;
        while i < rec.ops.len() {
            if matches!(&rec.ops[i], InverseOp::CreateRows { table, .. } if *table == TableName::Transactions)
            {
                last_pos = Some(i);
                rec.ops.remove(i);
            } else {
                i += 1;
            }
        }
        if let Some(pos) = last_pos {
            rec.ops.insert(
                pos.min(rec.ops.len()),
                InverseOp::CreateRows {
                    table: TableName::Transactions,
                    rows: ordered_rows,
                },
            );
        }
    }

    for (rule_id, hits) in &rule_hits {
        let before =
            fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": rule_id})).await?;
        sqlx::query("UPDATE rules SET hit_count = hit_count + ?2, updated_at = ?3 WHERE id = ?1")
            .bind(rule_id)
            .bind(*hits)
            .bind(now_iso())
            .execute(&mut **tx)
            .await?;
        if let (Some(b), Some(a)) = (
            before,
            fetch_row_by_pk(tx, TableName::Rules, &serde_json::json!({"id": rule_id})).await?,
        ) {
            rec.record_update(TableName::Rules, b, a);
        }
    }

    let change_batch = finish_budget_mutation_tx(
        tx,
        &budget_id,
        &format!("Import {} CSV rows ({label})", imported_count),
        "import",
        rec,
    )
    .await?;
    let change_batch_id = change_batch.map(|b| b.id);

    let skipped_duplicate_count = skipped_exact + skipped_possible;
    sqlx::query(
        "UPDATE import_batches SET imported_count = ?2, skipped_duplicate_count = ?3, change_batch_id = ?4 WHERE id = ?1",
    )
    .bind(&batch_id)
    .bind(imported_count as i64)
    .bind(skipped_duplicate_count as i64)
    .bind(&change_batch_id)
    .execute(&mut **tx)
    .await?;

    Ok(CommitCsvImportResult {
        batch_id,
        change_batch_id,
        budget_id,
        imported_count,
        skipped_duplicate_count,
        skipped_exact_count: skipped_exact,
        skipped_possible_count: skipped_possible,
        error_row_count,
    })
}

pub async fn list_import_batches_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
) -> Result<Vec<ImportBatch>, LedgerError> {
    Ok(sqlx::query_as::<_, ImportBatch>(&format!(
        "SELECT {IMPORT_BATCH_COLS} FROM import_batches WHERE budget_id = ?1 ORDER BY created_at DESC, rowid DESC"
    ))
    .bind(budget_id)
    .fetch_all(&mut **tx)
    .await?)
}

pub async fn list_import_batches_pool(
    pool: &SqlitePool,
    budget_id: &str,
) -> Result<Vec<ImportBatch>, LedgerError> {
    Ok(sqlx::query_as::<_, ImportBatch>(&format!(
        "SELECT {IMPORT_BATCH_COLS} FROM import_batches WHERE budget_id = ?1 ORDER BY created_at DESC, rowid DESC"
    ))
    .bind(budget_id)
    .fetch_all(pool)
    .await?)
}

/// Non-destructive batch rollback:
/// - Reconciled transactions and rows edited by the user after import are SKIPPED (never deleted).
/// - Unmodified imported rows are deleted and recorded as DeleteRows inverse ops so that the
///   rollback itself is an undoable `change_batches` entry (undoing it re-inserts the rows).
/// - Payees and merchant memory created during import are kept (shared, non-destructive).
/// - The import_batches row is marked `rolled_back` with a JSON report.
pub async fn rollback_import_batch_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    batch_id: &str,
) -> Result<ImportBatchRollbackReport, LedgerError> {
    let batch = sqlx::query_as::<_, ImportBatch>(&format!(
        "SELECT {IMPORT_BATCH_COLS} FROM import_batches WHERE id = ?1"
    ))
    .bind(batch_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| LedgerError::NotFound(format!("import batch {batch_id}")))?;

    if batch.status == "rolled_back" {
        return Err(LedgerError::validation(
            "import batch was already rolled back",
        ));
    }

    let rows = sqlx::query_as::<_, TransactionRow>(&format!(
        "SELECT {TXN_COLS_UNPREFIXED} FROM transactions WHERE import_batch_id = ?1 ORDER BY posted_date ASC, id ASC"
    ))
    .bind(batch_id)
    .fetch_all(&mut **tx)
    .await?;

    let mut rec = Recorder::new();
    let mut deleted_count = 0usize;
    let mut skipped: Vec<SkippedRollbackRow> = Vec::new();

    for t in rows {
        let user_fields = t.user_edited_fields_json.trim().to_string();
        let was_user_edited = !user_fields.is_empty()
            && user_fields != "[]"
            && serde_json::from_str::<Vec<Value>>(&user_fields)
                .map(|v| !v.is_empty())
                .unwrap_or(true);
        let reason = if t.is_reconciled == 1 {
            Some("reconciled transaction is protected from rollback")
        } else if was_user_edited {
            Some("edited by user after import")
        } else if t.source_deleted_at.is_some() {
            Some("already deleted")
        } else {
            None
        };

        if let Some(r) = reason {
            skipped.push(SkippedRollbackRow {
                transaction_id: t.id.clone(),
                posted_date: t.posted_date.clone(),
                raw_payee: t.raw_payee.clone(),
                reason: r.to_string(),
            });
            continue;
        }

        if let Some(snapshot) = fetch_row_by_pk(
            tx,
            TableName::Transactions,
            &serde_json::json!({"id": t.id}),
        )
        .await?
        {
            sqlx::query("DELETE FROM transactions WHERE id = ?1")
                .bind(&t.id)
                .execute(&mut **tx)
                .await?;
            rec.record_delete(TableName::Transactions, snapshot);
            deleted_count += 1;
        }
    }

    let rollback_cb = finish_budget_mutation_tx(
        tx,
        &batch.budget_id,
        &format!("Rollback CSV import {} ({deleted_count} rows)", batch.label),
        "import",
        rec,
    )
    .await?;
    let rollback_change_batch_id = rollback_cb.map(|b| b.id);

    let now = now_iso();
    let skipped_count = skipped.len();
    let report = ImportBatchRollbackReport {
        batch_id: batch_id.to_string(),
        status: "rolled_back".to_string(),
        deleted_count,
        skipped_count,
        skipped,
        change_batch_id: rollback_change_batch_id,
    };
    let report_json = serde_json::to_string(&report)
        .map_err(|e| LedgerError::validation(format!("serialize rollback report: {e}")))?;

    sqlx::query(
        "UPDATE import_batches SET status = 'rolled_back', rolled_back_at = ?2, rollback_json = ?3 WHERE id = ?1",
    )
    .bind(batch_id)
    .bind(&now)
    .bind(&report_json)
    .execute(&mut **tx)
    .await?;

    Ok(report)
}
