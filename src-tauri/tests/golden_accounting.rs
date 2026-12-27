mod common;

use byok_budget_lib::commands::ledger::*;
use byok_budget_lib::ledger::models::*;
use byok_budget_lib::ledger::plaid_amount_to_minor;
use common::{assert_master_identity, cat, Harness};
use rust_decimal::Decimal;

#[test]
fn plaid_sign_adapter_mandatory_cases() {
    use std::str::FromStr;
    // ACCOUNTING.md §1.3 table.
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("10.00").unwrap()),
        -1000
    );
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("-25.00").unwrap()),
        2500
    );
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("10.00").unwrap()),
        -1000
    );
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("-25.00").unwrap()),
        2500
    );
    // Half-away-from-zero rounding boundary.
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("0.005").unwrap()),
        -1
    );
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("-0.005").unwrap()),
        1
    );
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("0.0049").unwrap()),
        0
    );
    assert_eq!(
        plaid_amount_to_minor(Decimal::from_str("-19.995").unwrap()),
        2000
    );
}

#[tokio::test]
async fn example_1_income_allocations_spending_carryover() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 200000, "2027-01-01").await;

    h.txn(
        &chk.id,
        "2027-01-15",
        350000,
        Some("Ready to Assign"),
        "Paycheck",
    )
    .await;
    h.txn(&chk.id, "2027-01-15", -12000, Some("Groceries"), "Market")
        .await;
    h.txn(&chk.id, "2027-01-15", -4000, Some("Dining Out"), "Bistro")
        .await;
    h.bud("2027-01", "Groceries", 40000).await;
    h.bud("2027-01", "Dining Out", 15000).await;

    let jan = h.month("2027-01").await;
    assert_eq!(jan.cash_in_minor, 550000);
    assert_eq!(jan.budgeted_total_minor, 55000);
    assert_eq!(jan.prior_overspend_deduction_minor, 0);
    assert_eq!(jan.held_minor, 0);
    assert_eq!(jan.rta_minor, 495000);
    assert_eq!(cat(&jan, "Groceries").available_minor, 28000);
    assert_eq!(cat(&jan, "Dining Out").available_minor, 11000);
    assert_eq!(cat(&jan, "Groceries").carry_in_minor, 0);
    assert_eq!(jan.cash_total_minor, 534000);
    assert_master_identity(&jan);

    h.txn(
        &chk.id,
        "2027-02-01",
        350000,
        Some("Ready to Assign"),
        "Paycheck",
    )
    .await;
    h.bud("2027-02", "Groceries", 20000).await;
    h.bud("2027-02", "Dining Out", 10000).await;

    let feb = h.month("2027-02").await;
    assert_eq!(feb.cash_in_minor, 350000);
    assert_eq!(feb.budgeted_total_minor, 30000);
    assert_eq!(feb.prior_overspend_deduction_minor, 0);
    assert_eq!(feb.rta_minor, 815000);
    assert_eq!(cat(&feb, "Groceries").carry_in_minor, 28000);
    assert_eq!(cat(&feb, "Groceries").available_minor, 48000);
    assert_eq!(cat(&feb, "Dining Out").carry_in_minor, 11000);
    assert_eq!(cat(&feb, "Dining Out").available_minor, 21000);
    assert_eq!(feb.cash_total_minor, 884000);
    assert_master_identity(&feb);
    Ok(())
}

#[tokio::test]
async fn example_2_cc_purchases_and_partial_payment() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 100000, "2027-01-01").await;
    let cc = h.acct("credit_card", "Visa", 0, "2027-01-01").await;

    h.bud("2027-01", "Groceries", 20000).await;
    h.bud("2027-01", "Dining Out", 10000).await;
    h.txn(&cc.id, "2027-01-10", -6000, Some("Groceries"), "Market")
        .await;
    h.txn(&cc.id, "2027-01-11", -4000, Some("Dining Out"), "Cafe")
        .await;
    h.transfer(&chk.id, &cc.id, "2027-01-20", 7000, None).await;

    let jan = h.month("2027-01").await;
    let ccpay_id = h.cc_pay_id(&cc.id).await;
    let ccpay = jan
        .categories
        .iter()
        .find(|c| c.category_id == ccpay_id)
        .unwrap();
    assert_eq!(ccpay.activity_minor, 3000);
    assert_eq!(ccpay.available_minor, 3000);
    assert_eq!(jan.cash_in_minor, 100000);
    assert_eq!(jan.budgeted_total_minor, 30000);
    assert_eq!(jan.rta_minor, 70000);
    assert_eq!(cat(&jan, "Groceries").available_minor, 14000);
    assert_eq!(cat(&jan, "Dining Out").available_minor, 6000);
    assert_eq!(jan.cash_total_minor, 93000);

    let accounts = list_accounts_inner(&h.state, &h.budget.id).await?;
    let cc_bal = accounts
        .iter()
        .find(|a| a.account.id == cc.id)
        .unwrap()
        .balance_minor;
    assert_eq!(cc_bal, -3000);
    assert_eq!(ccpay.available_minor, (-cc_bal).max(0)); // §4.7 funding check
    assert_master_identity(&jan);
    Ok(())
}

#[tokio::test]
async fn example_3_cc_return_and_cash_refund_restore_envelopes() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 100000, "2027-01-01").await;
    let cc = h.acct("credit_card", "Visa", 0, "2027-01-01").await;

    h.bud("2027-01", "Groceries", 20000).await;
    h.txn(&cc.id, "2027-01-05", -6000, Some("Groceries"), "Market")
        .await;
    h.txn(
        &cc.id,
        "2027-01-08",
        1500,
        Some("Groceries"),
        "Market Return",
    )
    .await;
    h.txn(
        &chk.id,
        "2027-01-09",
        -5000,
        Some("Groceries"),
        "Market Cash",
    )
    .await;
    h.txn(
        &chk.id,
        "2027-01-12",
        2000,
        Some("Groceries"),
        "Market Refund",
    )
    .await;

    let jan = h.month("2027-01").await;
    let ccpay_id = h.cc_pay_id(&cc.id).await;
    let ccpay = jan
        .categories
        .iter()
        .find(|c| c.category_id == ccpay_id)
        .unwrap();
    assert_eq!(cat(&jan, "Groceries").activity_minor, -7500);
    assert_eq!(cat(&jan, "Groceries").available_minor, 12500);
    assert_eq!(ccpay.activity_minor, 4500);
    assert_eq!(ccpay.available_minor, 4500);
    assert_eq!(jan.cash_in_minor, 100000);
    assert_eq!(jan.rta_minor, 80000);
    assert_eq!(jan.cash_total_minor, 97000);
    assert_master_identity(&jan);
    Ok(())
}

async fn run_example_4_5(policy: &str) -> anyhow::Result<()> {
    let h = Harness::new(policy).await?;
    let chk = h.acct("checking", "Checking", 50000, "2027-01-01").await;
    let _cc = h.acct("credit_card", "Visa", 0, "2027-01-01").await;

    h.bud("2027-01", "Dining Out", 5000).await;
    h.txn(
        &chk.id,
        "2027-01-18",
        -8000,
        Some("Dining Out"),
        "Restaurant",
    )
    .await;

    let jan = h.month("2027-01").await;
    assert_eq!(jan.cash_in_minor, 50000);
    assert_eq!(jan.budgeted_total_minor, 5000);
    assert_eq!(jan.prior_overspend_deduction_minor, 0);
    assert_eq!(jan.rta_minor, 45000);
    assert_eq!(cat(&jan, "Dining Out").available_minor, -3000);
    assert_eq!(jan.cash_total_minor, 42000);
    assert_master_identity(&jan);

    h.txn(
        &chk.id,
        "2027-02-01",
        60000,
        Some("Ready to Assign"),
        "Paycheck",
    )
    .await;
    h.bud("2027-02", "Groceries", 20000).await;
    h.bud("2027-02", "Dining Out", 0).await;

    let feb = h.month("2027-02").await;
    assert_eq!(feb.cash_in_minor, 60000);
    assert_eq!(feb.budgeted_total_minor, 20000);
    assert_eq!(cat(&feb, "Groceries").available_minor, 20000);
    assert_eq!(feb.cash_total_minor, 102000);
    if policy == "subtract-from-next-month-to-budget" {
        assert_eq!(feb.prior_overspend_deduction_minor, 3000);
        assert_eq!(feb.rta_minor, 82000);
        assert_eq!(cat(&feb, "Dining Out").carry_in_minor, 0);
        assert_eq!(cat(&feb, "Dining Out").available_minor, 0);
    } else {
        assert_eq!(feb.prior_overspend_deduction_minor, 0);
        assert_eq!(feb.rta_minor, 85000);
        assert_eq!(cat(&feb, "Dining Out").carry_in_minor, -3000);
        assert_eq!(cat(&feb, "Dining Out").available_minor, -3000);
    }
    assert_master_identity(&feb);
    Ok(())
}

#[tokio::test]
async fn example_4_and_5_both_policies() -> anyhow::Result<()> {
    run_example_4_5("subtract-from-next-month-to-budget").await?;
    run_example_4_5("rollover-negative").await?;
    Ok(())
}

async fn run_example_6(policy: &str) -> anyhow::Result<()> {
    let h = Harness::new(policy).await?;
    let chk = h.acct("checking", "Checking", 200000, "2027-03-01").await;
    let sav = h.acct("savings", "Savings", 50000, "2027-03-01").await;
    let cc = h.acct("credit_card", "Visa", -20000, "2027-03-01").await;
    let off = h
        .acct_with_ob("checking", "External Wallet", 0, "2027-03-01", false)
        .await;

    // March events.
    h.txn(
        &chk.id,
        "2027-03-02",
        300000,
        Some("Ready to Assign"),
        "Paycheck",
    )
    .await;
    h.txn(&cc.id, "2027-03-03", -12000, Some("Groceries"), "Grocer")
        .await;
    h.txn(
        &cc.id,
        "2027-03-05",
        3000,
        Some("Groceries"),
        "Grocer Return",
    )
    .await;
    h.txn(&chk.id, "2027-03-06", -9000, Some("Dining Out"), "Lunch")
        .await;
    h.txn(&chk.id, "2027-03-07", -6500, Some("Dining Out"), "Dinner")
        .await;
    h.transfer(&chk.id, &cc.id, "2027-03-10", 18000, None).await;
    h.transfer(&chk.id, &sav.id, "2027-03-11", 10000, None)
        .await;
    // Off-budget external -> on-budget cash inflow categorized to income on on-budget cash leg.
    // Create transfer from off-budget external to chk (to_ob_cash, from off-budget): income cat on `to` leg.
    h.transfer(
        &off.id,
        &chk.id,
        "2027-03-12",
        15000,
        Some("Ready to Assign"),
    )
    .await;
    h.bud("2027-03", "Groceries", 30000).await;
    h.bud("2027-03", "Dining Out", 10000).await;
    let ccpay_id = h.cc_pay_id(&cc.id).await;
    set_allocation_inner(&h.state, &h.budget.id, "2027-03", &ccpay_id, 20000).await?;
    hold_for_next_month_inner(&h.state, &h.budget.id, "2027-03", 40000).await?;

    let mar = h.month("2027-03").await;
    assert_eq!(mar.cash_in_minor, 565000);
    assert_eq!(mar.budgeted_total_minor, 60000);
    assert_eq!(mar.held_minor, 40000);
    assert_eq!(mar.rta_minor, 465000);
    assert_eq!(cat(&mar, "Groceries").available_minor, 21000);
    assert_eq!(cat(&mar, "Dining Out").available_minor, -5500);
    assert_eq!(
        mar.categories
            .iter()
            .find(|c| c.category_id == ccpay_id)
            .unwrap()
            .available_minor,
        11000
    );
    assert_eq!(mar.cash_total_minor, 531500);
    assert_master_identity(&mar);

    // April events.
    h.txn(
        &chk.id,
        "2027-04-01",
        300000,
        Some("Ready to Assign"),
        "Paycheck",
    )
    .await;
    h.txn(&cc.id, "2027-04-02", -5000, Some("Groceries"), "Grocer")
        .await;
    h.transfer(&chk.id, &cc.id, "2027-04-05", 6000, None).await;
    h.bud("2027-04", "Groceries", 40000).await;
    h.bud("2027-04", "Dining Out", 0).await;
    hold_for_next_month_inner(&h.state, &h.budget.id, "2027-04", -15000).await?;

    let apr = h.month("2027-04").await;
    assert_eq!(apr.cash_in_minor, 300000);
    assert_eq!(apr.budgeted_total_minor, 40000);
    assert_eq!(apr.held_minor, 25000);
    assert_eq!(cat(&apr, "Groceries").available_minor, 56000);
    assert_eq!(
        apr.categories
            .iter()
            .find(|c| c.category_id == ccpay_id)
            .unwrap()
            .available_minor,
        10000
    );
    assert_eq!(apr.cash_total_minor, 825500);
    if policy == "subtract-from-next-month-to-budget" {
        assert_eq!(apr.prior_overspend_deduction_minor, 5500);
        assert_eq!(apr.rta_minor, 734500);
        assert_eq!(cat(&apr, "Dining Out").available_minor, 0);
    } else {
        assert_eq!(apr.prior_overspend_deduction_minor, 0);
        assert_eq!(apr.rta_minor, 740000);
        assert_eq!(cat(&apr, "Dining Out").available_minor, -5500);
    }
    assert_master_identity(&apr);
    Ok(())
}

#[tokio::test]
async fn example_6_both_policies() -> anyhow::Result<()> {
    run_example_6("subtract-from-next-month-to-budget").await?;
    run_example_6("rollover-negative").await?;
    Ok(())
}

#[tokio::test]
async fn section_5_1_preexisting_cc_debt_and_5_2_credit_balance() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 100000, "2027-01-01").await;
    let cc = h.acct("credit_card", "Visa", -50000, "2027-01-01").await;
    let ccpay_id = h.cc_pay_id(&cc.id).await;

    // §5.1: opening debt produces zero CC envelope activity and zero cash effect.
    let jan0 = h.month("2027-01").await;
    let ccpay0 = jan0
        .categories
        .iter()
        .find(|c| c.category_id == ccpay_id)
        .unwrap();
    assert_eq!(ccpay0.activity_minor, 0);
    assert_eq!(jan0.cash_total_minor, 100000);
    assert_master_identity(&jan0);

    // Fund full opening debt from RTA.
    set_allocation_inner(&h.state, &h.budget.id, "2027-01", &ccpay_id, 50000).await?;
    let jan1 = h.month("2027-01").await;
    let ccpay1 = jan1
        .categories
        .iter()
        .find(|c| c.category_id == ccpay_id)
        .unwrap();
    assert_eq!(ccpay1.available_minor, 50000);
    assert_master_identity(&jan1);

    // §5.2: overpay the card beyond debt -> p_k Available goes negative, master identity still holds.
    h.transfer(&chk.id, &cc.id, "2027-01-20", 55000, None).await;
    let jan2 = h.month("2027-01").await;
    let ccpay2 = jan2
        .categories
        .iter()
        .find(|c| c.category_id == ccpay_id)
        .unwrap();
    assert_eq!(ccpay2.available_minor, -5000);
    let accounts = list_accounts_inner(&h.state, &h.budget.id).await?;
    assert_eq!(
        accounts
            .iter()
            .find(|a| a.account.id == cc.id)
            .unwrap()
            .balance_minor,
        5000
    );
    assert_master_identity(&jan2);

    // Next month Policy A deducts overpayment shortfall from RTA.
    let feb = h.month("2027-02").await;
    assert_eq!(feb.prior_overspend_deduction_minor, 5000);
    assert_master_identity(&feb);
    Ok(())
}

#[tokio::test]
async fn section_5_3_cc_spending_beyond_envelope_available() -> anyhow::Result<()> {
    for policy in ["subtract-from-next-month-to-budget", "rollover-negative"] {
        let h = Harness::new(policy).await?;
        let _chk = h.acct("checking", "Checking", 50000, "2027-01-01").await;
        let cc = h.acct("credit_card", "Visa", 0, "2027-01-01").await;
        h.bud("2027-01", "Groceries", 1000).await;
        h.txn(&cc.id, "2027-01-15", -3000, Some("Groceries"), "Market")
            .await;

        let jan = h.month("2027-01").await;
        let ccpay_id = h.cc_pay_id(&cc.id).await;
        assert_eq!(cat(&jan, "Groceries").available_minor, -2000);
        assert_eq!(
            jan.categories
                .iter()
                .find(|c| c.category_id == ccpay_id)
                .unwrap()
                .available_minor,
            3000
        );
        assert_eq!(jan.rta_minor, 49000); // RTA untouched during month M
        assert_master_identity(&jan);

        let feb = h.month("2027-02").await;
        assert_master_identity(&feb);
        if policy == "subtract-from-next-month-to-budget" {
            assert_eq!(feb.prior_overspend_deduction_minor, 2000);
            assert_eq!(cat(&feb, "Groceries").available_minor, 0);
            // p_k is unaffected by Groceries' overspend deduction.
            assert_eq!(
                feb.categories
                    .iter()
                    .find(|c| c.category_id == ccpay_id)
                    .unwrap()
                    .available_minor,
                3000
            );
        } else {
            assert_eq!(feb.prior_overspend_deduction_minor, 0);
            assert_eq!(cat(&feb, "Groceries").available_minor, -2000);
        }
    }
    Ok(())
}

#[tokio::test]
async fn section_6_transfers_rules_and_categorization_direction() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk1 = h.acct("checking", "Checking A", 100000, "2027-01-01").await;
    let chk2 = h.acct("checking", "Checking B", 0, "2027-01-01").await;
    let cc1 = h.acct("credit_card", "Card 1", 0, "2027-01-01").await;
    let cc2 = h.acct("credit_card", "Card 2", 0, "2027-01-01").await;
    let loan = h
        .acct_with_ob("loan", "Auto Loan", -200000, "2027-01-01", false)
        .await;
    let ext = h
        .acct_with_ob("checking", "External Brokerage", 0, "2027-01-01", false)
        .await;

    let before = h.month("2027-01").await;

    // §6.1 cash <-> cash: Available and RTA unchanged by exactly 0.
    h.transfer(&chk1.id, &chk2.id, "2027-01-05", 10000, None)
        .await;
    let after1 = h.month("2027-01").await;
    assert_eq!(after1.rta_minor, before.rta_minor);
    for (a, b) in before.categories.iter().zip(after1.categories.iter()) {
        assert_eq!(a.available_minor, b.available_minor);
    }

    // §6.4 disallowed transfers.
    assert!(create_transfer_inner(
        &h.state,
        &CreateTransferInput {
            budget_id: h.budget.id.clone(),
            from_account_id: cc1.id.clone(),
            to_account_id: chk1.id.clone(),
            amount_minor: 5000,
            posted_date: "2027-01-06".into(),
            memo: None,
            category_id: None,
            is_cleared: None,
        }
    )
    .await
    .is_err());
    assert!(create_transfer_inner(
        &h.state,
        &CreateTransferInput {
            budget_id: h.budget.id.clone(),
            from_account_id: cc1.id.clone(),
            to_account_id: cc2.id.clone(),
            amount_minor: 5000,
            posted_date: "2027-01-06".into(),
            memo: None,
            category_id: None,
            is_cleared: None,
        }
    )
    .await
    .is_err());
    // Off-budget transfer missing category rejected.
    assert!(create_transfer_inner(
        &h.state,
        &CreateTransferInput {
            budget_id: h.budget.id.clone(),
            from_account_id: chk1.id.clone(),
            to_account_id: loan.id.clone(),
            amount_minor: 5000,
            posted_date: "2027-01-07".into(),
            memo: None,
            category_id: None,
            is_cleared: None,
        }
    )
    .await
    .is_err());

    // §6.3 on-budget cash -> off-budget loan payment categorized as expense.
    h.transfer(&chk1.id, &loan.id, "2027-01-10", 5000, Some("Housing"))
        .await;
    let m = h.month("2027-01").await;
    assert_eq!(cat(&m, "Housing").activity_minor, -5000);
    assert_master_identity(&m);

    // Off-budget external return -> on-budget cash categorized as expense refund (positive).
    h.transfer(&ext.id, &chk1.id, "2027-01-12", 1200, Some("Housing"))
        .await;
    let m2 = h.month("2027-01").await;
    assert_eq!(cat(&m2, "Housing").activity_minor, -3800);
    assert_master_identity(&m2);

    // Direction rules: income category forbidden on CC; CC payment category forbidden explicitly.
    let income_err = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: cc1.id.clone(),
            posted_date: "2027-01-12".into(),
            amount_minor: 1000,
            payee_name: Some("Bad".into()),
            payee_id: None,
            memo: None,
            category_id: Some(h.cat_id("Ready to Assign").await),
            is_cleared: None,
            source: None,
            review_status: None,
            splits: None,
        },
    )
    .await;
    assert!(income_err.is_err());

    let ccpay_err = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: chk1.id.clone(),
            posted_date: "2027-01-12".into(),
            amount_minor: -1000,
            payee_name: Some("Bad".into()),
            payee_id: None,
            memo: None,
            category_id: Some(h.cc_pay_id(&cc1.id).await),
            is_cleared: None,
            source: None,
            review_status: None,
            splits: None,
        },
    )
    .await;
    assert!(ccpay_err.is_err());

    // Uncategorized normalization for uncategorized on-budget transaction.
    let uncat = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: chk1.id.clone(),
            posted_date: "2027-01-13".into(),
            amount_minor: -1234,
            payee_name: Some("Mystery Shop".into()),
            payee_id: None,
            memo: None,
            category_id: None,
            is_cleared: None,
            source: None,
            review_status: None,
            splits: None,
        },
    )
    .await?;
    assert_eq!(uncat.category_id, Some(h.cat_id("Uncategorized").await));
    assert_eq!(uncat.review_status, "needs_review");
    Ok(())
}

#[tokio::test]
async fn section_7_floor_checks_and_prospective_policy_change() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 100000, "2027-01-01").await;

    // Cannot budget more than RTA.
    assert!(set_allocation_inner(
        &h.state,
        &h.budget.id,
        "2027-01",
        &h.cat_id("Groceries").await,
        100001
    )
    .await
    .is_err());
    // Valid budget up to RTA, then overspend envelope via transaction, then Move Money partially / deepener fails.
    h.bud("2027-01", "Groceries", 40000).await;
    h.txn(&chk.id, "2027-01-10", -50000, Some("Groceries"), "Big Shop")
        .await;
    // Groceries Available = 40000 - 50000 = -10000; move 5000 INTO groceries improves it -> allowed.
    move_budget_money_inner(
        &h.state,
        &h.budget.id,
        "2027-01",
        None,
        Some(&h.cat_id("Groceries").await),
        5000,
    )
    .await?;
    assert!(set_allocation_inner(
        &h.state,
        &h.budget.id,
        "2027-01",
        &h.cat_id("Groceries").await,
        2000
    )
    .await
    .is_err());

    // Move money conserves TotalBudgeted and RTA.
    move_budget_money_inner(
        &h.state,
        &h.budget.id,
        "2027-01",
        Some(&h.cat_id("Dining Out").await),
        Some(&h.cat_id("Groceries").await),
        1,
    )
    .await
    .ok(); // dining has 0 budgeted so floor blocks; test from Dining to Groceries with positive dining budget:
    h.bud("2027-01", "Dining Out", 10000).await;
    let m0 = h.month("2027-01").await;
    move_budget_money_inner(
        &h.state,
        &h.budget.id,
        "2027-01",
        Some(&h.cat_id("Dining Out").await),
        Some(&h.cat_id("Groceries").await),
        3000,
    )
    .await?;
    let m1 = h.month("2027-01").await;
    assert_eq!(m1.budgeted_total_minor, m0.budgeted_total_minor);
    assert_eq!(m1.rta_minor, m0.rta_minor);
    assert_eq!(
        cat(&m1, "Groceries").available_minor,
        cat(&m0, "Groceries").available_minor + 3000
    );

    // §7.4 prospective policy change from M+1 (current month 2027-01 -> effective 2027-02).
    let info =
        set_overspending_policy_inner(&h.state, &h.budget.id, "rollover-negative", Some("2027-01"))
            .await?;
    assert_eq!(
        info.overspending_policy,
        "subtract-from-next-month-to-budget"
    );
    assert_eq!(info.policy_changes.last().unwrap().month, "2027-02");
    let jan = h.month("2027-01").await;
    assert_eq!(
        jan.overspending_policy,
        "subtract-from-next-month-to-budget"
    );
    let feb = h.month("2027-02").await;
    assert_eq!(feb.overspending_policy, "rollover-negative");
    Ok(())
}

#[tokio::test]
async fn section_8_reimbursements_and_cross_month_refunds() -> anyhow::Result<()> {
    let h = Harness::new("rollover-negative").await?;
    let chk = h.acct("checking", "Checking", 100000, "2027-01-01").await;
    let cc = h.acct("credit_card", "Visa", 0, "2027-01-01").await;
    let tree = list_category_tree_inner(&h.state, &h.budget.id).await?;
    let group_id = tree
        .groups
        .iter()
        .find(|g| g.name == "Essentials")
        .unwrap()
        .id
        .clone();
    create_category_inner(
        &h.state,
        &CreateCategoryInput {
            budget_id: h.budget.id.clone(),
            group_id,
            name: "Reimbursable".into(),
            is_income: Some(false),
            sort_order: None,
        },
    )
    .await?;

    h.txn(
        &chk.id,
        "2027-01-10",
        -4000,
        Some("Reimbursable"),
        "Work Taxi",
    )
    .await;
    h.txn(
        &cc.id,
        "2027-01-11",
        -6000,
        Some("Reimbursable"),
        "Work Hotel",
    )
    .await;
    // Reimbursement arrives later on checking and partially on card.
    h.txn(
        &chk.id,
        "2027-02-05",
        4000,
        Some("Reimbursable"),
        "Employer",
    )
    .await;
    h.txn(
        &cc.id,
        "2027-02-06",
        6000,
        Some("Reimbursable"),
        "Employer Card",
    )
    .await;

    let jan = h.month("2027-01").await;
    assert_eq!(cat(&jan, "Reimbursable").available_minor, -10000);
    let feb = h.month("2027-02").await;
    assert_eq!(cat(&feb, "Reimbursable").activity_minor, 10000);
    assert_eq!(cat(&feb, "Reimbursable").available_minor, 0); // -10000 carry + 10000 activity
    assert_eq!(feb.cash_in_minor, 0); // reimbursement to expense envelope is not CashIn income
    assert_master_identity(&feb);
    Ok(())
}

#[tokio::test]
async fn section_9_reconciliation_math_adjustment_and_lock() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 10000, "2027-01-01").await;
    let t = h
        .txn(&chk.id, "2027-01-05", -2000, Some("Groceries"), "Store")
        .await;

    // Opening 10000 cleared, -2000 uncleared -> cleared balance 10000, working balance 8000.
    let prev = get_reconcile_preview_inner(&h.state, &chk.id, "2027-01-31", 8000).await?;
    assert_eq!(prev.cleared_balance_minor, 10000);
    assert_eq!(prev.working_balance_minor, 8000);
    assert_eq!(prev.difference_minor, -2000);
    assert_eq!(prev.uncleared_transactions.len(), 1);

    // Without adjustment and non-zero delta -> completed=false.
    let out0 = reconcile_account_inner(&h.state, &chk.id, "2027-01-31", 8000, false).await?;
    assert!(!out0.completed);

    // Clear the -2000 row -> cleared balance 8000 matches statement.
    set_transaction_cleared_inner(&h.state, &t.id, true).await?;
    let prev2 = get_reconcile_preview_inner(&h.state, &chk.id, "2027-01-31", 8000).await?;
    assert_eq!(prev2.cleared_balance_minor, 8000);
    assert_eq!(prev2.difference_minor, 0);

    // Reconcile with statement target 7900 (100 short) -> creates -100 adjustment to Uncategorized.
    let out1 = reconcile_account_inner(&h.state, &chk.id, "2027-01-31", 7900, true).await?;
    assert!(out1.completed);
    assert_eq!(out1.difference_minor, 0);
    assert!(out1.adjustment_transaction_id.is_some());
    let adj_id = out1.adjustment_transaction_id.unwrap();
    let m = h.month("2027-01").await;
    assert_master_identity(&m);

    // Reconciled rows reject amount/date edits, un-clear, and delete.
    assert!(update_transaction_inner(
        &h.state,
        &t.id,
        &UpdateTransactionInput {
            amount_minor: Some(-2500),
            ..Default::default()
        }
    )
    .await
    .is_err());
    assert!(update_transaction_inner(
        &h.state,
        &t.id,
        &UpdateTransactionInput {
            posted_date: Some("2027-01-06".into()),
            ..Default::default()
        }
    )
    .await
    .is_err());
    assert!(set_transaction_cleared_inner(&h.state, &t.id, false)
        .await
        .is_err());
    assert!(delete_transaction_inner(&h.state, &t.id).await.is_err());
    assert!(delete_transaction_inner(&h.state, &adj_id).await.is_err());

    // Unreconcile unlocks editing/deletion (logged as change batch).
    unreconcile_transaction_inner(&h.state, &t.id).await?;
    let edited = update_transaction_inner(
        &h.state,
        &t.id,
        &UpdateTransactionInput {
            amount_minor: Some(-2500),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(edited.amount_minor, -2500);
    assert_eq!(edited.is_cleared, 1); // stays cleared, not reconciled
    assert_eq!(edited.is_reconciled, 0);
    Ok(())
}
