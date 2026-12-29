use super::*;

impl PlaidService {
    pub async fn disconnect_item(
        &self,
        item_id: &str,
        mode: &str,
    ) -> Result<PlaidDisconnectResult, PlaidError> {
        if !matches!(mode, "keep_history" | "delete_imported_history") {
            return Err(PlaidError::InvalidInput(
                "mode must be keep_history or delete_imported_history".into(),
            ));
        }
        let item = self.load_item(item_id).await?;
        let env = PlaidEnvironment::parse(&item.environment)?;
        let token_key = access_token_key(env, item_id);
        let access_token = self.secrets.get_secret(&token_key)?;

        // Best-effort revoke on Plaid (never block local disconnect on network/token failure).
        let mut revoke_warning: Option<String> = None;
        match &access_token {
            Some(tok) => {
                let api = self.client_for_env_str(&item.environment)?;
                if let Err(e) = api.remove_item(tok).await {
                    revoke_warning = Some(format!(
                        "Plaid /item/remove failed ({}); local connection removed anyway.",
                        sanitize_display_message(&e.to_string(), &[tok.as_str()])
                    ));
                }
            }
            None => {
                revoke_warning = Some(
                    "No local access_token stored; skipped Plaid /item/remove and removed locally."
                        .into(),
                );
            }
        }

        let mut tx = self.pool().begin().await?;
        let mut deleted_count = 0i64;
        let mut undo_batch_id: Option<String> = None;

        // Find local accounts linked to this item (directly or via plaid_accounts).
        let local_accts = sqlx::query(
            "SELECT DISTINCT id, budget_id FROM accounts WHERE plaid_item_id = ?1 OR plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
        )
        .bind(item_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut local_pairs: Vec<(String, String)> = Vec::new();
        for row in local_accts {
            local_pairs.push((
                row.try_get::<String, _>("id")?,
                row.try_get::<String, _>("budget_id")?,
            ));
        }

        let now = now_iso();
        if mode == "delete_imported_history" {
            let (deleted, batch_id) = crate::connectors::disconnect::delete_source_history_tx(
                &mut tx,
                &local_pairs,
                "plaid",
                "Disconnect bank and delete {count} imported transactions",
                "plaid_sync",
            )
            .await?;
            deleted_count = deleted;
            undo_batch_id = batch_id;
        }
        // Clear bank links on surviving accounts.
        sqlx::query(
            "UPDATE accounts SET plaid_account_id = NULL, plaid_item_id = NULL, plaid_balance_current_minor = NULL, plaid_balance_updated_at = NULL, updated_at = ?2 WHERE plaid_item_id = ?1 OR plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
        )
        .bind(item_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        // Remove plaid_items (cascades plaid_accounts via FK); session link history retained without secrets.
        sqlx::query("DELETE FROM plaid_items WHERE item_id = ?1")
            .bind(item_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        self.secrets.delete_secret(&token_key)?;
        if let Ok(mut m) = self.runtime.last_summaries.lock() {
            m.remove(item_id);
        }

        Ok(PlaidDisconnectResult {
            item_id: item_id.to_string(),
            mode: mode.to_string(),
            deleted_transaction_count: deleted_count,
            undo_batch_id,
            warning_if_plaid_remove_failed: revoke_warning,
        })
    }
}
