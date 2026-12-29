//! Shared disconnect history-delete transaction body for bank connectors.

use std::collections::BTreeMap;

use crate::db::undo::{
    fetch_row_by_pk, fetch_splits_for_txns, insert_change_batch, InverseOp, Recorder, TableName,
};
use crate::ledger::LedgerError;

/// Delete connector-imported transactions inside an open SQLite transaction, recording
/// `InverseOp::DeleteRows` entries and a change batch per affected budget.
///
/// `local_pairs` is `(local_account_id, budget_id)`. `source` must be one of the connector source
/// literals (`"plaid"` / `"simplefin"`). `description` may contain a `{count}` placeholder that is
/// replaced with the total number of deleted transactions.
pub async fn delete_source_history_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    local_pairs: &[(String, String)],
    source: &'static str,
    description: &str,
    batch_source: &str,
) -> Result<(i64, Option<String>), LedgerError> {
    let mut recs: BTreeMap<String, Recorder> = BTreeMap::new();
    let mut deleted_count = 0i64;

    for (lid, budget_id) in local_pairs {
        let tx_ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM transactions WHERE account_id = ?1 AND source = '{source}'"
        ))
        .bind(lid)
        .fetch_all(&mut **tx)
        .await?;
        if tx_ids.is_empty() {
            continue;
        }
        deleted_count += tx_ids.len() as i64;
        let rec = recs.entry(budget_id.clone()).or_default();
        let split_rows = fetch_splits_for_txns(tx, &tx_ids).await?;
        if !split_rows.is_empty() {
            rec.ops.push(InverseOp::DeleteRows {
                table: TableName::TransactionSplits,
                rows: split_rows,
            });
        }
        let mut txn_rows = Vec::with_capacity(tx_ids.len());
        for tid in &tx_ids {
            if let Some(r) = fetch_row_by_pk(
                tx,
                TableName::Transactions,
                &serde_json::json!({ "id": tid }),
            )
            .await?
            {
                txn_rows.push(r);
            }
        }
        rec.ops.push(InverseOp::DeleteRows {
            table: TableName::Transactions,
            rows: txn_rows,
        });
        sqlx::query(&format!(
            "DELETE FROM transactions WHERE account_id = ?1 AND source = '{source}'"
        ))
        .bind(lid)
        .execute(&mut **tx)
        .await?;
    }

    let desc = description.replace("{count}", &deleted_count.to_string());
    let mut undo_batch_id: Option<String> = None;
    for (bid, rec) in recs {
        if rec.ops.is_empty() {
            continue;
        }
        let cb = insert_change_batch(tx, &bid, &desc, batch_source, rec, true).await?;
        if undo_batch_id.is_none() {
            undo_batch_id = cb.map(|c| c.id);
        }
    }

    Ok((deleted_count, undo_batch_id))
}
