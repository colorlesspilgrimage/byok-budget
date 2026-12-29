use super::*;

impl PlaidService {
    // -----------------------------------------------------------------------
    // Account discovery & mapping
    // -----------------------------------------------------------------------

    async fn resolve_item_budget_id(
        &self,
        item_id: &str,
        override_budget: Option<&str>,
    ) -> Result<String, PlaidError> {
        if let Some(b) = override_budget {
            return Ok(b.to_string());
        }
        let linked: Option<String> =
            sqlx::query_scalar("SELECT budget_id FROM accounts WHERE plaid_item_id = ?1 LIMIT 1")
                .bind(item_id)
                .fetch_optional(self.pool())
                .await?;
        if let Some(b) = linked {
            return Ok(b);
        }
        let budget = crate::db::budgets::ensure_default_budget(self.pool())
            .await
            .map_err(|e| PlaidError::InvalidInput(e.to_string()))?;
        Ok(budget.id)
    }

    pub async fn list_account_mapping(
        &self,
        item_id: &str,
        budget_id: Option<&str>,
    ) -> Result<Vec<PlaidAccountMappingRow>, PlaidError> {
        // Best-effort live refresh of Plaid account metadata; fall back to SQLite cache on failure.
        if let Ok(it) = self.load_item(item_id).await {
            if let Ok(tok) = self.access_token_for(&it.environment, item_id) {
                if let Ok(api) = self.client_for_env_str(&it.environment) {
                    if let Ok(resp) = api.get_accounts(&tok).await {
                        self.upsert_plaid_accounts(item_id, &resp.accounts).await?;
                    }
                }
            }
        }
        self.account_mapping_rows_from_db(item_id, budget_id).await
    }

    pub async fn account_mapping_rows_from_db(
        &self,
        item_id: &str,
        budget_id: Option<&str>,
    ) -> Result<Vec<PlaidAccountMappingRow>, PlaidError> {
        let budget_id = self.resolve_item_budget_id(item_id, budget_id).await?;
        let local_rows = sqlx::query(
            "SELECT a.id, a.type, a.name, a.mask, a.include_in_budget, a.plaid_account_id, a.plaid_item_id, \
             COALESCE((SELECT SUM(t.amount_minor) FROM transactions t WHERE t.account_id = a.id AND t.source_deleted_at IS NULL AND t.pending = 0), 0) AS balance_minor \
             FROM accounts a WHERE a.budget_id = ?1 AND a.is_closed = 0 ORDER BY a.sort_order ASC, a.name ASC",
        )
        .bind(&budget_id)
        .fetch_all(self.pool())
        .await?;
        let plaid_rows = sqlx::query(
            "SELECT plaid_account_id, name, official_name, mask, type, subtype, current_balance_minor, available_balance_minor, iso_currency_code, linked_local_account_id, tracking_mode \
             FROM plaid_accounts WHERE item_id = ?1 ORDER BY mask ASC, plaid_account_id ASC",
        )
        .bind(item_id)
        .fetch_all(self.pool())
        .await?;

        let mut out = Vec::new();
        for pr in plaid_rows {
            let paid: String = pr.try_get("plaid_account_id")?;
            let mask: Option<String> = pr.try_get("mask")?;
            let ptype: String = pr
                .try_get::<Option<String>, _>("type")?
                .unwrap_or_else(|| "depository".into());
            let subtype: Option<String> = pr.try_get("subtype")?;
            let tracking_mode: String = pr.try_get("tracking_mode")?;
            let mut linked_local: Option<String> = pr.try_get("linked_local_account_id")?;

            // Resolve existing local account for this Plaid account if linked either way.
            let existing_local = local_rows.iter().find(|lr| {
                lr.try_get::<Option<String>, _>("plaid_account_id")
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(paid.as_str())
            });
            if linked_local.is_none() {
                linked_local = existing_local.and_then(|r| r.try_get::<String, _>("id").ok());
            }
            let local_balance: Option<i64> = linked_local.as_ref().and_then(|lid| {
                local_rows
                    .iter()
                    .find(|lr| lr.try_get::<String, _>("id").ok().as_deref() == Some(lid.as_str()))
                    .and_then(|r| r.try_get::<i64, _>("balance_minor").ok())
            });

            // Duplicate warning: a different Plaid-linked local account matches this mask+type.
            let duplicate_warning = mask.as_deref().filter(|m| m.len() >= 2).is_some_and(|m| {
                local_rows.iter().any(|lr| {
                    let lr_mask = lr.try_get::<Option<String>, _>("mask").ok().flatten();
                    let lr_pa: Option<String> = lr.try_get("plaid_account_id").ok().flatten();
                    lr_mask.as_deref() == Some(m) && lr_pa.as_deref().is_some_and(|p| p != paid)
                })
            });

            let suggested_action;
            let suggested_local;
            if let Some(lid) = &linked_local {
                suggested_action = "link_existing".to_string();
                suggested_local = Some(lid.clone());
            } else if let Some(mask_m) = mask.as_deref().filter(|m| m.len() >= 2) {
                // Unlinked local account with matching mask and compatible type.
                let found = local_rows.iter().find(|lr| {
                    let lr_pa: Option<String> = lr.try_get("plaid_account_id").ok().flatten();
                    let lr_mask = lr.try_get::<Option<String>, _>("mask").ok().flatten();
                    let lr_type = lr.try_get::<String, _>("type").unwrap_or_default();
                    lr_pa.is_none()
                        && lr_mask.as_deref() == Some(mask_m)
                        && plaid_type_compatible(&ptype, &lr_type)
                });
                if let Some(lr) = found {
                    suggested_action = "link_existing".to_string();
                    suggested_local = lr.try_get::<String, _>("id").ok();
                } else {
                    suggested_action = "create_new".to_string();
                    suggested_local = None;
                }
            } else {
                suggested_action = "create_new".to_string();
                suggested_local = None;
            }

            let suggested_account_type = suggested_local
                .as_ref()
                .and_then(|lid| {
                    local_rows
                        .iter()
                        .find(|lr| {
                            lr.try_get::<String, _>("id").ok().as_deref() == Some(lid.as_str())
                        })
                        .and_then(|r| r.try_get::<String, _>("type").ok())
                })
                .unwrap_or_else(|| map_plaid_account_type(&ptype, subtype.as_deref()));

            let suggested_tracking_mode = if tracking_mode == "ignored" {
                if ptype == "loan" {
                    "off_budget".into()
                } else {
                    "budget".into()
                }
            } else {
                tracking_mode.clone()
            };

            out.push(PlaidAccountMappingRow {
                plaid_account_id: paid,
                name: pr.try_get("name")?,
                official_name: pr.try_get("official_name")?,
                mask,
                plaid_type: ptype,
                subtype,
                current_balance_minor: pr.try_get("current_balance_minor")?,
                available_balance_minor: pr.try_get("available_balance_minor")?,
                iso_currency_code: pr.try_get("iso_currency_code")?,
                tracking_mode,
                linked_local_account_id: linked_local,
                local_balance_minor: local_balance,
                suggested_action,
                suggested_local_account_id: suggested_local,
                suggested_account_type,
                suggested_tracking_mode,
                duplicate_warning,
            });
        }
        Ok(out)
    }

    pub async fn confirm_account_mapping(
        &self,
        item_id: &str,
        decisions: Vec<PlaidMappingDecision>,
        budget_id: Option<&str>,
    ) -> Result<PlaidSyncSummary, PlaidError> {
        let budget_id = self.resolve_item_budget_id(item_id, budget_id).await?;
        let mut affected_budgets = BTreeSet::new();
        affected_budgets.insert(budget_id.clone());

        let mut tx = self.pool().begin().await?;
        let mut rec = Recorder::new();
        for d in &decisions {
            let pr = sqlx::query(
                "SELECT plaid_account_id, name, type, subtype, current_balance_minor, tracking_mode FROM plaid_accounts WHERE plaid_account_id = ?1 AND item_id = ?2",
            )
            .bind(&d.plaid_account_id)
            .bind(item_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| PlaidError::InvalidInput(format!("unknown Plaid account {}", d.plaid_account_id)))?;
            let ptype: String = pr
                .try_get::<Option<String>, _>("type")?
                .unwrap_or_else(|| "depository".into());
            let subtype: Option<String> = pr.try_get("subtype")?;
            let plaid_balance: Option<i64> = pr.try_get("current_balance_minor")?;
            let now = now_iso();

            match d.action.as_str() {
                "link_existing" => {
                    let lid = d
                        .local_account_id
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            PlaidError::InvalidInput(format!(
                                "local_account_id required to link {}",
                                d.plaid_account_id
                            ))
                        })?;
                    let local = local_account_in_budget_tx(&mut tx, &lid, &budget_id)
                        .await?
                        .ok_or_else(|| {
                            PlaidError::NotFound(format!("local account {lid} in budget"))
                        })?;
                    if let Some(existing_pa) = &local.plaid_account_id {
                        if existing_pa != &d.plaid_account_id {
                            return Err(PlaidError::InvalidInput(format!(
                                "local account {lid} is already linked to another Plaid account"
                            )));
                        }
                    }
                    if !plaid_type_compatible(&ptype, &local.account_type) {
                        return Err(PlaidError::InvalidInput(format!(
                            "Plaid account type '{ptype}' is not compatible with local account type '{}'",
                            local.account_type
                        )));
                    }
                    // Ensure no other local account already points at this plaid_account_id.
                    let conflict: Option<String> = sqlx::query_scalar(
                        "SELECT id FROM accounts WHERE plaid_account_id = ?1 AND id != ?2 LIMIT 1",
                    )
                    .bind(&d.plaid_account_id)
                    .bind(&lid)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if conflict.is_some() {
                        return Err(PlaidError::InvalidInput(
                            "Plaid account is already linked to a different local account".into(),
                        ));
                    }
                    let include_in_budget = match d.tracking_mode.as_deref() {
                        Some("off_budget") => 0i64,
                        Some("budget") => 1i64,
                        _ => local.include_in_budget,
                    };
                    let new_tracking = if include_in_budget == 1 {
                        "budget"
                    } else {
                        "off_budget"
                    };
                    let account_pk = serde_json::json!({ "id": lid });
                    let plaid_pk = serde_json::json!({ "plaid_account_id": d.plaid_account_id });
                    let before_account =
                        fetch_row_by_pk(&mut tx, TableName::Accounts, &account_pk).await?;
                    let before_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    sqlx::query(
                        "UPDATE accounts SET plaid_account_id = ?2, plaid_item_id = ?3, include_in_budget = ?4, \
                         plaid_balance_current_minor = ?5, plaid_balance_updated_at = ?6, updated_at = ?6 WHERE id = ?1",
                    )
                    .bind(&lid)
                    .bind(&d.plaid_account_id)
                    .bind(item_id)
                    .bind(include_in_budget)
                    .bind(plaid_balance)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    set_plaid_account_link_tx(
                        &mut tx,
                        &d.plaid_account_id,
                        Some(lid.as_str()),
                        new_tracking,
                        &now,
                    )
                    .await?;
                    let after_account =
                        fetch_row_by_pk(&mut tx, TableName::Accounts, &account_pk).await?;
                    if let (Some(before), Some(after)) = (before_account, after_account) {
                        if before != after {
                            rec.record_update(TableName::Accounts, before, after);
                        }
                    }
                    let after_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    if let (Some(before), Some(after)) = (before_plaid, after_plaid) {
                        if before != after {
                            rec.record_update(TableName::PlaidAccounts, before, after);
                        }
                    }
                    affected_budgets.insert(local.budget_id);
                }
                "create_new" => {
                    let account_type = d
                        .account_type
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| map_plaid_account_type(&ptype, subtype.as_deref()));
                    if !valid_account_type(&account_type) {
                        return Err(PlaidError::InvalidInput(format!(
                            "invalid account type {account_type}"
                        )));
                    }
                    if !plaid_type_compatible(&ptype, &account_type) {
                        return Err(PlaidError::InvalidInput(format!(
                            "account type {account_type} incompatible with Plaid type {ptype}"
                        )));
                    }
                    let include_in_budget = match d.tracking_mode.as_deref() {
                        Some("off_budget") => false,
                        _ => account_type != "loan",
                    };
                    let name = pr_name_or_label(&pr, &d.plaid_account_id);
                    let pa_mask: Option<String> = sqlx::query_scalar(
                        "SELECT mask FROM plaid_accounts WHERE plaid_account_id = ?1",
                    )
                    .bind(&d.plaid_account_id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .flatten();
                    let input = new_bank_account_input(
                        &budget_id,
                        &account_type,
                        name,
                        pa_mask,
                        include_in_budget,
                    );
                    let acct = create_account_tx(&mut tx, &input, &mut rec).await?;
                    let account_pk = serde_json::json!({ "id": acct.id });
                    let plaid_pk = serde_json::json!({ "plaid_account_id": d.plaid_account_id });
                    let before_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    sqlx::query(
                        "UPDATE accounts SET plaid_account_id = ?2, plaid_item_id = ?3, plaid_balance_current_minor = ?4, plaid_balance_updated_at = ?5, updated_at = ?5 WHERE id = ?1",
                    )
                    .bind(&acct.id)
                    .bind(&d.plaid_account_id)
                    .bind(item_id)
                    .bind(plaid_balance)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    let new_mode = if include_in_budget {
                        "budget"
                    } else {
                        "off_budget"
                    };
                    set_plaid_account_link_tx(
                        &mut tx,
                        &d.plaid_account_id,
                        Some(acct.id.as_str()),
                        new_mode,
                        &now,
                    )
                    .await?;
                    // create_account_tx recorded the pre-link row snapshot; rewrite it to the final
                    // post-link row so immediate undo sees the row it expects to delete.
                    let final_account =
                        fetch_row_by_pk(&mut tx, TableName::Accounts, &account_pk).await?;
                    if let Some(final_row) = final_account {
                        for op in &mut rec.ops {
                            if let InverseOp::CreateRows {
                                table: TableName::Accounts,
                                rows,
                            } = op
                            {
                                if let Some(r) = rows.iter_mut().find(|r| {
                                    r.get("id").and_then(|v| v.as_str()) == Some(acct.id.as_str())
                                }) {
                                    *r = final_row.clone();
                                }
                            }
                        }
                    }
                    let after_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    if let (Some(before), Some(after)) = (before_plaid, after_plaid) {
                        if before != after {
                            rec.record_update(TableName::PlaidAccounts, before, after);
                        }
                    }
                }
                "ignore" => {
                    // Unlink any local account currently linked to this Plaid account. Snapshot
                    // each affected row individually so undo can restore it exactly.
                    let linked_account_ids: Vec<String> =
                        sqlx::query_scalar("SELECT id FROM accounts WHERE plaid_account_id = ?1")
                            .bind(&d.plaid_account_id)
                            .fetch_all(&mut *tx)
                            .await?;
                    let mut before_accounts = Vec::with_capacity(linked_account_ids.len());
                    for id in &linked_account_ids {
                        let pk = serde_json::json!({ "id": id });
                        before_accounts.push((
                            id.clone(),
                            fetch_row_by_pk(&mut tx, TableName::Accounts, &pk).await?,
                        ));
                    }
                    let plaid_pk = serde_json::json!({ "plaid_account_id": d.plaid_account_id });
                    let before_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    sqlx::query(
                        "UPDATE accounts SET plaid_account_id = NULL, plaid_item_id = NULL, updated_at = ?2 WHERE plaid_account_id = ?1",
                    )
                    .bind(&d.plaid_account_id)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    set_plaid_account_link_tx(&mut tx, &d.plaid_account_id, None, "ignored", &now)
                        .await?;
                    for (id, before) in before_accounts {
                        let pk = serde_json::json!({ "id": id });
                        let after = fetch_row_by_pk(&mut tx, TableName::Accounts, &pk).await?;
                        if let (Some(before), Some(after)) = (before, after) {
                            if before != after {
                                rec.record_update(TableName::Accounts, before, after);
                            }
                        }
                    }
                    let after_plaid =
                        fetch_row_by_pk(&mut tx, TableName::PlaidAccounts, &plaid_pk).await?;
                    if let (Some(before), Some(after)) = (before_plaid, after_plaid) {
                        if before != after {
                            rec.record_update(TableName::PlaidAccounts, before, after);
                        }
                    }
                }
                other => {
                    return Err(PlaidError::InvalidInput(format!(
                        "unknown mapping action '{other}'"
                    )));
                }
            }
        }

        finish_budget_mutation_tx(
            &mut tx,
            &budget_id,
            "Update bank account mappings",
            "plaid_sync",
            rec,
        )
        .await?;
        tx.commit().await?;

        // Kick initial sync; failures are recorded on the item and reported via the summary.
        match self.sync_item(item_id).await {
            Ok(summary) => Ok(summary),
            Err(err) => {
                let summary = self.failed_sync_summary(item_id, &err).await;
                tracing::warn!(
                    item_id = %item_id,
                    error_code = ?summary.error_code,
                    error_message = ?summary.error_message,
                    "Plaid initial sync after account mapping failed"
                );
                Ok(summary)
            }
        }
    }
}
