use super::*;

impl PlaidService {
    pub async fn list_pfc_mappings(
        &self,
        budget_id: &str,
    ) -> Result<PlaidPfcMappingsOverview, PlaidError> {
        let mappings_rows = sqlx::query(
            "SELECT m.pfc_primary, m.pfc_detailed, c.id AS category_id, c.name AS category_name, m.source, m.updated_at \
             FROM plaid_category_mappings m LEFT JOIN categories c ON c.id = m.category_id AND c.budget_id = ?1 \
             ORDER BY m.pfc_primary ASC, m.pfc_detailed ASC",
        )
        .bind(budget_id)
        .fetch_all(self.pool())
        .await?;
        let mut mappings = Vec::new();
        for r in mappings_rows {
            mappings.push(PfcMappingView {
                pfc_primary: r.try_get("pfc_primary")?,
                pfc_detailed: r.try_get("pfc_detailed")?,
                category_id: r.try_get("category_id")?,
                category_name: r.try_get("category_name")?,
                source: r.try_get("source")?,
                updated_at: r.try_get("updated_at")?,
            });
        }

        let seen_rows = sqlx::query(
            "SELECT t.plaid_pfc_primary AS p, COALESCE(t.plaid_pfc_detailed, '') AS d, COUNT(*) AS cnt, \
             (SELECT m.category_id FROM plaid_category_mappings m WHERE m.pfc_primary = t.plaid_pfc_primary AND m.pfc_detailed = COALESCE(t.plaid_pfc_detailed, '') \
               AND EXISTS (SELECT 1 FROM categories cc WHERE cc.id = m.category_id AND cc.budget_id = ?1) LIMIT 1) AS mapped_cat \
             FROM transactions t WHERE t.budget_id = ?1 AND t.plaid_pfc_primary IS NOT NULL AND t.source_deleted_at IS NULL \
             GROUP BY p, d ORDER BY cnt DESC LIMIT 60",
        )
        .bind(budget_id)
        .fetch_all(self.pool())
        .await?;
        let mut seen_pairs = Vec::new();
        for r in seen_rows {
            seen_pairs.push(PfcSeenPairView {
                pfc_primary: r.try_get("p")?,
                pfc_detailed: r.try_get("d")?,
                transaction_count: r.try_get("cnt")?,
                mapped_category_id: r.try_get("mapped_cat")?,
            });
        }
        Ok(PlaidPfcMappingsOverview {
            mappings,
            seen_pairs,
        })
    }

    pub async fn set_pfc_mapping(
        &self,
        pfc_primary: &str,
        pfc_detailed: Option<&str>,
        category_id: &str,
    ) -> Result<(), PlaidError> {
        if pfc_primary.trim().is_empty() || pfc_primary.chars().count() > 100 {
            return Err(PlaidError::InvalidInput("invalid PFC primary".into()));
        }
        let cat_exists: Option<(String,)> =
            sqlx::query_as("SELECT id FROM categories WHERE id = ?1")
                .bind(category_id)
                .fetch_optional(self.pool())
                .await?;
        if cat_exists.is_none() {
            return Err(PlaidError::InvalidInput(
                "category_id does not exist".into(),
            ));
        }
        sqlx::query(
            "INSERT INTO plaid_category_mappings (pfc_primary, pfc_detailed, category_id, source, updated_at) \
             VALUES (?1, ?2, ?3, 'user', ?4) \
             ON CONFLICT(pfc_primary, pfc_detailed) DO UPDATE SET category_id = excluded.category_id, source = 'user', updated_at = excluded.updated_at",
        )
        .bind(pfc_primary.trim())
        .bind(pfc_detailed.unwrap_or(""))
        .bind(category_id)
        .bind(now_iso())
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn delete_pfc_mapping(
        &self,
        pfc_primary: &str,
        pfc_detailed: Option<&str>,
    ) -> Result<(), PlaidError> {
        sqlx::query(
            "DELETE FROM plaid_category_mappings WHERE pfc_primary = ?1 AND pfc_detailed = ?2",
        )
        .bind(pfc_primary)
        .bind(pfc_detailed.unwrap_or(""))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn learn_from_categorization(
        &self,
        transaction_id: &str,
    ) -> Result<bool, PlaidError> {
        let mut tx = self.pool().begin().await?;
        let learned = learn_pfc_from_transaction_tx(&mut tx, transaction_id).await?;
        tx.commit().await?;
        Ok(learned)
    }
}

pub async fn learn_pfc_from_transaction_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    transaction_id: &str,
) -> Result<bool, PlaidError> {
    let enabled: i64 =
        sqlx::query_scalar("SELECT learn_pfc_mappings FROM plaid_settings WHERE id = 1")
            .fetch_one(&mut **tx)
            .await?;
    if enabled != 1 {
        return Ok(false);
    }
    let row = sqlx::query(
        "SELECT source, category_id, plaid_pfc_primary, COALESCE(plaid_pfc_detailed, '') AS pfc_d \
         FROM transactions WHERE id = ?1 AND source = 'plaid' AND category_id IS NOT NULL AND plaid_pfc_primary IS NOT NULL",
    )
    .bind(transaction_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(r) = row else { return Ok(false) };
    let category_id: String = r.try_get("category_id")?;
    let pfc_primary: String = r.try_get("plaid_pfc_primary")?;
    let pfc_detailed: String = r.try_get("pfc_d")?;
    // Never learn CC payment categories into generic mappings.
    let is_ccp: i64 =
        sqlx::query_scalar("SELECT is_credit_card_payment FROM categories WHERE id = ?1")
            .bind(&category_id)
            .fetch_one(&mut **tx)
            .await?;
    if is_ccp == 1 {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO plaid_category_mappings (pfc_primary, pfc_detailed, category_id, source, updated_at) \
         VALUES (?1, ?2, ?3, 'user', ?4) \
         ON CONFLICT(pfc_primary, pfc_detailed) DO UPDATE SET category_id = excluded.category_id, source = 'user', updated_at = excluded.updated_at",
    )
    .bind(pfc_primary)
    .bind(pfc_detailed)
    .bind(category_id)
    .bind(now_iso())
    .execute(&mut **tx)
    .await?;
    Ok(true)
}
