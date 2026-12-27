pub mod service;

use chrono::{NaiveDate, Utc};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ledger::LedgerError;

pub const MAX_CSV_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_CSV_ROWS: usize = 200_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvMapping {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_header: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_row: Option<usize>,
    /// Column header name (or 0-based column index string) for transaction date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// `"auto"` or a supported date format label / chrono format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_format: Option<String>,
    /// `"positive_is_inflow"` or `"positive_is_outflow"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_convention: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub mapping: CsvMapping,
}

pub fn csv_presets() -> Vec<CsvPreset> {
    let base = |id: &str| CsvMapping {
        preset_id: Some(id.to_string()),
        ..Default::default()
    };
    vec![
        CsvPreset {
            id: "chase_checking",
            name: "Chase Checking",
            description: "Date, Description, Amount (negative = withdrawal)",
            mapping: CsvMapping {
                date: Some("Transaction Date".into()),
                payee: Some("Description".into()),
                amount: Some("Amount".into()),
                memo: Some("Memo".into()),
                date_format: Some("MM/DD/YYYY".into()),
                sign_convention: Some("positive_is_inflow".into()),
                ..base("chase_checking")
            },
        },
        CsvPreset {
            id: "chase_cc",
            name: "Chase Credit Card",
            description: "Transaction Date, Description, Amount (positive = purchase)",
            mapping: CsvMapping {
                date: Some("Transaction Date".into()),
                payee: Some("Description".into()),
                amount: Some("Amount".into()),
                memo: Some("Memo".into()),
                date_format: Some("MM/DD/YYYY".into()),
                sign_convention: Some("positive_is_outflow".into()),
                ..base("chase_cc")
            },
        },
        CsvPreset {
            id: "amex",
            name: "American Express",
            description: "Date, Description, Amount (positive = charge)",
            mapping: CsvMapping {
                date: Some("Date".into()),
                payee: Some("Description".into()),
                amount: Some("Amount".into()),
                date_format: Some("MM/DD/YYYY".into()),
                sign_convention: Some("positive_is_outflow".into()),
                ..base("amex")
            },
        },
        CsvPreset {
            id: "bofa",
            name: "Bank of America",
            description: "Date, Description, Amount (negative = debit)",
            mapping: CsvMapping {
                date: Some("Date".into()),
                payee: Some("Description".into()),
                amount: Some("Amount".into()),
                date_format: Some("MM/DD/YYYY".into()),
                sign_convention: Some("positive_is_inflow".into()),
                ..base("bofa")
            },
        },
        CsvPreset {
            id: "capital_one",
            name: "Capital One",
            description: "Transaction Date, Description, Debit and Credit columns",
            mapping: CsvMapping {
                date: Some("Transaction Date".into()),
                payee: Some("Description".into()),
                debit: Some("Debit".into()),
                credit: Some("Credit".into()),
                date_format: Some("MM/DD/YYYY".into()),
                sign_convention: Some("positive_is_inflow".into()),
                ..base("capital_one")
            },
        },
        CsvPreset {
            id: "wells_fargo",
            name: "Wells Fargo",
            description: "Date, Description, Amount (negative = withdrawal)",
            mapping: CsvMapping {
                date: Some("Date".into()),
                payee: Some("Description".into()),
                amount: Some("Amount".into()),
                date_format: Some("auto".into()),
                sign_convention: Some("positive_is_inflow".into()),
                ..base("wells_fargo")
            },
        },
        CsvPreset {
            id: "discover",
            name: "Discover",
            description: "Trans. Date, Description, Amount (positive = purchase)",
            mapping: CsvMapping {
                date: Some("Trans. Date".into()),
                payee: Some("Description".into()),
                amount: Some("Amount".into()),
                date_format: Some("MM/DD/YYYY".into()),
                sign_convention: Some("positive_is_outflow".into()),
                ..base("discover")
            },
        },
        CsvPreset {
            id: "ynab",
            name: "YNAB / SimpleFIN",
            description: "Date, Payee, Outflow, Inflow (also maps Debit/Credit)",
            mapping: CsvMapping {
                date: Some("Date".into()),
                payee: Some("Payee".into()),
                memo: Some("Memo".into()),
                debit: Some("Outflow".into()),
                credit: Some("Inflow".into()),
                date_format: Some("auto".into()),
                sign_convention: Some("positive_is_inflow".into()),
                ..base("ynab")
            },
        },
        CsvPreset {
            id: "generic",
            name: "Generic CSV",
            description: "Auto-detect headers, delimiter, date format, and signs",
            mapping: CsvMapping {
                date_format: Some("auto".into()),
                sign_convention: Some("positive_is_inflow".into()),
                ..base("generic")
            },
        },
    ]
}

pub fn preset_by_id(id: &str) -> Option<CsvPreset> {
    csv_presets().into_iter().find(|p| p.id == id)
}

/// Merge user overrides on top of a preset's defaults (if preset_id present).
pub fn effective_mapping(input: &CsvMapping) -> CsvMapping {
    let base = input
        .preset_id
        .as_deref()
        .and_then(preset_by_id)
        .map(|p| p.mapping)
        .unwrap_or_default();
    macro_rules! pick {
        ($field:ident) => {
            input.$field.clone().or(base.$field.clone())
        };
    }
    CsvMapping {
        preset_id: input.preset_id.clone().or(base.preset_id.clone()),
        delimiter: pick!(delimiter),
        has_header: input.has_header.or(base.has_header),
        header_row: input.header_row.or(base.header_row),
        date: pick!(date),
        payee: pick!(payee),
        memo: pick!(memo),
        amount: pick!(amount),
        debit: pick!(debit),
        credit: pick!(credit),
        account: pick!(account),
        date_format: pick!(date_format),
        sign_convention: pick!(sign_convention),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvRowPreview {
    /// Index of this data row (0-based, excluding the header row).
    pub row_index: usize,
    pub date: Option<String>,
    pub payee: String,
    pub memo: String,
    /// Signed effect on the target account's own balance in minor units.
    pub balance_impact_minor: Option<i64>,
    /// Alias of balance_impact_minor for callers expecting amount_minor.
    pub amount_minor: Option<i64>,
    /// `"new"`, `"exact"`, `"possible"`, or `"error"`.
    pub kind: String,
    pub message: Option<String>,
    pub matched_transaction_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvPreview {
    pub headers: Vec<String>,
    pub delimiter: String,
    pub header_row: usize,
    pub encoding: String,
    pub mapping: CsvMapping,
    pub date_format: String,
    pub sign_convention: String,
    pub total_rows: usize,
    pub new_count: usize,
    pub exact_count: usize,
    pub possible_count: usize,
    pub error_count: usize,
    pub rows: Vec<CsvRowPreview>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitCsvImportInput {
    pub account_id: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    pub mapping: CsvMapping,
    #[serde(default)]
    pub import_possible_duplicates: Option<bool>,
    /// Optional subset of 0-based data row indices to import.
    #[serde(default)]
    pub selected_row_indices: Option<Vec<usize>>,
    #[serde(default)]
    pub apply_rules: Option<bool>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitCsvImportResult {
    pub batch_id: String,
    pub change_batch_id: Option<String>,
    pub budget_id: String,
    pub imported_count: usize,
    pub skipped_duplicate_count: usize,
    pub skipped_exact_count: usize,
    pub skipped_possible_count: usize,
    pub error_row_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ImportBatch {
    pub id: String,
    pub budget_id: String,
    pub source_type: String,
    pub label: String,
    pub row_count: i64,
    pub imported_count: i64,
    pub skipped_duplicate_count: i64,
    pub status: String,
    pub rollback_json: String,
    pub mapping_json: String,
    pub change_batch_id: Option<String>,
    pub created_at: String,
    pub rolled_back_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedRollbackRow {
    pub transaction_id: String,
    pub posted_date: String,
    pub raw_payee: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportBatchRollbackReport {
    pub batch_id: String,
    pub status: String,
    pub deleted_count: usize,
    pub skipped_count: usize,
    pub skipped: Vec<SkippedRollbackRow>,
    pub change_batch_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickPathFilter {
    pub label: String,
    pub extensions: Vec<String>,
}

/// Decode CSV bytes: UTF-8 BOM, UTF-16LE/BE BOM (or NUL-pattern heuristic), else strict UTF-8,
/// falling back to Windows-1252.
pub fn decode_csv_bytes(bytes: &[u8]) -> Result<(String, &'static str), LedgerError> {
    if bytes.len() > MAX_CSV_BYTES {
        return Err(LedgerError::validation("CSV file exceeds 64 MB limit"));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Ok((String::from_utf8_lossy(&bytes[3..]).into_owned(), "UTF-8"));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (s, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return Ok((s.into_owned(), "UTF-16LE"));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (s, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        return Ok((s.into_owned(), "UTF-16BE"));
    }
    // Heuristic for BOM-less UTF-16: many NUL bytes in even or odd positions.
    let sample_len = bytes.len().min(4096);
    let sample = &bytes[..sample_len];
    let even_nuls = sample.iter().step_by(2).filter(|b| **b == 0).count();
    let odd_nuls = sample
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|b| **b == 0)
        .count();
    if odd_nuls > sample_len / 8 && even_nuls < odd_nuls / 4 {
        let (s, _, _) = encoding_rs::UTF_16LE.decode(bytes);
        return Ok((s.into_owned(), "UTF-16LE"));
    }
    if even_nuls > sample_len / 8 && odd_nuls < even_nuls / 4 {
        let (s, _, _) = encoding_rs::UTF_16BE.decode(bytes);
        return Ok((s.into_owned(), "UTF-16BE"));
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok((s.to_string(), "UTF-8")),
        Err(_) => {
            let (s, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
            Ok((s.into_owned(), "Windows-1252"))
        }
    }
}

/// Sniff delimiter among `, ; \t |` outside quotes across up to 12 non-empty lines.
pub fn sniff_delimiter(text: &str) -> char {
    let delimiters = [',', ';', '\t', '|'];
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(12)
        .collect();
    if lines.is_empty() {
        return ',';
    }
    let mut best = ',';
    let mut best_score = f64::MIN;
    for d in delimiters {
        let counts: Vec<usize> = lines
            .iter()
            .map(|l| count_delim_outside_quotes(l, d))
            .collect();
        let avg = counts.iter().sum::<usize>() as f64 / counts.len() as f64;
        if avg < 1.0 {
            continue;
        }
        let min_c = *counts.iter().min().unwrap_or(&0) as f64;
        let consistency = if avg > 0.0 { min_c / avg } else { 0.0 };
        let score = avg * consistency;
        if score > best_score {
            best_score = score;
            best = d;
        }
    }
    best
}

fn count_delim_outside_quotes(line: &str, delim: char) -> usize {
    let mut in_quotes = false;
    let mut count = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delim && !in_quotes {
            count += 1;
        }
    }
    count
}

pub fn parse_delimiter_opt(s: Option<&str>) -> Option<char> {
    s.and_then(|raw| {
        let t = raw.trim();
        match t {
            "" => None,
            "\\t" | "tab" | "TAB" => Some('\t'),
            _ => t.chars().next(),
        }
    })
}

pub fn normalize_sign_convention(s: Option<&str>) -> String {
    let norm = s
        .unwrap_or("positive_is_inflow")
        .trim()
        .to_lowercase()
        .replace(['-', ' '], "_");
    match norm.as_str() {
        "positive_is_outflow" | "positiveisoutflow" | "outflow" => {
            "positive_is_outflow".to_string()
        }
        _ => "positive_is_inflow".to_string(),
    }
}

/// Parse an amount string into minor units (cents), handling currency symbols, thousands
/// separators, accounting parentheses for negatives, trailing minus, and CR/DR suffixes.
/// Returns `Ok(None)` when the cell is empty.
pub fn parse_amount_minor(raw: &str) -> Result<Option<i64>, String> {
    let mut s = raw.trim().to_string();
    if s.is_empty() || s == "-" || s.eq_ignore_ascii_case("n/a") {
        return Ok(None);
    }
    s.retain(|c| !c.is_whitespace() && c != ',' && c != '$' && c != '€' && c != '£');
    if s.is_empty() {
        return Ok(None);
    }
    let mut negate = false;
    if s.starts_with('(') && s.ends_with(')') {
        negate = true;
        s = s[1..s.len() - 1].to_string();
    }
    let upper = s.to_ascii_uppercase();
    if let Some(stripped) = upper.strip_suffix("CR") {
        s = stripped.to_string();
        negate = true; // CR on card/bank activity reduces debt / credits account
    } else if let Some(stripped) = upper.strip_suffix("DR") {
        s = stripped.to_string();
        negate = true; // DR denotes debit/outflow on bank activity
    }
    if s.ends_with('-') {
        s.pop();
        negate = !negate;
    }
    if let Some(rest) = s.strip_prefix('+') {
        s = rest.to_string();
    } else if let Some(rest) = s.strip_prefix('-') {
        s = rest.to_string();
        negate = !negate;
    }
    if s.is_empty() || s.chars().any(|c| !c.is_ascii_digit() && c != '.') {
        return Err(format!("unrecognized amount '{raw}'"));
    }
    let dec: Decimal = s
        .parse()
        .map_err(|_| format!("unrecognized amount '{raw}'"))?;
    let signed = if negate { -dec } else { dec };
    let cents = (signed * Decimal::from(100))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    cents
        .to_i64()
        .map(Some)
        .ok_or_else(|| format!("amount '{raw}' out of supported range"))
}

pub const DATE_FORMAT_CHOICES: [&str; 8] = [
    "YYYY-MM-DD",
    "MM/DD/YYYY",
    "MM/DD/YY",
    "DD/MM/YYYY",
    "MM-DD-YYYY",
    "YYYY/MM/DD",
    "MMM d, yyyy",
    "DD MMM YYYY",
];

fn formats_for_label(label: &str) -> Vec<&'static str> {
    match label.trim().to_lowercase().as_str() {
        "yyyy-mm-dd" | "ymd" => vec!["%Y-%m-%d"],
        "mm/dd/yyyy" | "mdy" => vec!["%m/%d/%Y"],
        "mm/dd/yy" => vec!["%m/%d/%y"],
        "dd/mm/yyyy" | "dmy" => vec!["%d/%m/%Y"],
        "mm-dd-yyyy" => vec!["%m-%d-%Y"],
        "yyyy/mm/dd" => vec!["%Y/%m/%d"],
        "mmm d, yyyy" | "mmm dd, yyyy" => vec!["%b %d, %Y", "%b %e, %Y"],
        "dd mmm yyyy" | "d mmm yyyy" => vec!["%d %b %Y"],
        _ => Vec::new(),
    }
}

fn parse_with_fmt(raw: &str, fmt: &str) -> Option<NaiveDate> {
    let t = raw.trim();
    NaiveDate::parse_from_str(t, fmt)
        .ok()
        .or_else(|| {
            // Strip trailing time portion on ISO dates if format is date-only.
            if fmt == "%Y-%m-%d" && t.len() >= 10 {
                NaiveDate::parse_from_str(&t[..10], "%Y-%m-%d").ok()
            } else {
                None
            }
        })
        .filter(|d| d.year() >= 1900 && d.year() <= 2200)
}

use chrono::Datelike;

/// Parse a date string given explicit label/chrono format or `"auto"`.
pub fn parse_date_str(raw: &str, format: Option<&str>) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err("date is empty".to_string());
    }
    let fmt_opt = format.unwrap_or("auto").trim();
    if !fmt_opt.is_empty() && !fmt_opt.eq_ignore_ascii_case("auto") {
        let fmts = formats_for_label(fmt_opt);
        let custom: String;
        let try_list: Vec<&str> = if fmts.is_empty() {
            if fmt_opt.contains('%') {
                custom = fmt_opt.to_string();
                vec![custom.as_str()]
            } else {
                return Err(format!("unsupported date format '{fmt_opt}'"));
            }
        } else {
            fmts
        };
        for f in try_list {
            if let Some(d) = parse_with_fmt(t, f) {
                return Ok(d.format("%Y-%m-%d").to_string());
            }
        }
        return Err(format!("date '{t}' does not match format {fmt_opt}"));
    }

    for label in [
        "YYYY-MM-DD",
        "YYYY/MM/DD",
        "MM/DD/YYYY",
        "MM/DD/YY",
        "MM-DD-YYYY",
        "MMM d, yyyy",
        "DD MMM YYYY",
    ] {
        for f in formats_for_label(label) {
            if let Some(d) = parse_with_fmt(t, f) {
                return Ok(d.format("%Y-%m-%d").to_string());
            }
        }
    }
    // Slash date disambiguation: only interpret DD/MM/YYYY when day component disambiguates (>12).
    if let Some(d) = parse_slash_disambiguated(t) {
        return Ok(d);
    }
    Err(format!("unrecognized date '{t}'"))
}

fn parse_slash_disambiguated(t: &str) -> Option<String> {
    let parts: Vec<&str> = t.split('/').collect();
    if parts.len() != 3 {
        return None;
    }
    let a: u32 = parts[0].trim().parse().ok()?;
    let b: u32 = parts[1].trim().parse().ok()?;
    let year_str = parts[2].trim();
    if year_str.len() != 4 && year_str.len() != 2 {
        return None;
    }
    if a > 12 && b <= 12 {
        for f in ["%d/%m/%Y", "%d/%m/%y"] {
            if let Ok(d) = NaiveDate::parse_from_str(t, f) {
                return Some(d.format("%Y-%m-%d").to_string());
            }
        }
    }
    None
}

/// Auto-detect the best date format label for a sample of raw date strings.
pub fn detect_date_format(samples: &[String]) -> String {
    let non_empty: Vec<&str> = samples
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(80)
        .collect();
    if non_empty.is_empty() {
        return "YYYY-MM-DD".to_string();
    }
    for label in [
        "YYYY-MM-DD",
        "MM/DD/YYYY",
        "MM/DD/YY",
        "DD/MM/YYYY",
        "MM-DD-YYYY",
        "YYYY/MM/DD",
        "MMM d, yyyy",
        "DD MMM YYYY",
    ] {
        if non_empty
            .iter()
            .all(|s| parse_date_str(s, Some(label)).is_ok())
        {
            // For MM/DD/YYYY, only keep if DD/MM/YYYY would NOT also parse a genuinely >12 day
            // in the first position (parse_slash_disambiguated already rejects ambiguous a>12).
            if label == "MM/DD/YYYY" {
                let has_day_gt12_first = non_empty.iter().any(|s| {
                    s.split('/')
                        .next()
                        .and_then(|p| p.trim().parse::<u32>().ok())
                        .is_some_and(|a| a > 12)
                });
                if has_day_gt12_first {
                    continue;
                }
            }
            return label.to_string();
        }
    }
    "auto".to_string()
}

pub fn compute_import_hash(
    account_id: &str,
    date_iso: &str,
    amount_minor: i64,
    normalized_payee: &str,
) -> String {
    let payload = format!("{account_id}|{date_iso}|{amount_minor}|{normalized_payee}");
    format!("{:x}", Sha256::digest(payload.as_bytes()))
}

/// Normalized Levenshtein similarity ratio in [0.0, 1.0] (bounded to 160 chars per string).
pub fn levenshtein_ratio(a: &str, b: &str) -> f64 {
    let ac: Vec<char> = a.chars().take(160).collect();
    let bc: Vec<char> = b.chars().take(160).collect();
    if ac.is_empty() && bc.is_empty() {
        return 1.0;
    }
    let n = ac.len();
    let m = bc.len();
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut cur: Vec<usize> = vec![0; m + 1];
    for i in 1..=n {
        cur[0] = i;
        for j in 1..=m {
            let cost = usize::from(ac[i - 1] != bc[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let dist = prev[m] as f64;
    let max_len = n.max(m) as f64;
    (1.0 - dist / max_len).max(0.0)
}

pub fn today_utc_ymd() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amount_parsing_edge_cases() {
        assert_eq!(parse_amount_minor("$1,234.56").unwrap(), Some(123456));
        assert_eq!(parse_amount_minor("($42.10)").unwrap(), Some(-4210));
        assert_eq!(parse_amount_minor("-100.00 CR").unwrap(), Some(10000)); // -100 CR -> net? check
        assert_eq!(parse_amount_minor("12.34-").unwrap(), Some(-1234));
        assert_eq!(parse_amount_minor("").unwrap(), None);
        assert_eq!(parse_amount_minor("   ").unwrap(), None);
        assert!(parse_amount_minor("abc").is_err());
        assert_eq!(parse_amount_minor("€15.00").unwrap(), Some(1500));
    }

    #[test]
    fn date_parsing_and_detection() {
        assert_eq!(parse_date_str("2025-03-09", None).unwrap(), "2025-03-09");
        assert_eq!(
            parse_date_str("03/09/2025", Some("auto")).unwrap(),
            "2025-03-09"
        );
        assert_eq!(
            parse_date_str("25/03/2025", Some("auto")).unwrap(),
            "2025-03-25"
        );
        assert_eq!(parse_date_str("Jan 5, 2025", None).unwrap(), "2025-01-05");
        assert_eq!(
            parse_date_str("05/06/2025", Some("DD/MM/YYYY")).unwrap(),
            "2025-06-05"
        );
        assert!(parse_date_str("02/30/2025", None).is_err());
        let samples = vec!["13/01/2025".into(), "25/02/2025".into()];
        assert_eq!(detect_date_format(&samples), "DD/MM/YYYY");
    }

    #[test]
    fn levenshtein_thresholds() {
        assert!(levenshtein_ratio("costco whse", "costco whse") >= 0.85);
        assert!(levenshtein_ratio("starbucks store 100", "starbucks store 200") >= 0.85);
        assert!(levenshtein_ratio("costco gas #0892", "costco gas #892") >= 0.85);
        assert!(levenshtein_ratio("amazon", "shell oil") < 0.85);
    }

    #[test]
    fn encoding_detection_and_delimiter() {
        let utf8 = "Date,Amount\n2025-01-01,10.00\n";
        assert_eq!(decode_csv_bytes(utf8.as_bytes()).unwrap().1, "UTF-8");
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(utf8.as_bytes());
        let (s, enc) = decode_csv_bytes(&bom).unwrap();
        assert_eq!(enc, "UTF-8");
        assert!(s.starts_with("Date,"));
        let (s16, enc16) = decode_csv_bytes(&{
            let mut v = vec![0xFF, 0xFE];
            for u in utf8.encode_utf16() {
                v.extend_from_slice(&u.to_le_bytes());
            }
            v
        })
        .unwrap();
        assert_eq!(enc16, "UTF-16LE");
        assert!(s16.contains("2025-01-01"));
        // Windows-1252 with é (0xE9)
        let cp = b"Date,Description\n2025-01-01,Caf\xe9\n";
        assert_eq!(decode_csv_bytes(cp).unwrap().1, "Windows-1252");
        assert_eq!(sniff_delimiter("Date;Amount;Memo\n2025-01-01;10;hi\n"), ';');
        assert_eq!(sniff_delimiter("Date\tAmount\n2025-01-01\t10\n"), '\t');
    }
}
