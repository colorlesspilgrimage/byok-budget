#![allow(dead_code)]

use std::sync::Arc;

use byok_budget_lib::budget::engine::{get_budget_month, BudgetMonthSummary};
use byok_budget_lib::commands::ledger::*;
use byok_budget_lib::db::budgets::{create_budget, Budget};
use byok_budget_lib::db::Db;
use byok_budget_lib::ledger::models::*;
use byok_budget_lib::secrets::{MemorySecretStore, SecretBackend, SecretsState};
use byok_budget_lib::state::AppState;
use tempfile::TempDir;

pub struct Harness {
    pub tmp: TempDir,
    pub state: AppState,
    pub budget: Budget,
}

impl Harness {
    pub async fn new(policy: &str) -> anyhow::Result<Self> {
        let tmp = tempfile::tempdir()?;
        let db = Db::open_at(&tmp.path().join("budget.db")).await?;
        let budget = create_budget(db.pool(), "Test Budget", "USD").await?;
        let secrets =
            SecretsState::with_store(Arc::new(MemorySecretStore::new()), SecretBackend::Keyring);
        let jobs = byok_budget_lib::jobs::JobRunner::new(db.pool().clone(), secrets.shared_store());
        let plaid_runtime =
            byok_budget_lib::plaid::PlaidRuntime::production(&db, secrets.shared_store());
        let simplefin_runtime = byok_budget_lib::simplefin::SimplefinRuntime::production();
        let state = AppState {
            db,
            secrets,
            jobs,
            version: "0.1.0-test".to_string(),
            chat_cancels: Default::default(),
            plaid_runtime,
            simplefin_runtime,
            minimize_to_tray_on_close: Default::default(),
        };
        if policy != "subtract-from-next-month-to-budget" {
            // Set base policy directly so ALL months (including epoch) use it for golden scenario tests.
            let mut tx = state.db.pool().begin().await?;
            let settings = serde_json::json!({ "overspendingPolicy": policy }).to_string();
            sqlx::query("UPDATE budgets SET settings_json = ?2 WHERE id = ?1")
                .bind(&budget.id)
                .bind(settings)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        Ok(Self { tmp, state, budget })
    }

    pub async fn acct(&self, ty: &str, name: &str, start_minor: i64, date: &str) -> Account {
        self.acct_with_ob(ty, name, start_minor, date, true).await
    }

    pub async fn acct_with_ob(
        &self,
        ty: &str,
        name: &str,
        start_minor: i64,
        date: &str,
        ob: bool,
    ) -> Account {
        create_account_inner(
            &self.state,
            &CreateAccountInput {
                budget_id: self.budget.id.clone(),
                account_type: ty.to_string(),
                name: name.to_string(),
                mask: None,
                starting_balance_minor: Some(start_minor),
                starting_balance_date: Some(date.to_string()),
                include_in_budget: Some(ob),
                sort_order: None,
            },
        )
        .await
        .unwrap()
    }

    pub async fn cat_id(&self, name: &str) -> String {
        let tree = list_category_tree_inner(&self.state, &self.budget.id)
            .await
            .unwrap();
        tree.categories
            .into_iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("category {name} not found"))
            .id
    }

    pub async fn cc_pay_id(&self, account_id: &str) -> String {
        let tree = list_category_tree_inner(&self.state, &self.budget.id)
            .await
            .unwrap();
        tree.categories
            .into_iter()
            .find(|c| c.account_id.as_deref() == Some(account_id) && c.is_credit_card_payment == 1)
            .expect("cc payment category exists")
            .id
    }

    pub async fn txn(
        &self,
        account_id: &str,
        date: &str,
        amount: i64,
        cat_name: Option<&str>,
        payee: &str,
    ) -> TransactionRow {
        let category_id = match cat_name {
            Some(c) => Some(self.cat_id(c).await),
            None => None,
        };
        create_transaction_inner(
            &self.state,
            &CreateTransactionInput {
                budget_id: self.budget.id.clone(),
                account_id: account_id.to_string(),
                posted_date: date.to_string(),
                amount_minor: amount,
                payee_name: Some(payee.to_string()),
                payee_id: None,
                memo: None,
                category_id,
                is_cleared: Some(false),
                source: None,
                review_status: None,
                splits: None,
            },
        )
        .await
        .unwrap()
    }

    pub async fn transfer(
        &self,
        from_id: &str,
        to_id: &str,
        date: &str,
        amount: i64,
        cat_name: Option<&str>,
    ) -> TransferPairResult {
        let category_id = match cat_name {
            Some(c) => Some(self.cat_id(c).await),
            None => None,
        };
        create_transfer_inner(
            &self.state,
            &CreateTransferInput {
                budget_id: self.budget.id.clone(),
                from_account_id: from_id.to_string(),
                to_account_id: to_id.to_string(),
                amount_minor: amount,
                posted_date: date.to_string(),
                memo: None,
                category_id,
                is_cleared: Some(true),
            },
        )
        .await
        .unwrap()
    }

    pub async fn bud(&self, month: &str, cat_name: &str, amount: i64) {
        let cid = self.cat_id(cat_name).await;
        set_allocation_inner(&self.state, &self.budget.id, month, &cid, amount)
            .await
            .unwrap();
    }

    pub async fn month(&self, ym: &str) -> BudgetMonthSummary {
        get_budget_month(self.state.db.pool(), &self.budget.id, ym)
            .await
            .unwrap()
    }
}

pub fn cat<'a>(
    m: &'a BudgetMonthSummary,
    name: &str,
) -> &'a byok_budget_lib::budget::engine::CategoryMonthSummary {
    m.categories
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("category {name} missing in month {}", m.month))
}

pub fn assert_master_identity(m: &BudgetMonthSummary) {
    let sum_avail: i64 = m.categories.iter().map(|c| c.available_minor).sum();
    assert_eq!(
        m.rta_minor + sum_avail + m.held_minor,
        m.cash_total_minor,
        "master identity failed in month {} (rta={}, sum_avail={}, held={}, cash={})",
        m.month,
        m.rta_minor,
        sum_avail,
        m.held_minor,
        m.cash_total_minor
    );
    assert!(
        m.master_identity_ok,
        "master_identity_ok flag false in {}",
        m.month
    );
}
