use super::*;

impl PlaidService {
    async fn link_user(&self) -> Result<LinkUser, PlaidError> {
        Ok(LinkUser {
            client_user_id: self.stable_client_user_id().await?,
        })
    }

    fn hosted_link_options() -> HostedLinkOptions {
        HostedLinkOptions {
            url_lifetime_seconds: 1800,
            completion_redirect_uri: "byokbudget://plaid-linked".to_string(),
        }
    }

    async fn stable_client_user_id(&self) -> Result<String, PlaidError> {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM app_settings WHERE key = 'plaid_client_user_id'",
        )
        .fetch_optional(self.pool())
        .await?;
        if let Some(raw) = existing {
            if let Ok(v) = serde_json::from_str::<String>(&raw) {
                if !v.trim().is_empty() {
                    return Ok(v);
                }
            }
        }
        let id = crate::ledger::new_id();
        sqlx::query(
            "INSERT INTO app_settings (key, value_json) VALUES ('plaid_client_user_id', ?1)",
        )
        .bind(serde_json::to_string(&id).unwrap_or_default())
        .execute(self.pool())
        .await?;
        Ok(id)
    }

    // -----------------------------------------------------------------------
    // Hosted Link (new + update mode)
    // -----------------------------------------------------------------------

    pub async fn start_link(&self) -> Result<PlaidStartLinkResult, PlaidError> {
        let cfg = self.get_config().await?;
        if !cfg.configured {
            return Err(PlaidError::NotConfigured(cfg.environment));
        }
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        let api = self.runtime.factory.client_for(env)?;
        let req = LinkTokenCreateRequest {
            client_name: cfg.client_name,
            user: self.link_user().await?,
            language: "en".to_string(),
            country_codes: cfg.country_codes,
            products: Some(vec!["transactions".to_string()]),
            transactions: Some(LinkTransactionsOptions {
                days_requested: cfg.days_requested,
            }),
            hosted_link: Self::hosted_link_options(),
            access_token: None,
        };
        let resp = api.create_link_token(&req).await?;
        self.persist_and_open_session("new", env, None, resp).await
    }

    pub async fn start_update_mode(
        &self,
        item_id: &str,
    ) -> Result<PlaidStartLinkResult, PlaidError> {
        let item = self.load_item(item_id).await?;
        if item.status == "removed" {
            return Err(PlaidError::InvalidInput(
                "item has been disconnected".into(),
            ));
        }
        let env = PlaidEnvironment::parse(&item.environment)?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        let cfg = self.get_config().await?;
        let api = self.runtime.factory.client_for(env)?;
        let req = LinkTokenCreateRequest {
            client_name: cfg.client_name,
            user: self.link_user().await?,
            language: "en".to_string(),
            country_codes: vec!["US".to_string(), "CA".to_string()],
            products: None, // Update Mode: omit products per Plaid rules
            transactions: None,
            hosted_link: Self::hosted_link_options(),
            access_token: Some(access_token.clone()),
        };
        let resp = api.create_link_token(&req).await?;
        self.persist_and_open_session("update", env, Some(item_id.to_string()), resp)
            .await
    }

    async fn persist_and_open_session(
        &self,
        kind: &str,
        env: PlaidEnvironment,
        item_id: Option<String>,
        resp: LinkTokenCreateResponse,
    ) -> Result<PlaidStartLinkResult, PlaidError> {
        let hosted_url = resp
            .hosted_link_url
            .filter(|u| u.starts_with("https://"))
            .ok_or_else(|| {
                PlaidError::InvalidInput("Plaid did not return a hosted_link_url".into())
            })?;
        let expires_dt: DateTime<Utc> = resp
            .expiration
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|| Utc::now() + ChronoDuration::seconds(1800));
        let expires_at = expires_dt.to_rfc3339_opts(SecondsFormat::Secs, true);
        let session_id = new_id();
        let now = now_iso();
        sqlx::query(
            "INSERT INTO plaid_link_sessions \
             (id, link_token, kind, environment, item_id, item_ids_json, hosted_link_url, status, expires_at, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, '[]', ?6, 'waiting', ?7, ?8, ?8)",
        )
        .bind(&session_id)
        .bind(&resp.link_token)
        .bind(kind)
        .bind(env.as_str())
        .bind(&item_id)
        .bind(&hosted_url)
        .bind(&expires_at)
        .bind(&now)
        .execute(self.pool())
        .await?;

        if let Err(e) = self
            .runtime
            .opener
            .open(&hosted_url)
            .map_err(PlaidError::BrowserOpen)
        {
            sqlx::query("UPDATE plaid_link_sessions SET status_message = ?2, updated_at = ?3 WHERE id = ?1")
                .bind(&session_id)
                .bind(format!("Browser could not be opened automatically ({e}). Use Open link again or Copy link."))
                .bind(&now)
                .execute(self.pool())
                .await?;
        }

        Ok(PlaidStartLinkResult {
            session_id,
            expires_at,
            hosted_link_url: hosted_url,
        })
    }

    pub async fn get_link_session(
        &self,
        session_id: &str,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let row = self.load_session_row(session_id).await?;
        self.session_status_view(&row).await
    }

    pub async fn cancel_link_session(
        &self,
        session_id: &str,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let row = self.load_session_row(session_id).await?;
        if row.status == "waiting" {
            let now = now_iso();
            sqlx::query(
                "UPDATE plaid_link_sessions SET status = 'cancelled', finished_at = ?2, updated_at = ?2 WHERE id = ?1",
            )
            .bind(session_id)
            .bind(&now)
            .execute(self.pool())
            .await?;
        }
        if let Ok(mut map) = self.runtime.link_cancels.lock() {
            if let Some(tok) = map.remove(session_id) {
                tok.cancel();
            }
        }
        let updated = self.load_session_row(session_id).await?;
        self.session_status_view(&updated).await
    }

    pub async fn poll_link_session_once(
        &self,
        session_id: &str,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let row = self.load_session_row(session_id).await?;
        if row.status != "waiting" {
            return self.session_status_view(&row).await;
        }

        let api = self.client_for_env_str(&row.environment)?;
        let resp = match api.get_link_token(&row.link_token).await {
            Ok(r) => r,
            Err(e) => {
                if matches!(
                    e.api_error_code(),
                    Some("INVALID_LINK_TOKEN") | Some("LINK_SESSION_EXPIRED")
                ) {
                    sqlx::query("UPDATE plaid_link_sessions SET status = 'expired', status_message = ?2, updated_at = ?3 WHERE id = ?1")
                        .bind(session_id)
                        .bind(sanitize_display_message(&e.to_string(), &[]))
                        .bind(now_iso())
                        .execute(self.pool())
                        .await?;
                    let updated = self.load_session_row(session_id).await?;
                    return self.session_status_view(&updated).await;
                }
                sqlx::query("UPDATE plaid_link_sessions SET status_message = ?2, updated_at = ?3 WHERE id = ?1")
                    .bind(session_id)
                    .bind(sanitize_display_message(&e.to_string(), &[]))
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                return Err(e);
            }
        };

        let now = Utc::now();
        let expired = DateTime::parse_from_rfc3339(&row.expires_at)
            .map(|d| now > d.with_timezone(&Utc))
            .unwrap_or(false);

        // Prefer the most recently finished session, else first session.
        let selected = row_status_finished(&resp).or_else(|| resp.link_sessions.last());

        match row.kind.as_str() {
            "update" => {
                if let Some(sess) = selected {
                    let explicit_exit = matches!(
                        sess.status.as_deref(),
                        Some("exited") | Some("cancelled") | Some("error")
                    );
                    if sess.finished_at.is_some() || explicit_exit {
                        if let Some(item_id) = &row.item_id {
                            if explicit_exit {
                                let reason = sess.exit_reason().unwrap_or_else(|| {
                                    "Update Mode session ended before completion".into()
                                });
                                let clean = sanitize_display_message(&reason, &[]);
                                sqlx::query(
                                    "UPDATE plaid_link_sessions SET status = 'exited', status_message = ?2, finished_at = ?3, updated_at = ?4 WHERE id = ?1",
                                )
                                .bind(session_id)
                                .bind(&clean)
                                .bind(now.to_rfc3339_opts(SecondsFormat::Secs, true))
                                .bind(now_iso())
                                .execute(self.pool())
                                .await?;
                                // Item remains needs_reauth and stores sanitized message for banner.
                                sqlx::query(
                                    "UPDATE plaid_items SET last_error_message = ?2, updated_at = ?3 WHERE item_id = ?1",
                                )
                                .bind(&clean)
                                .bind(now_iso())
                                .execute(self.pool())
                                .await?;
                            } else {
                                let fin = sess.finished_at.clone().unwrap_or_else(|| {
                                    now.to_rfc3339_opts(SecondsFormat::Secs, true)
                                });
                                sqlx::query(
                                    "UPDATE plaid_items SET status = 'active', last_error_code = NULL, last_error_message = NULL, consecutive_errors = 0, updated_at = ?2 WHERE item_id = ?1",
                                )
                                .bind(item_id)
                                .bind(now)
                                .execute(self.pool())
                                .await?;
                                sqlx::query(
                                    "UPDATE plaid_link_sessions SET status = 'completed', finished_at = ?2, updated_at = ?3 WHERE id = ?1",
                                )
                                .bind(session_id)
                                .bind(&fin)
                                .bind(now_iso())
                                .execute(self.pool())
                                .await?;
                                // Refresh metadata and run cursor sync from existing cursor (best effort;
                                // failures leave truthful item status and never roll back link session).
                                self.refresh_item_metadata_best_effort(item_id).await;
                                let _ = self.sync_item(item_id).await;
                            }
                        }
                    } else if expired {
                        sqlx::query(
                            "UPDATE plaid_link_sessions SET status = 'expired', updated_at = ?2 WHERE id = ?1",
                        )
                        .bind(session_id)
                        .bind(now_iso())
                        .execute(self.pool())
                        .await?;
                    }
                } else if expired {
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'expired', updated_at = ?2 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                }
            }
            _ => {
                let mut public_tokens: Vec<String> = Vec::new();
                let mut finished_at_str: Option<String> = None;
                for sess in resp
                    .link_sessions
                    .iter()
                    .filter(|s| s.finished_at.is_some())
                {
                    finished_at_str = sess.finished_at.clone().or(finished_at_str);
                    for pt in sess.public_tokens() {
                        if !public_tokens.contains(&pt) {
                            public_tokens.push(pt);
                        }
                    }
                }
                if public_tokens.is_empty() {
                    if let Some(pt) = resp
                        .public_token
                        .as_ref()
                        .filter(|s| !s.trim().is_empty())
                        .cloned()
                    {
                        if selected.and_then(|s| s.finished_at.as_ref()).is_some()
                            || resp.link_sessions.is_empty()
                        {
                            public_tokens.push(pt);
                        }
                    }
                }

                if !public_tokens.is_empty() {
                    let mut item_ids: Vec<String> = Vec::new();
                    for pt in &public_tokens {
                        let exch = api.exchange_public_token(pt).await?;
                        let access_token = exch.access_token.clone();
                        let item_id = exch.item_id.clone();
                        let secret_key =
                            access_token_key(PlaidEnvironment::parse(&row.environment)?, &item_id);
                        self.secrets.set_secret(&secret_key, &access_token)?;
                        self.register_item(&row.environment, &item_id, &access_token)
                            .await?;
                        if !item_ids.contains(&item_id) {
                            item_ids.push(item_id);
                        }
                    }
                    let fin = finished_at_str
                        .unwrap_or_else(|| now.to_rfc3339_opts(SecondsFormat::Secs, true));
                    let first_item = item_ids.first().cloned();
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'completed', item_id = ?2, item_ids_json = ?3, status_message = NULL, finished_at = ?4, updated_at = ?5 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(&first_item)
                    .bind(serde_json::to_string(&item_ids).unwrap_or_else(|_| "[]".into()))
                    .bind(&fin)
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                } else if selected.and_then(|s| s.finished_at.as_ref()).is_some() {
                    let reason = selected.and_then(|s| s.exit_reason()).unwrap_or_else(|| {
                        "Bank link session ended without adding an account".into()
                    });
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'exited', status_message = ?2, finished_at = ?3, updated_at = ?4 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(sanitize_display_message(&reason, &[]))
                    .bind(now.to_rfc3339_opts(SecondsFormat::Secs, true))
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                } else if expired {
                    sqlx::query(
                        "UPDATE plaid_link_sessions SET status = 'expired', updated_at = ?2 WHERE id = ?1",
                    )
                    .bind(session_id)
                    .bind(now_iso())
                    .execute(self.pool())
                    .await?;
                }
            }
        }

        let updated = self.load_session_row(session_id).await?;
        self.session_status_view(&updated).await
    }

    /// Background poller for a session (Tauri command path; tests call poll_link_session_once directly).
    pub fn spawn_session_poller(&self, session_id: String) {
        let svc = self.clone();
        tokio::spawn(async move {
            let cancel = CancellationToken::new();
            if let Ok(mut map) = svc.runtime.link_cancels.lock() {
                if let Some(old) = map.insert(session_id.clone(), cancel.clone()) {
                    old.cancel();
                }
            }
            let mut tick: u32 = 0;
            loop {
                let row = match svc.load_session_row(&session_id).await {
                    Ok(r) => r,
                    Err(_) => break,
                };
                if row.status != "waiting" {
                    break;
                }
                let expired = DateTime::parse_from_rfc3339(&row.expires_at)
                    .map(|d| Utc::now() > d.with_timezone(&Utc))
                    .unwrap_or(false);
                if expired {
                    break;
                }
                let delay_ms = if tick < 15 {
                    svc.runtime.poll_initial_delay_ms
                } else {
                    svc.runtime.poll_steady_delay_ms
                };
                tick += 1;
                if delay_ms > 0 {
                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_millis(delay_ms)) => {}
                        _ = cancel.cancelled() => break,
                    }
                }
                if cancel.is_cancelled() {
                    break;
                }
                match svc.poll_link_session_once(&session_id).await {
                    Ok(st) if st.status != "waiting" => break,
                    Ok(_) => {}
                    Err(_) => {} // transient: keep polling until expiry
                }
            }
            if let Ok(mut map) = svc.runtime.link_cancels.lock() {
                map.remove(&session_id);
            }
        });
    }

    pub(super) async fn register_item(
        &self,
        env_str: &str,
        item_id: &str,
        access_token: &str,
    ) -> Result<(), PlaidError> {
        let api = self.client_for_env_str(env_str)?;
        let mut institution_id: Option<String> = None;
        let mut institution_name: Option<String>;
        let mut consent_exp: Option<String> = None;
        let mut last_update: Option<String> = None;
        let mut status = "active".to_string();
        let mut err_code: Option<String> = None;
        let mut err_msg: Option<String> = None;

        if let Ok(item_resp) = api.get_item(access_token).await {
            let item = item_resp.item;
            institution_id = item.institution_id;
            consent_exp = item.consent_expiration_time;
            if let Some(st) = item.status {
                if let Some(tr) = st.transactions {
                    last_update = tr.last_successful_update;
                }
            }
            if let Some(ie) = item.error {
                err_code = ie.error_code.clone();
                err_msg = Some(sanitize_display_message(&ie.display(), &[access_token]));
                if ie.error_code.as_deref() == Some("ITEM_LOGIN_REQUIRED") {
                    status = "needs_reauth".to_string();
                }
            }
        }

        let accts = api.get_accounts(access_token).await?;
        if institution_id.is_none() {
            institution_id = accts.item.as_ref().and_then(|i| i.institution_id.clone());
        }
        institution_name = accts.item.as_ref().and_then(|i| i.institution_name.clone());
        if institution_name.is_none() {
            if let Some(ref iid) = institution_id {
                institution_name = Some(self.institution_name(api.as_ref(), iid).await);
            }
        }

        let now = now_iso();
        let existing_created: Option<String> =
            sqlx::query_scalar("SELECT created_at FROM plaid_items WHERE item_id = ?1")
                .bind(item_id)
                .fetch_optional(self.pool())
                .await?;

        sqlx::query(
            "INSERT INTO plaid_items (item_id, environment, institution_id, institution_name, status, consent_expiration_time, last_successful_update, last_error_code, last_error_message, consecutive_errors, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?10) \
             ON CONFLICT(item_id) DO UPDATE SET institution_id = COALESCE(excluded.institution_id, institution_id), \
             institution_name = COALESCE(excluded.institution_name, institution_name), consent_expiration_time = COALESCE(excluded.consent_expiration_time, consent_expiration_time), \
             status = excluded.status, last_error_code = excluded.last_error_code, last_error_message = excluded.last_error_message, updated_at = excluded.updated_at",
        )
        .bind(item_id)
        .bind(env_str)
        .bind(&institution_id)
        .bind(&institution_name)
        .bind(&status)
        .bind(&consent_exp)
        .bind(&last_update)
        .bind(&err_code)
        .bind(&err_msg)
        .bind(existing_created.unwrap_or_else(|| now.clone()))
        .execute(self.pool())
        .await?;

        self.upsert_plaid_accounts(item_id, &accts.accounts).await?;
        Ok(())
    }

    pub(crate) async fn institution_name(
        &self,
        api: &dyn PlaidApi,
        institution_id: &str,
    ) -> String {
        if let Ok(cache) = self.runtime.institution_name_cache.lock() {
            if let Some(n) = cache.get(institution_id) {
                return n.clone();
            }
        }
        let name = api
            .get_institution_name(institution_id)
            .await
            .unwrap_or_else(|_| format!("Institution {institution_id}"));
        if let Ok(mut cache) = self.runtime.institution_name_cache.lock() {
            cache.insert(institution_id.to_string(), name.clone());
        }
        name
    }

    pub(crate) async fn upsert_plaid_accounts(
        &self,
        item_id: &str,
        accounts: &[PlaidAccount],
    ) -> Result<(), PlaidError> {
        let now = now_iso();
        for a in accounts {
            let is_credit = a.account_type == "credit";
            let current_minor = a
                .balances
                .current
                .as_ref()
                .and_then(|n| balance_number_to_minor(n, is_credit));
            let available_minor = a
                .balances
                .available
                .as_ref()
                .and_then(|n| balance_number_to_minor(n, is_credit));
            let default_mode = if a.account_type == "loan" {
                "off_budget"
            } else {
                "budget"
            };
            sqlx::query(
                "INSERT INTO plaid_accounts (plaid_account_id, item_id, name, official_name, mask, type, subtype, current_balance_minor, available_balance_minor, iso_currency_code, tracking_mode, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
                 ON CONFLICT(plaid_account_id) DO UPDATE SET name = excluded.name, official_name = excluded.official_name, \
                 mask = COALESCE(excluded.mask, mask), type = excluded.type, subtype = COALESCE(excluded.subtype, subtype), \
                 current_balance_minor = excluded.current_balance_minor, available_balance_minor = excluded.available_balance_minor, \
                 iso_currency_code = excluded.iso_currency_code, updated_at = excluded.updated_at",
            )
            .bind(&a.account_id)
            .bind(item_id)
            .bind(&a.name)
            .bind(&a.official_name)
            .bind(&a.mask)
            .bind(&a.account_type)
            .bind(&a.subtype)
            .bind(current_minor)
            .bind(available_minor)
            .bind(&a.balances.iso_currency_code)
            .bind(default_mode)
            .bind(&now)
            .execute(self.pool())
            .await?;
        }
        Ok(())
    }

    pub async fn refresh_item_metadata_best_effort_pub(&self, item_id: &str) {
        self.refresh_item_metadata_best_effort(item_id).await;
    }

    async fn refresh_item_metadata_best_effort(&self, item_id: &str) {
        let Ok(item_row) = self.load_item(item_id).await else {
            return;
        };
        let Ok(access_token) = self.access_token_for(&item_row.environment, item_id) else {
            return;
        };
        let Ok(api) = self.client_for_env_str(&item_row.environment) else {
            return;
        };

        if let Ok(item_resp) = api.get_item(&access_token).await {
            let item = item_resp.item;
            let mut institution_name = item_row.institution_name.clone();
            if (item.institution_id.as_deref() != item_row.institution_id.as_deref()
                || institution_name.is_none())
                && item.institution_id.is_some()
            {
                if let Some(iid) = &item.institution_id {
                    institution_name = Some(self.institution_name(api.as_ref(), iid).await);
                }
            }
            let mut status = item_row.status.clone();
            let mut last_err_code = item_row.last_error_code.clone();
            let mut last_err_msg = item_row.last_error_message.clone();
            if let Some(ie) = item.error {
                last_err_code = ie.error_code.clone();
                last_err_msg = Some(sanitize_display_message(&ie.display(), &[&access_token]));
                if ie.error_code.as_deref() == Some("ITEM_LOGIN_REQUIRED") {
                    status = "needs_reauth".to_string();
                }
            }
            let last_update = item
                .status
                .and_then(|s| s.transactions)
                .and_then(|t| t.last_successful_update);
            let _ = sqlx::query(
                "UPDATE plaid_items SET institution_id = COALESCE(?2, institution_id), institution_name = COALESCE(?3, institution_name), \
                 consent_expiration_time = COALESCE(?4, consent_expiration_time), last_successful_update = COALESCE(?5, last_successful_update), \
                 status = ?6, last_error_code = ?7, last_error_message = ?8, updated_at = ?9 WHERE item_id = ?1",
            )
            .bind(item_id)
            .bind(&item.institution_id)
            .bind(&institution_name)
            .bind(&item.consent_expiration_time)
            .bind(&last_update)
            .bind(&status)
            .bind(&last_err_code)
            .bind(&last_err_msg)
            .bind(now_iso())
            .execute(self.pool())
            .await;
        }

        if let Ok(accounts) = api.get_accounts(&access_token).await {
            let _ = self
                .upsert_plaid_accounts(item_id, &accounts.accounts)
                .await;
        }
    }

    pub(crate) async fn load_item(&self, item_id: &str) -> Result<PlaidItemRow, PlaidError> {
        sqlx::query_as::<_, PlaidItemRow>(&format!(
            "SELECT {ITEM_COLS} FROM plaid_items WHERE item_id = ?1"
        ))
        .bind(item_id)
        .fetch_optional(self.pool())
        .await?
        .ok_or_else(|| PlaidError::NotFound(format!("plaid item {item_id}")))
    }

    async fn load_session_row(&self, session_id: &str) -> Result<PlaidLinkSessionRow, PlaidError> {
        sqlx::query_as::<_, PlaidLinkSessionRow>(
            "SELECT id, link_token, kind, environment, item_id, item_ids_json, hosted_link_url, status, status_message, expires_at, finished_at, created_at, updated_at \
             FROM plaid_link_sessions WHERE id = ?1",
        )
        .bind(session_id)
        .fetch_optional(self.pool())
        .await?
        .ok_or_else(|| PlaidError::NotFound(format!("link session {session_id}")))
    }

    async fn session_status_view(
        &self,
        row: &PlaidLinkSessionRow,
    ) -> Result<PlaidLinkSessionStatus, PlaidError> {
        let mut item_ids: Vec<String> =
            serde_json::from_str(&row.item_ids_json).unwrap_or_default();
        if item_ids.is_empty() {
            if let Some(iid) = &row.item_id {
                item_ids.push(iid.clone());
            }
        }
        let mut items = Vec::new();
        if row.status == "completed" {
            for iid in item_ids {
                if let Ok(it) = self.load_item(&iid).await {
                    let accounts = self.account_mapping_rows_from_db(&iid, None).await?;
                    items.push(PlaidLinkedItemDiscovery {
                        item_id: iid,
                        institution_name: it.institution_name,
                        accounts,
                    });
                }
            }
        }
        Ok(PlaidLinkSessionStatus {
            session_id: row.id.clone(),
            kind: row.kind.clone(),
            status: row.status.clone(),
            status_message: row.status_message.clone(),
            expires_at: row.expires_at.clone(),
            items,
        })
    }
    pub async fn resume_waiting_link_sessions(&self) -> usize {
        // Sessions created or active in the last 6 hours (Plaid retains public_token 6h post-completion).
        let cutoff = (Utc::now() - ChronoDuration::hours(6)).to_rfc3339();
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM plaid_link_sessions WHERE status = 'waiting' AND created_at >= ?1",
        )
        .bind(&cutoff)
        .fetch_all(self.pool())
        .await
        .unwrap_or_default();
        let n = rows.len();
        for (sid,) in rows {
            self.spawn_session_poller(sid);
        }
        n
    }
}

pub fn row_status_finished(resp: &LinkTokenGetResponse) -> Option<&LinkSessionInfo> {
    resp.link_sessions.iter().rfind(|s| s.finished_at.is_some())
}
