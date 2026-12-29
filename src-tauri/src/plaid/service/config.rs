use super::*;

impl PlaidService {
    // -----------------------------------------------------------------------
    // Configuration & credentials
    // -----------------------------------------------------------------------

    pub async fn get_config(&self) -> Result<PlaidConfigView, PlaidError> {
        let row = sqlx::query("SELECT * FROM plaid_settings WHERE id = 1")
            .fetch_one(self.pool())
            .await?;
        let env_str: String = row.try_get("environment")?;
        let env = PlaidEnvironment::parse(&env_str)?;
        let client_id = read_env_client_id(self.pool(), env).await?;
        let secret = self.secrets.get_secret(&client_secret_key(env))?;
        let has_secret = secret.as_deref().is_some_and(|s| !s.is_empty());
        let secret_last4 = secret.as_deref().and_then(last4_of);
        let country_codes_json: String = row.try_get("country_codes_json")?;
        let country_codes: Vec<String> = serde_json::from_str(&country_codes_json)
            .unwrap_or_else(|_| vec!["US".into(), "CA".into()]);
        Ok(PlaidConfigView {
            environment: env_str,
            client_id: client_id.clone(),
            has_secret,
            secret_last4,
            client_name: row.try_get("client_name")?,
            country_codes,
            days_requested: row.try_get("days_requested")?,
            auto_sync_enabled: row.try_get::<i64, _>("auto_sync_enabled")? != 0,
            sync_interval_minutes: row.try_get("sync_interval_minutes")?,
            learn_pfc_mappings: row.try_get::<i64, _>("learn_pfc_mappings")? != 0,
            auto_ai_on_sync: row.try_get::<i64, _>("auto_ai_on_sync")? != 0,
            use_plaid_recurring: row.try_get::<i64, _>("use_plaid_recurring")? != 0,
            configured: client_id.is_some() && has_secret,
        })
    }

    pub async fn save_config(
        &self,
        patch: PlaidConfigPatch,
    ) -> Result<PlaidConfigView, PlaidError> {
        let current = self.get_config().await?;
        if let Some(d) = patch.days_requested {
            if !(30..=730).contains(&d) {
                return Err(PlaidError::InvalidInput(
                    "days_requested must be between 30 and 730".into(),
                ));
            }
        }
        if let Some(m) = patch.sync_interval_minutes {
            if m < 15 {
                return Err(PlaidError::InvalidInput(
                    "sync_interval_minutes must be at least 15".into(),
                ));
            }
        }
        if let Some(c) = &patch.client_id {
            if c.trim().chars().count() > 100 {
                return Err(PlaidError::InvalidInput(
                    "client_id must be <= 100 characters".into(),
                ));
            }
        }
        let mut codes = patch.country_codes.clone().unwrap_or(current.country_codes);
        if codes.is_empty() {
            return Err(PlaidError::InvalidInput(
                "select at least one country code".into(),
            ));
        }
        codes.retain(|c| {
            matches!(
                c.as_str(),
                "US" | "CA" | "GB" | "ES" | "FR" | "NL" | "DE" | "IE"
            )
        });
        if codes.is_empty() {
            return Err(PlaidError::InvalidInput("unsupported country code".into()));
        }

        let target_env_str = patch
            .environment
            .unwrap_or_else(|| current.environment.clone());
        let target_env = PlaidEnvironment::parse(&target_env_str)?;

        // Maintain per-environment client_id map so sandbox and production never clobber each other.
        let raw_map: Option<String> = sqlx::query_scalar(
            "SELECT value_json FROM app_settings WHERE key = 'plaid_client_ids'",
        )
        .fetch_optional(self.pool())
        .await?;
        let mut map: HashMap<String, String> = raw_map
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if let Some(cid) = &patch.client_id {
            let trimmed = cid.trim();
            if trimmed.is_empty() {
                map.remove(target_env.as_str());
            } else {
                map.insert(target_env.as_str().to_string(), trimmed.to_string());
            }
        }
        let map_json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
        sqlx::query(
            "INSERT INTO app_settings (key, value_json) VALUES ('plaid_client_ids', ?1) \
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
        )
        .bind(&map_json)
        .execute(self.pool())
        .await?;

        let mirrored_cid = map.get(target_env.as_str()).cloned().or_else(|| {
            if target_env_str == current.environment {
                current.client_id.clone()
            } else {
                None
            }
        });

        // Core AI: auto-AI-on-sync is not user-configurable and is always forced on.
        // Keep positional bind ?10 as literal Some(1) (do not renumber binds).
        sqlx::query(
            "UPDATE plaid_settings SET \
             environment = ?1, client_id = ?2, client_name = COALESCE(?3, client_name), \
             country_codes_json = ?4, days_requested = COALESCE(?5, days_requested), \
             auto_sync_enabled = COALESCE(?6, auto_sync_enabled), \
             sync_interval_minutes = COALESCE(?7, sync_interval_minutes), \
             learn_pfc_mappings = COALESCE(?8, learn_pfc_mappings), \
             use_plaid_recurring = COALESCE(?9, use_plaid_recurring), \
             auto_ai_on_sync = COALESCE(?10, auto_ai_on_sync), updated_at = ?11 \
             WHERE id = 1",
        )
        .bind(&target_env_str)
        .bind(&mirrored_cid)
        .bind(patch.client_name.as_deref().map(str::trim))
        .bind(serde_json::to_string(&codes).unwrap_or_else(|_| "[\"US\",\"CA\"]".into()))
        .bind(patch.days_requested)
        .bind(patch.auto_sync_enabled.map(i64::from))
        .bind(patch.sync_interval_minutes)
        .bind(patch.learn_pfc_mappings.map(i64::from))
        .bind(patch.use_plaid_recurring.map(i64::from))
        .bind(Some(1_i64))
        .bind(now_iso())
        .execute(self.pool())
        .await?;

        self.get_config().await
    }

    pub async fn save_secret(&self, secret: String) -> Result<PlaidSecretStatus, PlaidError> {
        let trimmed = secret.trim();
        if trimmed.len() < 8 || trimmed.len() > 512 {
            return Err(PlaidError::InvalidInput(
                "Plaid secret must be 8-512 characters".into(),
            ));
        }
        let cfg = self.get_config().await?;
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        self.secrets.set_secret(&client_secret_key(env), trimmed)?;
        Ok(PlaidSecretStatus {
            has_secret: true,
            last4: last4_of(trimmed),
        })
    }

    pub async fn clear_secret(&self) -> Result<PlaidSecretStatus, PlaidError> {
        let cfg = self.get_config().await?;
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        self.secrets.delete_secret(&client_secret_key(env))?;
        Ok(PlaidSecretStatus {
            has_secret: false,
            last4: None,
        })
    }

    pub async fn test_credentials(&self) -> Result<PlaidTestCredentialsResult, PlaidError> {
        let cfg = self.get_config().await?;
        let env = PlaidEnvironment::parse(&cfg.environment)?;
        if !cfg.configured {
            return Err(PlaidError::NotConfigured(cfg.environment));
        }
        let api = self.runtime.factory.client_for(env)?;
        let resp = api.institutions_get_sample().await?;
        Ok(PlaidTestCredentialsResult {
            ok: true,
            institution_sample_count: resp.institutions.len(),
            environment: cfg.environment,
            request_id: resp.request_id,
        })
    }
}
