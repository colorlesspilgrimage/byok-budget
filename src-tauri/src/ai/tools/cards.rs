//! Card data types carried in `ToolOutput::ui_card` for local WebView rendering.

use serde::{Deserialize, Serialize};

use crate::ai::proposals::AiProposalView;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetCardCategory {
    pub category_id: String,
    pub name: String,
    pub group_name: String,
    pub budgeted_minor: i64,
    pub activity_minor: i64,
    pub available_minor: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetSummaryCardData {
    pub month: String,
    pub currency_code: String,
    pub rta_minor: i64,
    pub held_minor: i64,
    pub income_minor: i64,
    pub budgeted_total_minor: i64,
    pub activity_total_minor: i64,
    pub available_total_minor: i64,
    pub cash_total_minor: i64,
    pub master_identity_ok: bool,
    pub overspent: Vec<BudgetCardCategory>,
    pub largest_budgeted: Vec<BudgetCardCategory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthSpendPoint {
    pub month: String,
    pub spend_minor: i64,
    pub budgeted_minor: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorySpendSeriesItem {
    pub category_id: String,
    pub category_name: String,
    pub group_name: String,
    pub months: Vec<MonthSpendPoint>,
    pub total_spend_minor: i64,
    pub average_monthly_spend_minor: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorySpendingCardData {
    pub month_from: String,
    pub month_to: String,
    pub categories: Vec<CategorySpendSeriesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TxCardItem {
    pub id: String,
    pub date: String,
    pub payee: String,
    pub memo: String,
    pub amount_minor: i64,
    pub account_name: String,
    pub category_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionsCardData {
    pub query: String,
    pub total_count: i64,
    pub truncated: bool,
    pub items: Vec<TxCardItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillCardItem {
    pub payee: String,
    pub typical_amount_minor: i64,
    pub cadence: String,
    pub last_seen_date: String,
    pub expected_next_date: String,
    pub occurrences: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpcomingBillsCardData {
    pub days_ahead: i64,
    pub bills: Vec<BillCardItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimDeltaItem {
    pub category_id: String,
    pub category_name: String,
    pub current_budgeted_minor: i64,
    pub proposed_budgeted_minor: i64,
    pub delta_minor: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationCardData {
    pub month: String,
    pub current_rta_minor: i64,
    pub resulting_rta_minor: i64,
    pub current_budgeted_total_minor: i64,
    pub resulting_budgeted_total_minor: i64,
    pub deltas: Vec<SimDeltaItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiCard {
    #[serde(rename_all = "camelCase")]
    BudgetSummary {
        data: BudgetSummaryCardData,
    },
    #[serde(rename_all = "camelCase")]
    CategorySpending {
        data: CategorySpendingCardData,
    },
    #[serde(rename_all = "camelCase")]
    Transactions {
        data: TransactionsCardData,
    },
    #[serde(rename_all = "camelCase")]
    UpcomingBills {
        data: UpcomingBillsCardData,
    },
    #[serde(rename_all = "camelCase")]
    Simulation {
        data: SimulationCardData,
    },
    Proposal {
        proposal: Box<AiProposalView>,
    },
}
