//! Transaction search tool handler.

use serde_json::{json, Value};

use crate::ai::privacy::strip_sensitive_text;
use crate::ai::AiError;

use super::cards::{TransactionsCardData, TxCardItem};
use super::{ToolContext, ToolOutput, UiCard};

pub(super) async fn tool_search_transactions(
    ctx: &ToolContext<'_>,
    args: &Value,
) -> Result<ToolOutput, AiError> {
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(25)
        .clamp(1, 100);
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let category_id = args
        .get("categoryId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let month = args
        .get("month")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if let Some(m) = month {
        crate::ledger::validate_ym(m)?;
    }

    // Rebuild clean ordered parameter binding: base filter params, then limit, then excluded params
    // because LIMIT placeholder precedes account_id IN placeholders in `sql`.
    let mut base_binds: Vec<String> = vec![ctx.budget_id.to_string()];
    let mut extra_clean = String::new();
    if !query.is_empty() {
        extra_clean.push_str(" AND (t.raw_payee LIKE ? OR t.memo LIKE ?)");
        let pat = format!("%{}%", query.replace(['%', '_'], ""));
        base_binds.push(pat.clone());
        base_binds.push(pat);
    }
    if let Some(cid) = category_id {
        extra_clean.push_str(
            " AND (t.category_id = ? OR EXISTS (SELECT 1 FROM transaction_splits s WHERE s.transaction_id = t.id AND s.category_id = ?))",
        );
        base_binds.push(cid.to_string());
        base_binds.push(cid.to_string());
    }
    if let Some(m) = month {
        extra_clean.push_str(" AND substr(t.posted_date, 1, 7) = ?");
        base_binds.push(m.to_string());
    }
    let excluded_list: Vec<String> = {
        let mut v: Vec<String> = ctx.excluded_accounts.iter().cloned().collect();
        v.sort();
        v
    };
    let ex_clause = if excluded_list.is_empty() {
        "".to_string()
    } else {
        format!(
            " AND t.account_id NOT IN ({})",
            excluded_list
                .iter()
                .map(|_| "?")
                .collect::<Vec<_>>()
                .join(",")
        )
    };

    let final_select = format!(
        "SELECT t.id, t.account_id, t.posted_date, t.amount_minor, t.raw_payee, COALESCE(t.normalized_payee, ''), \
         t.memo, t.category_id, CASE WHEN t.category_id IS NOT NULL THEN COALESCE(c.name, 'Uncategorized') WHEN EXISTS (SELECT 1 FROM transaction_splits sp WHERE sp.transaction_id = t.id) THEN 'Split' ELSE 'Uncategorized' END, COALESCE(a.name, '') \
         FROM transactions t JOIN accounts a ON a.id = t.account_id LEFT JOIN categories c ON c.id = t.category_id \
         WHERE t.budget_id = ? AND t.source_deleted_at IS NULL AND t.pending = 0 \
           AND t.is_opening_balance = 0 AND t.transfer_pair_id IS NULL{extra_clean}{ex_clause} \
         ORDER BY t.posted_date DESC, t.id DESC LIMIT ?"
    );
    let final_count = format!(
        "SELECT COUNT(*) FROM transactions t \
         WHERE t.budget_id = ? AND t.source_deleted_at IS NULL AND t.pending = 0 \
           AND t.is_opening_balance = 0 AND t.transfer_pair_id IS NULL{extra_clean}{ex_clause}"
    );

    let mut qb = sqlx::query_as::<
        _,
        (
            String,
            String,
            String,
            i64,
            String,
            String,
            String,
            Option<String>,
            String,
            String,
        ),
    >(&final_select);
    let mut cb = sqlx::query_scalar::<_, i64>(&final_count);
    for b in &base_binds {
        qb = qb.bind(b.clone());
        cb = cb.bind(b.clone());
    }
    for e in &excluded_list {
        qb = qb.bind(e.clone());
        cb = cb.bind(e.clone());
    }
    qb = qb.bind(limit);

    let rows = qb.fetch_all(ctx.pool).await?;
    let total_count: i64 = cb.fetch_one(ctx.pool).await?;

    let mut ui_items = Vec::with_capacity(rows.len());
    let mut model_items = Vec::with_capacity(rows.len());
    for (id, acct_id, date, amt, raw_payee, norm, memo, _cid, cat_name, acct_name) in rows {
        let clean_payee = strip_sensitive_text(&raw_payee);
        let model_merchant = ctx.merchant_for_model(&raw_payee, Some(&norm));
        let mut m_obj = json!({
            "id": id,
            "date": date,
            "merchant": model_merchant,
            "amount": ctx.amount_str(amt),
            "categoryName": cat_name,
            "account": ctx.alias_for(&acct_id),
        });
        if ctx.scope.include_memos_chat {
            let clean_memo = strip_sensitive_text(&memo);
            if !clean_memo.is_empty() {
                m_obj["memo"] = json!(clean_memo);
            }
        }
        model_items.push(m_obj);
        ui_items.push(TxCardItem {
            id,
            date,
            payee: clean_payee,
            memo,
            amount_minor: amt,
            account_name: acct_name,
            category_name: cat_name,
        });
    }
    let truncated = total_count > limit;
    let summary = format!(
        "Found {total_count} matching transactions (showing {})",
        ui_items.len()
    );
    Ok(ToolOutput {
        model_payload: json!({
            "totalCount": total_count,
            "returnedCount": model_items.len(),
            "truncated": truncated,
            "transactions": model_items,
        }),
        ui_card: Some(UiCard::Transactions {
            data: TransactionsCardData {
                query,
                total_count,
                truncated,
                items: ui_items,
            },
        }),
        summary,
        created_proposal: None,
    })
}
