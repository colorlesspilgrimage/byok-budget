use super::*;

impl PlaidService {
    // -----------------------------------------------------------------------
    // Item listing & views
    // -----------------------------------------------------------------------

    pub async fn list_items(&self) -> Result<Vec<PlaidItemView>, PlaidError> {
        let rows = sqlx::query_as::<_, PlaidItemRow>(&format!(
            "SELECT {ITEM_COLS} FROM plaid_items WHERE status != 'removed' ORDER BY institution_name ASC, created_at ASC"
        ))
        .fetch_all(self.pool())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(self.build_item_view(&r).await?);
        }
        Ok(out)
    }

    async fn build_item_view(&self, r: &PlaidItemRow) -> Result<PlaidItemView, PlaidError> {
        let consent_expires_in_days: Option<i64> = r
            .consent_expiration_time
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| (t.with_timezone(&Utc) - Utc::now()).num_seconds() / 86_400);
        let consent_warning = consent_expires_in_days.is_some_and(|d| d <= 14);

        let pa_rows = sqlx::query(
            "SELECT plaid_account_id, name, mask, type, subtype, current_balance_minor, iso_currency_code, tracking_mode, linked_local_account_id \
             FROM plaid_accounts WHERE item_id = ?1 ORDER BY mask ASC, plaid_account_id ASC",
        )
        .bind(&r.item_id)
        .fetch_all(self.pool())
        .await?;

        let local_accts: Vec<(String, Option<String>, i64)> = {
            let rows = sqlx::query(
                "SELECT a.id, a.plaid_account_id, COALESCE((SELECT SUM(t.amount_minor) FROM transactions t WHERE t.account_id = a.id AND t.source_deleted_at IS NULL AND t.pending = 0), 0) AS bal \
                 FROM accounts a WHERE a.plaid_item_id = ?1 OR a.plaid_account_id IN (SELECT plaid_account_id FROM plaid_accounts WHERE item_id = ?1)",
            )
            .bind(&r.item_id)
            .fetch_all(self.pool())
            .await?;
            rows.into_iter()
                .map(|row| {
                    Ok((
                        row.try_get("id")?,
                        row.try_get("plaid_account_id")?,
                        row.try_get("bal")?,
                    ))
                })
                .collect::<Result<Vec<_>, sqlx::Error>>()?
        };

        let mut accounts = Vec::new();
        let mut linked_ids = HashSet::new();
        for pa in pa_rows {
            let paid: String = pa.try_get("plaid_account_id")?;
            let linked: Option<String> = pa.try_get("linked_local_account_id")?;
            let matched = local_accts.iter().find(|(lid, lpa, _)| {
                linked.as_deref() == Some(lid.as_str()) || lpa.as_deref() == Some(paid.as_str())
            });
            if let Some((lid, _, _)) = matched {
                linked_ids.insert(lid.clone());
            }
            accounts.push(PlaidAccountView {
                plaid_account_id: paid,
                name: pa.try_get("name")?,
                mask: pa.try_get("mask")?,
                plaid_type: pa.try_get::<Option<String>, _>("type")?.unwrap_or_default(),
                subtype: pa.try_get("subtype")?,
                current_balance_minor: pa.try_get("current_balance_minor")?,
                iso_currency_code: pa.try_get("iso_currency_code")?,
                tracking_mode: pa.try_get("tracking_mode")?,
                linked_local_account_id: matched.map(|m| m.0.clone()),
                local_balance_minor: matched.map(|m| m.2),
            });
        }

        let last_sync_summary = self
            .runtime
            .last_summaries
            .lock()
            .ok()
            .and_then(|m| m.get(&r.item_id).cloned());

        Ok(PlaidItemView {
            item_id: r.item_id.clone(),
            environment: r.environment.clone(),
            institution_id: r.institution_id.clone(),
            institution_name: r.institution_name.clone(),
            status: r.status.clone(),
            consent_expiration_time: r.consent_expiration_time.clone(),
            consent_expires_in_days,
            consent_warning,
            last_sync_at: r.last_sync_at.clone(),
            last_successful_update: r.last_successful_update.clone(),
            transactions_update_status: r.transactions_update_status.clone(),
            transactions_cursor_set: r.transactions_cursor.is_some(),
            consecutive_errors: r.consecutive_errors,
            last_error_code: r.last_error_code.clone(),
            last_error_message: r.last_error_message.clone(),
            linked_account_count: linked_ids.len(),
            accounts,
            last_sync_summary,
        })
    }

    pub(super) async fn failed_sync_summary(
        &self,
        item_id: &str,
        err: &PlaidError,
    ) -> PlaidSyncSummary {
        let (status, last_code, last_msg, env_str) = match self.load_item(item_id).await {
            Ok(item) => (
                item.transactions_update_status
                    .unwrap_or_else(|| "NOT_READY".into()),
                item.last_error_code,
                item.last_error_message,
                Some(item.environment),
            ),
            Err(_) => ("NOT_READY".to_string(), None, None, None),
        };
        let error_code = last_code.or_else(|| err.api_error_code().map(str::to_string));
        let raw_message = last_msg
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| err.to_string());
        let mut secret_values: Vec<String> = Vec::new();
        if let Some(env) = env_str
            .as_deref()
            .and_then(|s| PlaidEnvironment::parse(s).ok())
        {
            if let Ok(Some(token)) = self.secrets.get_secret(&access_token_key(env, item_id)) {
                secret_values.push(token);
            }
            if let Ok(Some(secret)) = self.secrets.get_secret(&client_secret_key(env)) {
                secret_values.push(secret);
            }
        }
        let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
        let error_message = sanitize_display_message(&raw_message, &refs);
        PlaidSyncSummary {
            item_id: item_id.to_string(),
            transactions_update_status: status,
            error_code,
            error_message: Some(error_message),
            ..Default::default()
        }
    }
}
