use super::*;

impl PlaidService {
    pub async fn list_removed_transactions(
        &self,
        budget_id: &str,
    ) -> Result<Vec<RemovedTransactionView>, PlaidError> {
        let rows = sqlx::query(
            "SELECT t.id, t.budget_id, t.account_id, a.name AS account_name, t.posted_date, t.amount_minor, \
             COALESCE(p.display_name, t.raw_payee) AS payee_name, c.name AS category_name, t.source, t.pending, t.source_deleted_at \
             FROM transactions t \
             JOIN accounts a ON a.id = t.account_id \
             LEFT JOIN payees p ON p.id = t.payee_id \
             LEFT JOIN categories c ON c.id = t.category_id \
             WHERE t.budget_id = ?1 AND t.source_deleted_at IS NOT NULL \
             ORDER BY t.source_deleted_at DESC, t.posted_date DESC LIMIT 500",
        )
        .bind(budget_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok(RemovedTransactionView {
                    id: r.try_get("id")?,
                    budget_id: r.try_get("budget_id")?,
                    account_id: r.try_get("account_id")?,
                    account_name: r.try_get("account_name")?,
                    posted_date: r.try_get("posted_date")?,
                    amount_minor: r.try_get("amount_minor")?,
                    payee_name: r.try_get("payee_name")?,
                    category_name: r.try_get("category_name")?,
                    source: r.try_get("source")?,
                    pending: r.try_get("pending")?,
                    source_deleted_at: r.try_get("source_deleted_at")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(PlaidError::from)
    }

    pub async fn keep_removed_transactions(&self, ids: &[String]) -> Result<i64, PlaidError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut tx = self.pool().begin().await?;
        let mut budgets = BTreeSet::new();
        let mut count = 0i64;
        for id in ids {
            let bid: Option<String> = sqlx::query_scalar(
                "SELECT budget_id FROM transactions WHERE id = ?1 AND source_deleted_at IS NOT NULL",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(bid) = bid {
                sqlx::query("UPDATE transactions SET source_deleted_at = NULL, updated_at = ?2 WHERE id = ?1")
                    .bind(id)
                    .bind(now_iso())
                    .execute(&mut *tx)
                    .await?;
                budgets.insert(bid);
                count += 1;
            }
        }
        tx.commit().await?;
        Ok(count)
    }

    pub async fn confirm_remove_transactions(
        &self,
        budget_id: &str,
        ids: &[String],
    ) -> Result<ConfirmRemoveResult, PlaidError> {
        if ids.is_empty() {
            return Ok(ConfirmRemoveResult {
                deleted_transaction_count: 0,
                undo_batch_id: None,
            });
        }
        let mut tx = self.pool().begin().await?;
        let mut rec = Recorder::new();
        let mut deleted = 0i64;
        let mut txn_rows = Vec::new();
        for id in ids {
            let pk = serde_json::json!({"id": id});
            if let Some(row) = fetch_row_by_pk(&mut tx, TableName::Transactions, &pk).await? {
                if row.get("budget_id").and_then(|v| v.as_str()) != Some(budget_id) {
                    continue;
                }
                txn_rows.push(row);
                deleted += 1;
            }
        }
        if deleted == 0 {
            tx.commit().await?;
            return Ok(ConfirmRemoveResult {
                deleted_transaction_count: 0,
                undo_batch_id: None,
            });
        }
        let split_rows = fetch_splits_for_txns(&mut tx, ids).await?;
        // Record deletes so undo re-inserts transactions (depth 2) before splits (depth 3).
        if !split_rows.is_empty() {
            rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
                table: TableName::TransactionSplits,
                rows: split_rows,
            });
        }
        rec.ops.push(crate::db::undo::InverseOp::DeleteRows {
            table: TableName::Transactions,
            rows: txn_rows,
        });

        for id in ids {
            sqlx::query("DELETE FROM transactions WHERE id = ?1 AND budget_id = ?2")
                .bind(id)
                .bind(budget_id)
                .execute(&mut *tx)
                .await?;
        }
        let cb = finish_budget_mutation_tx(
            &mut tx,
            budget_id,
            &format!("Remove {deleted} bank-deleted transactions"),
            "user",
            rec,
        )
        .await?;
        tx.commit().await?;
        Ok(ConfirmRemoveResult {
            deleted_transaction_count: deleted,
            undo_batch_id: cb.map(|c| c.id),
        })
    }
}
