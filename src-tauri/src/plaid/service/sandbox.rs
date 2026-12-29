use super::*;

impl PlaidService {
    pub async fn sandbox_create_test_item(&self) -> Result<PlaidSandboxItemResult, PlaidError> {
        let cfg = self.get_config().await?;
        if cfg.environment != "sandbox" {
            return Err(PlaidError::SandboxOnly);
        }
        if !cfg.configured {
            return Err(PlaidError::NotConfigured("sandbox".into()));
        }
        let env = PlaidEnvironment::Sandbox;
        let api = self.runtime.factory.client_for(env)?;
        let sb = api.sandbox_create_public_token("ins_109508").await?;
        let exch = api.exchange_public_token(&sb.public_token).await?;
        self.secrets
            .set_secret(&access_token_key(env, &exch.item_id), &exch.access_token)?;
        self.register_item(env.as_str(), &exch.item_id, &exch.access_token)
            .await?;
        let accounts = self
            .account_mapping_rows_from_db(&exch.item_id, None)
            .await?;
        Ok(PlaidSandboxItemResult {
            item_id: exch.item_id,
            accounts,
        })
    }

    pub async fn sandbox_reset_login(&self, item_id: &str) -> Result<(), PlaidError> {
        let item = self.load_item(item_id).await?;
        if item.environment != "sandbox" {
            return Err(PlaidError::SandboxOnly);
        }
        let api = self.client_for_env_str(&item.environment)?;
        let access_token = self.access_token_for(&item.environment, item_id)?;
        api.sandbox_reset_login(&access_token).await?;
        Ok(())
    }
}
