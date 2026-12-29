use super::*;

impl PlaidService {
    // -----------------------------------------------------------------------
    // Sync orchestration
    // -----------------------------------------------------------------------

    pub async fn sync_now(
        &self,
        item_id: Option<&str>,
    ) -> Result<Vec<PlaidSyncSummary>, PlaidError> {
        match item_id {
            Some(id) => Ok(vec![self.sync_item(id).await?]),
            None => {
                let items = sqlx::query_as::<_, PlaidItemRow>(&format!(
                    "SELECT {ITEM_COLS} FROM plaid_items WHERE status = 'active' ORDER BY created_at ASC"
                ))
                .fetch_all(self.pool())
                .await?;
                let mut out = Vec::new();
                for it in items {
                    match self.sync_item(&it.item_id).await {
                        Ok(s) => out.push(s),
                        Err(err) => {
                            let summary = self.failed_sync_summary(&it.item_id, &err).await;
                            tracing::warn!(
                                item_id = %it.item_id,
                                error_code = ?summary.error_code,
                                error_message = ?summary.error_message,
                                "Plaid batch sync item failed"
                            );
                            out.push(summary);
                        }
                    }
                    if self.runtime.inter_item_delay_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(
                            self.runtime.inter_item_delay_ms,
                        ))
                        .await;
                    }
                }
                Ok(out)
            }
        }
    }

    pub async fn force_refresh(&self, item_id: &str) -> Result<String, PlaidError> {
        let item = self.load_item(item_id).await?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        let api = self.client_for_env_str(&item.environment)?;
        let request_id = api.refresh_transactions(&access_token).await?;
        // Kick an immediate cursor sync too (fresh data arrives asynchronously from the bank).
        let _ = self.sync_item(item_id).await;
        Ok(format!(
            "Bank refresh requested{} — Plaid pulls bank updates asynchronously; check Sync again in a few minutes.",
            request_id.map(|r| format!(" (request_id: {r})")).unwrap_or_default()
        ))
    }

    pub async fn run_due_sync_pass(&self) -> Result<Vec<PlaidSyncSummary>, PlaidError> {
        let cfg = self.get_config().await?;
        if !cfg.auto_sync_enabled || !cfg.configured {
            return Ok(Vec::new());
        }
        sqlx::query("UPDATE plaid_settings SET last_auto_sync_at = ?1 WHERE id = 1")
            .bind(now_iso())
            .execute(self.pool())
            .await?;

        let now = Utc::now();
        let interval_secs = cfg.sync_interval_minutes * 60;
        let items = sqlx::query_as::<_, PlaidItemRow>(&format!(
            "SELECT {ITEM_COLS} FROM plaid_items WHERE status = 'active' AND environment = ?1 ORDER BY created_at ASC"
        ))
        .bind(&cfg.environment)
        .fetch_all(self.pool())
        .await?;

        let due: Vec<String> = items
            .into_iter()
            .filter(|it| sync_due(it.last_sync_at.as_deref(), now, interval_secs))
            .map(|it| it.item_id)
            .collect();
        let svc = self.clone();
        let out = run_due_pass(
            due,
            std::time::Duration::from_millis(self.runtime.inter_item_delay_ms),
            move |item_id| {
                let svc = svc.clone();
                async move {
                    match svc.sync_item(&item_id).await {
                        Ok(s) => Some(s),
                        Err(err) => {
                            let summary = svc.failed_sync_summary(&item_id, &err).await;
                            tracing::warn!(
                                item_id = %item_id,
                                error_code = ?summary.error_code,
                                error_message = ?summary.error_message,
                                "Plaid scheduled sync item failed"
                            );
                            Some(summary)
                        }
                    }
                }
            },
        )
        .await;
        Ok(out)
    }
}
