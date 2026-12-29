use super::*;

impl PlaidService {
    pub async fn get_plaid_recurring_preview(
        &self,
        item_id: &str,
    ) -> Result<PlaidRecurringPreview, PlaidError> {
        let use_recurring: i64 =
            sqlx::query_scalar("SELECT use_plaid_recurring FROM plaid_settings WHERE id = 1")
                .fetch_one(self.pool())
                .await?;
        if use_recurring != 1 {
            return Err(PlaidError::InvalidInput(
                "Enable 'Plaid recurring enrichment' in Plaid settings first (may incur per-item fees)."
                    .into(),
            ));
        }
        let item = self.load_item(item_id).await?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        let api = self.client_for_env_str(&item.environment)?;
        let resp = api.recurring_get(&access_token).await?;
        let mut streams = Vec::new();
        for s in resp
            .outflows
            .into_iter()
            .map(|s| (s, "outflow"))
            .chain(resp.inflows.into_iter().map(|s| (s, "inflow")))
        {
            let (stream, kind) = s;
            let raw_minor = stream
                .average_amount
                .as_ref()
                .and_then(|m| m.amount.as_ref())
                .and_then(|n| balance_number_to_minor(n, false));
            let avg_minor = raw_minor.map(|v| if kind == "outflow" { v.abs() } else { -v.abs() });
            streams.push(PlaidRecurringStreamView {
                name: stream
                    .merchant_name
                    .or(stream.description)
                    .unwrap_or_else(|| "Unknown".into()),
                kind: kind.to_string(),
                frequency: stream.frequency,
                average_amount_minor: avg_minor,
                last_date: stream.last_date,
                next_date: stream.next_date,
                is_active: stream.is_active,
            });
        }
        Ok(PlaidRecurringPreview {
            item_id: item_id.to_string(),
            note: "Plaid recurring enrichment preview is read-only and never auto-creates local transactions."
                .into(),
            streams,
        })
    }
}
