use std::collections::{BTreeSet, HashMap};

use sqlx::QueryBuilder;
use sqlx::{Row, SqlitePool};

use crate::db::undo::{fetch_row_by_pk, fetch_splits_for_txns, InverseOp, Recorder, TableName};
use crate::ledger::accounts::get_account_tx;
use crate::ledger::categories::{find_uncategorized_category_tx, get_category_tx};
use crate::ledger::models::*;
use crate::ledger::payees::{get_payee_tx, normalize_payee, upsert_payee_tx};
use crate::ledger::{
    is_cash_account_type, new_id, now_iso, validate_iso_date, validate_ym, LedgerError,
};

pub const TXN_COLS_UNPREFIXED: &str = "id, budget_id, account_id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee, memo, is_cleared, is_reconciled, pending, source, is_opening_balance, external_id, pending_transaction_id, import_hash, import_batch_id, transfer_pair_id, category_id, plaid_pfc_primary, plaid_pfc_detailed, user_edited_fields_json, source_deleted_at, review_status, suggested_category_id, suggested_payee, ai_confidence, ai_dismissed, ai_suggested_at, created_at, updated_at";

pub async fn get_transaction_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    txn_id: &str,
) -> Result<Option<TransactionRow>, LedgerError> {
    Ok(sqlx::query_as::<_, TransactionRow>(&format!(
        "SELECT {TXN_COLS_UNPREFIXED} FROM transactions WHERE id = ?1"
    ))
    .bind(txn_id)
    .fetch_optional(&mut **tx)
    .await?)
}

pub async fn splits_for_txn_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    txn_id: &str,
) -> Result<Vec<TransactionSplit>, LedgerError> {
    Ok(sqlx::query_as::<_, TransactionSplit>(
        "SELECT id, transaction_id, category_id, amount_minor, memo, sort_order FROM transaction_splits \
         WHERE transaction_id = ?1 ORDER BY sort_order ASC, id ASC",
    )
    .bind(txn_id)
    .fetch_all(&mut **tx)
    .await?)
}

pub fn merge_edited_fields(existing: &str, additions: &[&str]) -> String {
    let mut set: BTreeSet<String> = serde_json::from_str::<Vec<String>>(existing)
        .unwrap_or_default()
        .into_iter()
        .collect();
    for f in additions {
        set.insert((*f).to_string());
    }
    let vec: Vec<String> = set.into_iter().collect();
    serde_json::to_string(&vec).unwrap_or_else(|_| "[]".to_string())
}

fn validate_review_status(s: &str) -> Result<(), LedgerError> {
    if matches!(s, "ok" | "needs_review" | "ai_suggested") {
        Ok(())
    } else {
        Err(LedgerError::validation(format!(
            "invalid review_status '{s}'"
        )))
    }
}

struct ValidatedCategorization {
    category_id: Option<String>,
    splits: Vec<SplitInput>,
    defaulted_uncategorized: bool,
}

async fn validate_categorization(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    account: &Account,
    amount_minor: i64,
    category_id: Option<String>,
    splits: Option<Vec<SplitInput>>,
    recorder: &mut Recorder,
) -> Result<ValidatedCategorization, LedgerError> {
    let cash_type = is_cash_account_type(&account.account_type);

    if let Some(ref sp) = splits {
        if !sp.is_empty() {
            let sum: i64 = sp.iter().map(|s| s.amount_minor).sum();
            if sum != amount_minor {
                return Err(LedgerError::validation(format!(
                    "split sum {sum} does not equal transaction amount {amount_minor}"
                )));
            }
            let mut normalized = Vec::with_capacity(sp.len());
            for s in sp {
                let cid = match &s.category_id {
                    Some(c) => c.clone(),
                    None => {
                        find_uncategorized_category_tx(tx, budget_id, recorder)
                            .await?
                            .id
                    }
                };
                let cat = get_category_tx(tx, &cid)
                    .await?
                    .filter(|c| c.budget_id == budget_id)
                    .ok_or_else(|| {
                        LedgerError::validation(format!("split category {cid} not found in budget"))
                    })?;
                if cat.is_credit_card_payment == 1 {
                    return Err(LedgerError::validation(
                        "credit-card payment categories cannot be assigned to splits",
                    ));
                }
                if cat.is_income == 1 && !cash_type {
                    return Err(LedgerError::validation(
                        "income categories are only permitted on cash account splits",
                    ));
                }
                normalized.push(SplitInput {
                    category_id: Some(cid),
                    amount_minor: s.amount_minor,
                    memo: s.memo.clone(),
                });
            }
            return Ok(ValidatedCategorization {
                category_id: None,
                splits: normalized,
                defaulted_uncategorized: false,
            });
        }
    }

    match category_id {
        Some(cid) => {
            let cat = get_category_tx(tx, &cid)
                .await?
                .filter(|c| c.budget_id == budget_id)
                .ok_or_else(|| {
                    LedgerError::validation(format!("category {cid} not found in budget"))
                })?;
            if cat.is_credit_card_payment == 1 {
                return Err(LedgerError::validation(
                    "credit-card payment categories cannot be assigned directly to transactions",
                ));
            }
            if cat.is_income == 1 && !cash_type {
                return Err(LedgerError::validation(
                    "income categories are only permitted on cash account transactions",
                ));
            }
            Ok(ValidatedCategorization {
                category_id: Some(cid),
                splits: Vec::new(),
                defaulted_uncategorized: false,
            })
        }
        None => {
            if account.include_in_budget == 1 {
                let uncat = find_uncategorized_category_tx(tx, budget_id, recorder).await?;
                Ok(ValidatedCategorization {
                    category_id: Some(uncat.id),
                    splits: Vec::new(),
                    defaulted_uncategorized: true,
                })
            } else {
                Ok(ValidatedCategorization {
                    category_id: None,
                    splits: Vec::new(),
                    defaulted_uncategorized: false,
                })
            }
        }
    }
}

async fn insert_splits_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    txn_id: &str,
    splits: &[SplitInput],
    recorder: &mut Recorder,
) -> Result<(), LedgerError> {
    for (idx, s) in splits.iter().enumerate() {
        let sid = new_id();
        sqlx::query(
            "INSERT INTO transaction_splits (id, transaction_id, category_id, amount_minor, memo, sort_order) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(&sid)
        .bind(txn_id)
        .bind(&s.category_id)
        .bind(s.amount_minor)
        .bind(s.memo.as_deref().unwrap_or(""))
        .bind(idx as i64)
        .execute(&mut **tx)
        .await?;
        if let Some(row) = fetch_row_by_pk(
            tx,
            TableName::TransactionSplits,
            &serde_json::json!({"id": sid}),
        )
        .await?
        {
            recorder.record_create(TableName::TransactionSplits, row);
        }
    }
    Ok(())
}

async fn resolve_payee_fields_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    payee_id: Option<String>,
    payee_name: Option<String>,
    recorder: &mut Recorder,
) -> Result<(Option<String>, String, Option<String>), LedgerError> {
    if let Some(pid) = payee_id {
        let p = get_payee_tx(tx, &pid)
            .await?
            .filter(|p| p.budget_id == budget_id)
            .ok_or_else(|| LedgerError::validation(format!("payee {pid} not found in budget")))?;
        return Ok((Some(p.id), p.display_name, Some(p.normalized_name)));
    }
    if let Some(name) = payee_name {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Ok((None, String::new(), None));
        }
        let pid = upsert_payee_tx(tx, budget_id, trimmed, recorder).await?;
        return Ok((pid, trimmed.to_string(), Some(normalize_payee(trimmed))));
    }
    Ok((None, String::new(), None))
}

pub async fn create_transaction_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    input: &CreateTransactionInput,
    recorder: &mut Recorder,
) -> Result<TransactionRow, LedgerError> {
    validate_iso_date(&input.posted_date)?;
    let account = get_account_tx(tx, &input.account_id)
        .await?
        .filter(|a| a.budget_id == input.budget_id)
        .ok_or_else(|| LedgerError::NotFound(format!("account {} in budget", input.account_id)))?;
    let source = input.source.as_deref().unwrap_or("manual");
    if !matches!(source, "manual" | "csv" | "plaid" | "simplefin") {
        return Err(LedgerError::validation(format!(
            "invalid source '{source}'"
        )));
    }

    let has_splits = input.splits.as_ref().is_some_and(|s| !s.is_empty());
    let cat = validate_categorization(
        tx,
        &input.budget_id,
        &account,
        input.amount_minor,
        input.category_id.clone(),
        input.splits.clone(),
        recorder,
    )
    .await?;

    let (payee_id, raw_payee, normalized_payee) = resolve_payee_fields_tx(
        tx,
        &input.budget_id,
        input.payee_id.clone(),
        input.payee_name.clone(),
        recorder,
    )
    .await?;

    let review_status = match &input.review_status {
        Some(rs) => {
            validate_review_status(rs)?;
            rs.clone()
        }
        None => {
            if cat.defaulted_uncategorized && input.category_id.is_none() && !has_splits {
                "needs_review".to_string()
            } else {
                "ok".to_string()
            }
        }
    };

    let id = new_id();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, payee_id, raw_payee, normalized_payee, memo, \
         is_cleared, is_reconciled, pending, source, is_opening_balance, category_id, review_status, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, 0, ?11, 0, ?12, ?13, ?14, ?14)",
    )
    .bind(&id)
    .bind(&input.budget_id)
    .bind(&input.account_id)
    .bind(&input.posted_date)
    .bind(input.amount_minor)
    .bind(&payee_id)
    .bind(&raw_payee)
    .bind(&normalized_payee)
    .bind(input.memo.as_deref().unwrap_or(""))
    .bind(i64::from(input.is_cleared.unwrap_or(false)))
    .bind(source)
    .bind(&cat.category_id)
    .bind(&review_status)
    .bind(&now)
    .execute(&mut **tx)
    .await?;

    if let Some(row) =
        fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": id})).await?
    {
        recorder.record_create(TableName::Transactions, row);
    }
    if !cat.splits.is_empty() {
        insert_splits_tx(tx, &id, &cat.splits, recorder).await?;
    }

    get_transaction_tx(tx, &id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(id))
}

pub async fn update_transaction_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    txn_id: &str,
    patch: &UpdateTransactionInput,
    mark_user_edited: bool,
    recorder: &mut Recorder,
) -> Result<TransactionRow, LedgerError> {
    let existing = get_transaction_tx(tx, txn_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction {txn_id}")))?;

    if patch.is_cleared == Some(false) && existing.is_reconciled == 1 {
        return Err(LedgerError::ReconciledLocked(
            "cannot un-clear a reconciled transaction".into(),
        ));
    }

    if let Some(pair_id) = &existing.transfer_pair_id {
        return update_transfer_leg_tx(tx, &existing, pair_id, patch, mark_user_edited, recorder)
            .await;
    }

    if existing.is_reconciled == 1 {
        if patch
            .amount_minor
            .is_some_and(|a| a != existing.amount_minor)
            || patch
                .posted_date
                .as_ref()
                .is_some_and(|d| d != &existing.posted_date)
        {
            return Err(LedgerError::ReconciledLocked(
                "cannot edit amount or posted_date of a reconciled transaction; unreconcile first"
                    .into(),
            ));
        }
        if patch.splits.is_some() || patch.clear_splits == Some(true) {
            return Err(LedgerError::ReconciledLocked(
                "cannot modify splits of a reconciled transaction".into(),
            ));
        }
    }

    if let Some(d) = &patch.posted_date {
        validate_iso_date(d)?;
    }
    let new_amount = patch.amount_minor.unwrap_or(existing.amount_minor);
    let new_date = patch
        .posted_date
        .clone()
        .unwrap_or_else(|| existing.posted_date.clone());

    let existing_splits = splits_for_txn_tx(tx, txn_id).await?;
    let clear_splits =
        patch.clear_splits == Some(true) || patch.splits.as_ref().is_some_and(|s| s.is_empty());

    let effective_splits: Option<Vec<SplitInput>> = if let Some(sp) = &patch.splits {
        if sp.is_empty() {
            None
        } else {
            Some(sp.clone())
        }
    } else if !existing_splits.is_empty() && !clear_splits {
        Some(
            existing_splits
                .iter()
                .map(|s| SplitInput {
                    category_id: s.category_id.clone(),
                    amount_minor: s.amount_minor,
                    memo: Some(s.memo.clone()),
                })
                .collect(),
        )
    } else {
        None
    };

    if patch.amount_minor.is_some()
        && !existing_splits.is_empty()
        && patch.splits.is_none()
        && !clear_splits
        && existing_splits.iter().map(|s| s.amount_minor).sum::<i64>() != new_amount
    {
        return Err(LedgerError::validation(
            "cannot change amount of split transaction without updating its splits",
        ));
    }

    let desired_category: Option<String> = if patch.clear_category == Some(true)
        || effective_splits.as_ref().is_some_and(|s| !s.is_empty())
    {
        None
    } else {
        patch.category_id.clone().or(existing.category_id.clone())
    };

    let account = get_account_tx(tx, &existing.account_id).await?.unwrap();
    let cat = validate_categorization(
        tx,
        &existing.budget_id,
        &account,
        new_amount,
        desired_category,
        effective_splits,
        recorder,
    )
    .await?;

    let (payee_id, raw_payee, normalized_payee) =
        if patch.payee_id.is_some() || patch.payee_name.is_some() {
            resolve_payee_fields_tx(
                tx,
                &existing.budget_id,
                patch.payee_id.clone(),
                patch.payee_name.clone(),
                recorder,
            )
            .await?
        } else {
            (
                existing.payee_id.clone(),
                existing.raw_payee.clone(),
                existing.normalized_payee.clone(),
            )
        };

    if let Some(rs) = &patch.review_status {
        validate_review_status(rs)?;
    }
    let review_status = patch.review_status.clone().unwrap_or_else(|| {
        if cat.defaulted_uncategorized {
            "needs_review".to_string()
        } else {
            existing.review_status.clone()
        }
    });

    let mut edited_names: Vec<&str> = Vec::new();
    if patch.posted_date.is_some() {
        edited_names.push("posted_date");
    }
    if patch.amount_minor.is_some() {
        edited_names.push("amount_minor");
    }
    if patch.payee_id.is_some() || patch.payee_name.is_some() {
        edited_names.push("payee_id");
    }
    if patch.memo.is_some() {
        edited_names.push("memo");
    }
    if patch.category_id.is_some()
        || patch.clear_category == Some(true)
        || patch.splits.is_some()
        || clear_splits
    {
        edited_names.push("category_id");
    }
    if patch.splits.is_some() {
        edited_names.push("splits");
    }
    let edited_json = if mark_user_edited && !edited_names.is_empty() {
        merge_edited_fields(&existing.user_edited_fields_json, &edited_names)
    } else {
        existing.user_edited_fields_json.clone()
    };

    let before_row = fetch_row_by_pk(
        tx,
        TableName::Transactions,
        &serde_json::json!({"id": txn_id}),
    )
    .await?
    .unwrap();
    let new_cleared = patch.is_cleared.map_or(existing.is_cleared, i64::from);
    sqlx::query(
        "UPDATE transactions SET posted_date = ?2, amount_minor = ?3, payee_id = ?4, raw_payee = ?5, normalized_payee = ?6, \
         memo = COALESCE(?7, memo), category_id = ?8, is_cleared = ?9, review_status = ?10, user_edited_fields_json = ?11, updated_at = ?12 \
         WHERE id = ?1",
    )
    .bind(txn_id)
    .bind(&new_date)
    .bind(new_amount)
    .bind(&payee_id)
    .bind(&raw_payee)
    .bind(&normalized_payee)
    .bind(&patch.memo)
    .bind(&cat.category_id)
    .bind(new_cleared)
    .bind(&review_status)
    .bind(&edited_json)
    .bind(now_iso())
    .execute(&mut **tx)
    .await?;

    let should_replace_splits = patch.splits.is_some() || clear_splits;
    if should_replace_splits {
        let old_split_rows = fetch_splits_for_txns(tx, &[txn_id.to_string()]).await?;
        sqlx::query("DELETE FROM transaction_splits WHERE transaction_id = ?1")
            .bind(txn_id)
            .execute(&mut **tx)
            .await?;
        if !old_split_rows.is_empty() {
            recorder.ops.push(InverseOp::DeleteRows {
                table: TableName::TransactionSplits,
                rows: old_split_rows,
            });
        }
        if !cat.splits.is_empty() {
            insert_splits_tx(tx, txn_id, &cat.splits, recorder).await?;
        }
    }

    let after_row = fetch_row_by_pk(
        tx,
        TableName::Transactions,
        &serde_json::json!({"id": txn_id}),
    )
    .await?
    .unwrap();
    if before_row != after_row {
        recorder.record_update(TableName::Transactions, before_row, after_row);
    }
    if patch.category_id.is_some() {
        let _ = crate::plaid::service::learn_pfc_from_transaction_tx(tx, txn_id).await;
    }

    get_transaction_tx(tx, txn_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(txn_id.into()))
}

async fn update_transfer_leg_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    leg: &TransactionRow,
    pair_id: &str,
    patch: &UpdateTransactionInput,
    mark_user_edited: bool,
    recorder: &mut Recorder,
) -> Result<TransactionRow, LedgerError> {
    let legs: Vec<TransactionRow> = sqlx::query_as::<_, TransactionRow>(&format!(
        "SELECT {TXN_COLS_UNPREFIXED} FROM transactions WHERE transfer_pair_id = ?1 ORDER BY id ASC"
    ))
    .bind(pair_id)
    .fetch_all(&mut **tx)
    .await?;
    if legs.len() != 2 {
        return Err(LedgerError::validation(format!(
            "transfer pair {pair_id} must have exactly 2 legs (found {})",
            legs.len()
        )));
    }
    let other = legs.iter().find(|l| l.id != leg.id).unwrap().clone();

    if patch.splits.as_ref().is_some_and(|s| !s.is_empty()) || patch.clear_splits == Some(true) {
        return Err(LedgerError::validation("transfer legs cannot be split"));
    }

    let new_date = patch
        .posted_date
        .clone()
        .unwrap_or_else(|| leg.posted_date.clone());
    if patch.posted_date.is_some() {
        validate_iso_date(&new_date)?;
    }

    if (patch.amount_minor.is_some() || patch.posted_date.is_some())
        && (leg.is_reconciled == 1 || other.is_reconciled == 1)
    {
        return Err(LedgerError::ReconciledLocked(
            "cannot edit amount/date of a reconciled transfer leg; unreconcile first".into(),
        ));
    }

    let new_leg_amount = patch.amount_minor.unwrap_or(leg.amount_minor);
    if new_leg_amount == 0 {
        return Err(LedgerError::validation(
            "transfer leg amount cannot be zero",
        ));
    }
    let new_other_amount = if patch.amount_minor.is_some() {
        -new_leg_amount
    } else {
        other.amount_minor
    };

    let leg_account = get_account_tx(tx, &leg.account_id).await?.unwrap();
    let other_account = get_account_tx(tx, &other.account_id).await?.unwrap();
    let can_categorize_leg = leg_account.include_in_budget == 1
        && is_cash_account_type(&leg_account.account_type)
        && other_account.include_in_budget == 0;

    let new_leg_cat: Option<String> = if can_categorize_leg {
        if patch.clear_category == Some(true) {
            return Err(LedgerError::validation(
                "off-budget transfer on-budget cash leg requires a category",
            ));
        } else if let Some(ref cid) = patch.category_id {
            validate_off_budget_transfer_category(tx, &leg.budget_id, cid, &leg_account)
                .await?
                .or(leg.category_id.clone())
        } else {
            leg.category_id.clone()
        }
    } else if patch
        .category_id
        .as_ref()
        .is_some_and(|cid| Some(cid) != leg.category_id.as_ref())
    {
        return Err(LedgerError::validation(
            "this transfer leg cannot be assigned a category (on-budget transfers and off-budget legs stay uncategorized)",
        ));
    } else if patch.clear_category == Some(true) {
        None
    } else {
        leg.category_id.clone()
    };

    let now = now_iso();
    let leg_target = (leg.id.clone(), new_leg_amount, new_leg_cat, true);
    let other_target = (
        other.id.clone(),
        new_other_amount,
        other.category_id.clone(),
        false,
    );

    for (tid, amount, cat, is_target_leg) in [leg_target, other_target] {
        let t = get_transaction_tx(tx, &tid).await?.unwrap();
        let mut fields: Vec<&str> = Vec::new();
        if patch.posted_date.is_some() {
            fields.push("posted_date");
        }
        if patch.amount_minor.is_some() {
            fields.push("amount_minor");
        }
        if patch.memo.is_some() {
            fields.push("memo");
        }
        if is_target_leg && (patch.category_id.is_some() || patch.clear_category == Some(true)) {
            fields.push("category_id");
        }
        let edited_json = if mark_user_edited && !fields.is_empty() {
            merge_edited_fields(&t.user_edited_fields_json, &fields)
        } else {
            t.user_edited_fields_json.clone()
        };
        let before = fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid}))
            .await?
            .unwrap();
        let memo_val = patch.memo.clone().unwrap_or_else(|| t.memo.clone());
        let new_cleared = if is_target_leg {
            patch.is_cleared.map_or(t.is_cleared, i64::from)
        } else {
            t.is_cleared
        };
        if new_cleared == 0 && t.is_reconciled == 1 {
            return Err(LedgerError::ReconciledLocked(
                "cannot un-clear reconciled leg".into(),
            ));
        }
        sqlx::query(
            "UPDATE transactions SET posted_date = ?2, amount_minor = ?3, memo = ?4, category_id = ?5, is_cleared = ?6, \
             user_edited_fields_json = ?7, updated_at = ?8 WHERE id = ?1",
        )
        .bind(&tid)
        .bind(&new_date)
        .bind(amount)
        .bind(&memo_val)
        .bind(&cat)
        .bind(new_cleared)
        .bind(&edited_json)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        let after = fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": tid}))
            .await?
            .unwrap();
        if before != after {
            recorder.record_update(TableName::Transactions, before, after);
        }
    }

    get_transaction_tx(tx, &leg.id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(leg.id.clone()))
}

async fn validate_off_budget_transfer_category(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    budget_id: &str,
    category_id: &str,
    cash_account: &Account,
) -> Result<Option<String>, LedgerError> {
    let cat = get_category_tx(tx, category_id)
        .await?
        .filter(|c| c.budget_id == budget_id)
        .ok_or_else(|| {
            LedgerError::validation("off-budget transfer category not found in budget")
        })?;
    if cat.is_credit_card_payment == 1 {
        return Err(LedgerError::validation(
            "off-budget transfer category cannot be a credit-card payment category",
        ));
    }
    if cat.is_income == 1 && !is_cash_account_type(&cash_account.account_type) {
        return Err(LedgerError::validation(
            "income category only allowed on cash accounts",
        ));
    }
    Ok(Some(category_id.to_string()))
}

pub async fn delete_transaction_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    txn_id: &str,
    recorder: &mut Recorder,
) -> Result<Vec<String>, LedgerError> {
    let existing = get_transaction_tx(tx, txn_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction {txn_id}")))?;
    if existing.is_reconciled == 1 {
        return Err(LedgerError::ReconciledLocked(
            "cannot delete a reconciled transaction; unreconcile first".into(),
        ));
    }

    let ids: Vec<String> = if let Some(pair_id) = &existing.transfer_pair_id {
        sqlx::query_scalar("SELECT id FROM transactions WHERE transfer_pair_id = ?1")
            .bind(pair_id)
            .fetch_all(&mut **tx)
            .await?
    } else {
        vec![txn_id.to_string()]
    };

    for id in &ids {
        let r = get_transaction_tx(tx, id).await?.unwrap();
        if r.is_reconciled == 1 {
            return Err(LedgerError::ReconciledLocked(
                "transfer partner leg is reconciled".into(),
            ));
        }
    }

    let split_rows = fetch_splits_for_txns(tx, &ids).await?;
    if !split_rows.is_empty() {
        recorder.ops.push(InverseOp::DeleteRows {
            table: TableName::TransactionSplits,
            rows: split_rows,
        });
    }
    let mut txn_rows = Vec::new();
    for id in &ids {
        if let Some(row) =
            fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": id})).await?
        {
            txn_rows.push(row);
        }
    }

    for id in &ids {
        sqlx::query("DELETE FROM transactions WHERE id = ?1")
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    for row in txn_rows {
        recorder.record_delete(TableName::Transactions, row);
    }
    Ok(ids)
}

pub async fn create_transfer_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    input: &CreateTransferInput,
    recorder: &mut Recorder,
) -> Result<(TransactionRow, TransactionRow), LedgerError> {
    if input.amount_minor <= 0 {
        return Err(LedgerError::validation(
            "transfer amount must be positive (magnitude in cents)",
        ));
    }
    if input.from_account_id == input.to_account_id {
        return Err(LedgerError::validation(
            "cannot transfer between the same account",
        ));
    }
    validate_iso_date(&input.posted_date)?;
    let from = get_account_tx(tx, &input.from_account_id)
        .await?
        .filter(|a| a.budget_id == input.budget_id)
        .ok_or_else(|| LedgerError::validation("source account not found in budget"))?;
    let to = get_account_tx(tx, &input.to_account_id)
        .await?
        .filter(|a| a.budget_id == input.budget_id)
        .ok_or_else(|| LedgerError::validation("destination account not found in budget"))?;
    if from.currency_code != to.currency_code {
        return Err(LedgerError::validation(format!(
            "currency mismatch between accounts ({} vs {})",
            from.currency_code, to.currency_code
        )));
    }

    let from_ob_cash = from.include_in_budget == 1 && is_cash_account_type(&from.account_type);
    let to_ob_cash = to.include_in_budget == 1 && is_cash_account_type(&to.account_type);
    let from_cc = from.account_type == "credit_card";
    let to_cc = to.account_type == "credit_card";

    if from_cc {
        return Err(LedgerError::validation(
            "transfers out of a credit card (CC -> any account / CC <-> CC) are not supported in v1 (see ACCOUNTING.md §6.4)",
        ));
    }

    let (from_cat, to_cat): (Option<String>, Option<String>) = if to_cc {
        if !from_ob_cash {
            return Err(LedgerError::validation(
                "credit-card payments must come from an on-budget cash account",
            ));
        }
        if input
            .category_id
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
        {
            return Err(LedgerError::validation(
                "credit-card payment transfers do not take a category (purchases are categorized)",
            ));
        }
        (None, None)
    } else if from_ob_cash && to_ob_cash {
        if input
            .category_id
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
        {
            return Err(LedgerError::validation(
                "transfers between on-budget cash accounts cannot be categorized",
            ));
        }
        (None, None)
    } else if (from_ob_cash && to.include_in_budget == 0)
        || (to_ob_cash && from.include_in_budget == 0)
    {
        let cid = input
            .category_id
            .as_deref()
            .filter(|c| !c.trim().is_empty())
            .ok_or_else(|| {
                LedgerError::validation(
                    "transfers involving an off-budget account require a category (income or expense) on the on-budget cash leg",
                )
            })?;
        let cash_account = if from_ob_cash { &from } else { &to };
        let validated =
            validate_off_budget_transfer_category(tx, &input.budget_id, cid, cash_account)
                .await?
                .unwrap();
        if from_ob_cash {
            (Some(validated), None)
        } else {
            (None, Some(validated))
        }
    } else {
        (None, None)
    };

    let pair_id = new_id();
    let from_txn_id = new_id();
    let to_txn_id = new_id();
    let now = now_iso();
    let cleared = i64::from(input.is_cleared.unwrap_or(false));
    let memo = input.memo.as_deref().unwrap_or("");
    let raw_from = format!("Transfer to {}", to.name);
    let raw_to = format!("Transfer from {}", from.name);
    let norm_from = normalize_payee(&raw_from);
    let norm_to = normalize_payee(&raw_to);

    for (id, acc_id, amount, payee_raw, payee_norm, cat) in [
        (
            &from_txn_id,
            &from.id,
            -input.amount_minor,
            &raw_from,
            &norm_from,
            &from_cat,
        ),
        (
            &to_txn_id,
            &to.id,
            input.amount_minor,
            &raw_to,
            &norm_to,
            &to_cat,
        ),
    ] {
        sqlx::query(
            "INSERT INTO transactions (id, budget_id, account_id, posted_date, amount_minor, raw_payee, normalized_payee, memo, \
             is_cleared, is_reconciled, pending, source, is_opening_balance, transfer_pair_id, category_id, review_status, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, 'manual', 0, ?10, ?11, 'ok', ?12, ?12)",
        )
        .bind(id)
        .bind(&input.budget_id)
        .bind(acc_id)
        .bind(&input.posted_date)
        .bind(amount)
        .bind(payee_raw)
        .bind(payee_norm)
        .bind(memo)
        .bind(cleared)
        .bind(&pair_id)
        .bind(cat)
        .bind(&now)
        .execute(&mut **tx)
        .await?;
        if let Some(row) =
            fetch_row_by_pk(tx, TableName::Transactions, &serde_json::json!({"id": id})).await?
        {
            recorder.record_create(TableName::Transactions, row);
        }
    }

    let from_leg = get_transaction_tx(tx, &from_txn_id).await?.unwrap();
    let to_leg = get_transaction_tx(tx, &to_txn_id).await?.unwrap();
    Ok((from_leg, to_leg))
}

pub async fn set_cleared_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    txn_id: &str,
    is_cleared: bool,
    recorder: &mut Recorder,
) -> Result<(), LedgerError> {
    let t = get_transaction_tx(tx, txn_id)
        .await?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction {txn_id}")))?;
    if !is_cleared && t.is_reconciled == 1 {
        return Err(LedgerError::ReconciledLocked(
            "cannot un-clear reconciled transaction".into(),
        ));
    }
    let before = fetch_row_by_pk(
        tx,
        TableName::Transactions,
        &serde_json::json!({"id": txn_id}),
    )
    .await?
    .unwrap();
    sqlx::query("UPDATE transactions SET is_cleared = ?2, updated_at = ?3 WHERE id = ?1")
        .bind(txn_id)
        .bind(i64::from(is_cleared))
        .bind(now_iso())
        .execute(&mut **tx)
        .await?;
    let after = fetch_row_by_pk(
        tx,
        TableName::Transactions,
        &serde_json::json!({"id": txn_id}),
    )
    .await?
    .unwrap();
    recorder.record_update(TableName::Transactions, before, after);
    Ok(())
}

fn push_filter_conditions(
    qb: &mut QueryBuilder<'_, sqlx::Sqlite>,
    budget_id: &str,
    filter: &TransactionFilter,
) -> Result<(), LedgerError> {
    qb.push("t.source_deleted_at IS NULL AND t.budget_id = ")
        .push_bind(budget_id.to_string());
    if filter.include_opening == Some(false) {
        qb.push(" AND t.is_opening_balance = 0");
    }
    if let Some(aid) = &filter.account_id {
        qb.push(" AND t.account_id = ").push_bind(aid.clone());
    }
    if let Some(cid) = &filter.category_id {
        qb.push(" AND (t.category_id = ").push_bind(cid.clone())
            .push(" OR EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id AND s.category_id = ")
            .push_bind(cid.clone())
            .push("))");
    }
    if filter.uncategorized_only == Some(true) {
        qb.push(
            " AND t.pending = 0 AND t.transfer_pair_id IS NULL AND t.is_opening_balance = 0 \
             AND NOT EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id) \
             AND EXISTS (SELECT 1 FROM accounts ua WHERE ua.id = t.account_id AND ua.include_in_budget = 1) \
             AND (t.category_id IS NULL OR t.category_id IN (SELECT id FROM categories WHERE budget_id = ",
        )
        .push_bind(budget_id.to_string())
        .push(" AND name = ")
        .push_bind(crate::ledger::categories::UNCATEGORIZED_NAME)
        .push(" AND is_income = 0 AND is_credit_card_payment = 0))");
    }
    if let Some(src) = &filter.source {
        if !src.is_empty() {
            qb.push(" AND t.source = ").push_bind(src.clone());
        }
    }
    if let Some(rs) = &filter.review_status {
        if !rs.is_empty() {
            qb.push(" AND t.review_status = ").push_bind(rs.clone());
        }
    }
    if let Some(q) = &filter.search {
        let q = q.trim();
        if !q.is_empty() {
            qb.push(" AND (t.raw_payee LIKE '%' || ")
                .push_bind(q.to_string())
                .push(" || '%' OR t.memo LIKE '%' || ")
                .push_bind(q.to_string())
                .push(" || '%')");
        }
    }
    if let Some(m) = &filter.month {
        validate_ym(m)?;
        let first = format!("{m}-01");
        let last = crate::ledger::last_day_of_month(m);
        qb.push(" AND t.posted_date >= ")
            .push_bind(first)
            .push(" AND t.posted_date <= ")
            .push_bind(last);
    }
    if let Some(fd) = &filter.from_date {
        validate_iso_date(fd)?;
        qb.push(" AND t.posted_date >= ").push_bind(fd.clone());
    }
    if let Some(td) = &filter.to_date {
        validate_iso_date(td)?;
        qb.push(" AND t.posted_date <= ").push_bind(td.clone());
    }
    if let Some(cleared) = filter.is_cleared {
        qb.push(" AND t.is_cleared = ")
            .push_bind(i64::from(cleared));
    }
    Ok(())
}

pub async fn list_transactions(
    pool: &SqlitePool,
    budget_id: &str,
    filter: &TransactionFilter,
) -> Result<TransactionPage, LedgerError> {
    let mut count_qb =
        QueryBuilder::<sqlx::Sqlite>::new("SELECT COUNT(*) FROM transactions t WHERE ");
    push_filter_conditions(&mut count_qb, budget_id, filter)?;
    let total_count: i64 = count_qb.build_query_scalar().fetch_one(pool).await?;

    let mut qb = QueryBuilder::<sqlx::Sqlite>::new("SELECT t.id FROM transactions t WHERE ");
    push_filter_conditions(&mut qb, budget_id, filter)?;
    qb.push(" ORDER BY t.posted_date DESC, t.id DESC LIMIT ")
        .push_bind(filter.limit.unwrap_or(100).clamp(1, 1000))
        .push(" OFFSET ")
        .push_bind(filter.offset.unwrap_or(0).max(0));
    let ids: Vec<String> = qb.build_query_scalar().fetch_all(pool).await?;

    if ids.is_empty() {
        return Ok(TransactionPage {
            items: Vec::new(),
            total_count,
        });
    }

    let mut id_qb = QueryBuilder::<sqlx::Sqlite>::new(format!(
        "SELECT {TXN_COLS_UNPREFIXED} FROM transactions WHERE id IN ("
    ));
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            id_qb.push(", ");
        }
        id_qb.push_bind(id);
    }
    id_qb.push(")");
    let rows: Vec<TransactionRow> = id_qb.build_query_as().fetch_all(pool).await?;
    let mut by_id: HashMap<String, TransactionRow> =
        rows.into_iter().map(|r| (r.id.clone(), r)).collect();
    let ordered_rows: Vec<TransactionRow> = ids.iter().filter_map(|id| by_id.remove(id)).collect();

    let accounts = sqlx::query_as::<_, Account>(&format!(
        "SELECT {ACCOUNT_COLS} FROM accounts WHERE budget_id = ?1"
    ))
    .bind(budget_id)
    .fetch_all(pool)
    .await?;
    let acct_map: HashMap<String, Account> =
        accounts.into_iter().map(|a| (a.id.clone(), a)).collect();

    let cat_map: HashMap<String, String> =
        sqlx::query("SELECT id, name FROM categories WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_all(pool)
            .await?
            .into_iter()
            .filter_map(|r| {
                Some((
                    r.try_get::<String, _>("id").ok()?,
                    r.try_get::<String, _>("name").ok()?,
                ))
            })
            .collect();
    let payee_map: HashMap<String, String> =
        sqlx::query("SELECT id, display_name FROM payees WHERE budget_id = ?1")
            .bind(budget_id)
            .fetch_all(pool)
            .await?
            .into_iter()
            .filter_map(|r| {
                Some((
                    r.try_get::<String, _>("id").ok()?,
                    r.try_get::<String, _>("display_name").ok()?,
                ))
            })
            .collect();

    let pair_ids: Vec<String> = ordered_rows
        .iter()
        .filter_map(|r| r.transfer_pair_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut partner_map: HashMap<String, Vec<(String, String)>> = HashMap::new();
    if !pair_ids.is_empty() {
        let mut pqb = QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT transfer_pair_id, id, account_id FROM transactions WHERE transfer_pair_id IN (",
        );
        for (i, pid) in pair_ids.iter().enumerate() {
            if i > 0 {
                pqb.push(", ");
            }
            pqb.push_bind(pid);
        }
        pqb.push(")");
        let prows = pqb.build().fetch_all(pool).await?;
        for pr in prows {
            let pair: String = pr.get("transfer_pair_id");
            let pid: String = pr.get("id");
            let aid: String = pr.get("account_id");
            partner_map.entry(pair).or_default().push((pid, aid));
        }
    }

    let mut s_splits_qb = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, transaction_id, category_id, amount_minor, memo, sort_order FROM transaction_splits WHERE transaction_id IN (",
    );
    for (i, r) in ordered_rows.iter().enumerate() {
        if i > 0 {
            s_splits_qb.push(", ");
        }
        s_splits_qb.push_bind(&r.id);
    }
    s_splits_qb.push(") ORDER BY sort_order ASC, id ASC");
    let all_splits: Vec<TransactionSplit> = s_splits_qb.build_query_as().fetch_all(pool).await?;
    let mut split_map: HashMap<String, Vec<TransactionSplit>> = HashMap::new();
    for s in all_splits {
        split_map
            .entry(s.transaction_id.clone())
            .or_default()
            .push(s);
    }

    let mut items = Vec::with_capacity(ordered_rows.len());
    for t in ordered_rows {
        let acc = acct_map.get(&t.account_id);
        let (transfer_account_id, transfer_account_name) = match &t.transfer_pair_id {
            Some(pid) => {
                let other = partner_map
                    .get(pid)
                    .and_then(|legs| legs.iter().find(|(lid, _)| lid != &t.id));
                let other_aid = other.map(|(_, aid)| aid.clone());
                let other_name = other_aid
                    .as_ref()
                    .and_then(|aid| acct_map.get(aid))
                    .map(|a| a.name.clone());
                (other_aid, other_name)
            }
            None => (None, None),
        };
        items.push(TransactionView {
            payee_name: t
                .payee_id
                .as_ref()
                .and_then(|pid| payee_map.get(pid))
                .cloned()
                .or_else(|| {
                    if t.raw_payee.is_empty() {
                        None
                    } else {
                        Some(t.raw_payee.clone())
                    }
                }),
            account_name: acc.map(|a| a.name.clone()).unwrap_or_default(),
            account_type: acc.map(|a| a.account_type.clone()).unwrap_or_default(),
            category_name: t
                .category_id
                .as_ref()
                .and_then(|cid| cat_map.get(cid))
                .cloned(),
            splits: split_map.remove(&t.id).unwrap_or_default(),
            transfer_account_id,
            transfer_account_name,
            txn: t,
        });
    }

    Ok(TransactionPage { items, total_count })
}
