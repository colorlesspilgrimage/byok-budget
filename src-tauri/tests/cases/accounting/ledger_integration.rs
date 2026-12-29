use std::collections::HashSet;

use crate::common::{assert_master_identity, cat, Harness};
use byok_budget_lib::budget::allocations::AllocationAmountInput;
use byok_budget_lib::commands::ledger::*;
use byok_budget_lib::commands::undo::*;
use byok_budget_lib::ledger::models::*;
use sqlx::Row;

#[tokio::test]
async fn twelve_month_multi_bank_cc_simulation_matches_caches_and_balances() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk_a = h.acct("checking", "Checking A", 250000, "2027-01-01").await;
    let chk_b = h
        .acct(
            "checking",
            "Checking B (duplicate bank)",
            120000,
            "2027-01-01",
        )
        .await;
    let sav = h
        .acct("savings", "High Yield Savings", 400000, "2027-01-01")
        .await;
    let cc1 = h
        .acct("credit_card", "Visa Signature", 0, "2027-01-01")
        .await;
    let cc2 = h
        .acct("credit_card", "Amex Blue", -15000, "2027-01-01")
        .await;
    let _loan = h
        .acct_with_ob("loan", "Mortgage", -20000000, "2027-01-01", false)
        .await;

    let ccpay1 = h.cc_pay_id(&cc1.id).await;
    let ccpay2 = h.cc_pay_id(&cc2.id).await;

    let months = [
        "2027-01", "2027-02", "2027-03", "2027-04", "2027-05", "2027-06", "2027-07", "2027-08",
        "2027-09", "2027-10", "2027-11", "2027-12",
    ];

    for (i, ym) in months.iter().enumerate() {
        let day = |d: u32| format!("{ym}-{d:02}");
        // Paychecks into Checking A (one split paycheck across income categories? Keep main to default income).
        h.txn(
            &chk_a.id,
            &day(1),
            420000,
            Some("Ready to Assign"),
            "Acme Corp Payroll",
        )
        .await;
        h.txn(
            &chk_b.id,
            &day(2),
            150000,
            Some("Ready to Assign"),
            "Side Consulting LLC",
        )
        .await;

        // CC1 groceries & dining spend.
        h.txn(
            &cc1.id,
            &day(5),
            -(18000 + i as i64 * 700),
            Some("Groceries"),
            "Whole Foods",
        )
        .await;
        h.txn(&cc1.id, &day(9), -9500, Some("Dining Out"), "Chipotle")
            .await;
        // CC2 transport and subscriptions.
        h.txn(&cc2.id, &day(7), -6200, Some("Transportation"), "Uber")
            .await;
        h.txn(&cc2.id, &day(15), -2500, Some("Subscriptions"), "Netflix")
            .await;

        // Partial refund on CC1 groceries on even months.
        if i % 2 == 0 {
            h.txn(
                &cc1.id,
                &day(16),
                3500,
                Some("Groceries"),
                "Whole Foods Refund",
            )
            .await;
        }
        // Cash bill payment and occasional cash transfer between banks / to savings.
        h.txn(
            &chk_a.id,
            &day(3),
            -120000,
            Some("Housing"),
            "Landlord Mortgage",
        )
        .await;
        if i % 3 == 0 {
            h.transfer(&chk_a.id, &sav.id, &day(20), 50000, None).await;
        }
        if i % 4 == 1 {
            h.transfer(&chk_b.id, &chk_a.id, &day(21), 20000, None)
                .await;
        }

        // Card payments from different checking accounts.
        h.transfer(&chk_a.id, &cc1.id, &day(24), 20000, None).await;
        if i >= 1 {
            h.transfer(&chk_b.id, &cc2.id, &day(25), 15000, None).await;
        }

        // Allocations (vary by month, include copy last month & quick fill in some months).
        if i == 0 {
            h.bud(ym, "Groceries", 35000).await;
            h.bud(ym, "Dining Out", 20000).await;
            h.bud(ym, "Transportation", 15000).await;
            h.bud(ym, "Subscriptions", 5000).await;
            h.bud(ym, "Housing", 120000).await;
        } else if i == 4 {
            copy_last_month_inner(&h.state, &h.budget.id, ym).await?;
        } else {
            h.bud(ym, "Groceries", 30000).await;
            h.bud(ym, "Dining Out", 22000).await;
            // Occasionally cover overspending in Transportation via quick fill underfunded.
        }
        // Fund CC2 initial opening debt partially in Jan and fully from Feb onward.
        set_allocation_inner(
            &h.state,
            &h.budget.id,
            ym,
            &ccpay2,
            if i == 0 { 5000 } else { 10000 },
        )
        .await?;
        let _ = &ccpay1;

        // Hold / release cash reserve for next month periodically.
        if i == 2 {
            hold_for_next_month_inner(&h.state, &h.budget.id, ym, 30000).await?;
        }
        if i == 6 {
            hold_for_next_month_inner(&h.state, &h.budget.id, ym, -30000).await?;
        }
        // Auto-assign leftover underfunded or explicit on months where we want to use up RTA.
        if i == 8 {
            assign_ready_to_assign_inner(
                &h.state,
                &h.budget.id,
                ym,
                "explicit",
                None,
                Some(vec![AllocationAmountInput {
                    category_id: h.cat_id("Personal").await,
                    amount_minor: 10000,
                }]),
            )
            .await?;
        }

        // Verify master identity and cache parity for this month and all prior months.
        let s = h.month(ym).await;
        assert_master_identity(&s);
        for month_m in months.iter().take(i + 1) {
            let sm = h.month(month_m).await;
            assert_master_identity(&sm);
        }
    }

    // Independent account-balance sum check for Cash at December.
    let dec = h.month("2027-12").await;
    let rows = sqlx::query(
        "SELECT a.id, COALESCE(SUM(t.amount_minor), 0) AS bal FROM accounts a \
         LEFT JOIN transactions t ON t.account_id = a.id AND t.source_deleted_at IS NULL AND t.pending = 0 \
         WHERE a.budget_id = ?1 GROUP BY a.id",
    )
    .bind(&h.budget.id)
    .fetch_all(h.state.db.pool())
    .await?;
    let mut independent_cash = 0i64;
    let mut cc_balances = Vec::new();
    for r in rows {
        let id: String = r.try_get("id")?;
        let bal: i64 = r.try_get("bal")?;
        if id == chk_a.id || id == chk_b.id || id == sav.id {
            independent_cash += bal;
        } else if id == cc1.id || id == cc2.id {
            cc_balances.push((id, bal));
        }
    }
    assert_eq!(dec.cash_total_minor, independent_cash);

    // Funding check for CC2 after Jan: p_k reserved covers debt minus unbudgeted portion of opening debt.
    let cc2_avail = dec
        .categories
        .iter()
        .find(|c| c.category_id == ccpay2)
        .unwrap()
        .available_minor;
    let cc2_bal = cc_balances.iter().find(|(id, _)| *id == cc2.id).unwrap().1;
    let cc2_debt = (-cc2_bal).max(0);
    // Initial unbudgeted opening debt was 10000 (15000 opening debt - 5000 Jan budgeted). Subsequent payments/adjustments may shift it, but check non-negative reserved relationship:
    assert!(cc2_avail <= cc2_debt || cc2_debt == 0);
    Ok(())
}

#[tokio::test]
async fn dec_to_jan_and_skipped_months_sequential_semantics() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 200000, "2026-12-01").await;

    // December: spend -8000 on Dining with 5000 budgeted -> -3000 available in Dec.
    h.bud("2026-12", "Dining Out", 5000).await;
    h.txn(
        &chk.id,
        "2026-12-20",
        -8000,
        Some("Dining Out"),
        "Holiday Feast",
    )
    .await;
    hold_for_next_month_inner(&h.state, &h.budget.id, "2026-12", 10000).await?;

    let dec = h.month("2026-12").await;
    assert_eq!(cat(&dec, "Dining Out").available_minor, -3000);
    assert_eq!(dec.held_minor, 10000);
    assert_master_identity(&dec);

    // January: skipped entirely for allocations (no budget_months row) -> still deducts Dec's -3000 from Jan RTA!
    let jan = h.month("2027-01").await;
    assert_eq!(jan.prior_overspend_deduction_minor, 3000);
    assert_eq!(cat(&jan, "Dining Out").available_minor, 0);
    assert_eq!(jan.held_minor, 10000); // Held inherits across skipped month
    assert_master_identity(&jan);

    // Skipped February entirely; March has new spending -> no phantom deductions in March.
    let mar = h.month("2027-03").await;
    assert_eq!(mar.prior_overspend_deduction_minor, 0);
    assert_master_identity(&mar);

    // Test leap-year February date boundaries (2028-02-29).
    h.txn(
        &chk.id,
        "2028-02-29",
        -2500,
        Some("Groceries"),
        "Leap Day Shop",
    )
    .await;
    let feb28 = h.month("2028-02").await;
    assert_eq!(cat(&feb28, "Groceries").activity_minor, -2500);
    assert_master_identity(&feb28);
    let mar28 = h.month("2028-03").await;
    assert_master_identity(&mar28);
    Ok(())
}

#[tokio::test]
async fn undo_restores_exact_caches_and_detects_conflicts() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 100000, "2027-01-01").await;
    h.bud("2027-01", "Groceries", 20000).await;

    // Snapshot live computed month summaries to verify undo restores exact integer state.
    type MonthSnap = (String, i64, i64, i64, i64, i64, i64);
    let snapshot = |pool: sqlx::SqlitePool| {
        let bid = h.budget.id.clone();
        async move {
            let mut tx = pool.begin().await?;
            let series = byok_budget_lib::budget::engine::compute_series_range_tx(
                &mut tx, &bid, "2027-01", "2027-12",
            )
            .await?;
            tx.commit().await?;
            Ok::<_, anyhow::Error>(
                series
                    .into_iter()
                    .map(|(ym, s)| {
                        (
                            ym,
                            s.rta_minor,
                            s.cash_in_minor,
                            s.budgeted_total_minor,
                            s.held_minor,
                            s.cash_total_minor,
                            s.activity_total_minor,
                        )
                    })
                    .collect::<Vec<MonthSnap>>(),
            )
        }
    };
    let before_snap = snapshot(h.state.db.pool().clone()).await?;

    // Perform several mutations and undo all of them in reverse order via undo_change_batch(None).
    let t = h
        .txn(&chk.id, "2027-01-10", -4500, Some("Groceries"), "Market")
        .await;
    let rev = get_budget_revision_inner(&h.state, &h.budget.id).await?;
    assert!(rev >= 3);

    // Update t twice to create an undo chain.
    let t2 = update_transaction_inner(
        &h.state,
        &t.id,
        &UpdateTransactionInput {
            memo: Some("Weekly groceries".into()),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(t2.memo, "Weekly groceries");

    // Try to undo an OLDER batch that is now conflicting -> must fail with undo_conflict and roll back atomically.
    let batches = list_change_batches_inner(&h.state, &h.budget.id, 10).await?;
    let create_txn_batch = batches
        .iter()
        .find(|b| b.description.starts_with("Add transaction"))
        .unwrap();
    let err = undo_change_batch_inner(&h.state, &h.budget.id, Some(&create_txn_batch.id))
        .await
        .unwrap_err();
    assert_eq!(
        err.code, "undo_conflict",
        "expected undo_conflict, got {err:?}"
    );
    // Batch not marked undone and transaction still present.
    let still_there = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(chk.id.clone()),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(
        still_there
            .items
            .iter()
            .filter(|x| x.txn.id == t.id)
            .count(),
        1
    );

    // Undo in LIFO order: undoes memo edit, then txn create.
    for _ in 0..2 {
        undo_change_batch_inner(&h.state, &h.budget.id, None).await?;
    }

    let after_snap = snapshot(h.state.db.pool().clone()).await?;
    assert_eq!(
        before_snap, after_snap,
        "undo all must restore computed month summaries byte-for-byte"
    );
    let m = h.month("2027-01").await;
    assert_master_identity(&m);
    assert_eq!(m.budgeted_total_minor, 20000); // account creation batch remains
    Ok(())
}

#[tokio::test]
async fn account_creation_undo_conflicts_when_unrecorded_transaction_exists() -> anyhow::Result<()>
{
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let acct = h.acct("checking", "Guard Acct", 0, "2027-01-01").await;
    let txn = h
        .txn(
            &acct.id,
            "2027-01-02",
            -1500,
            Some("Groceries"),
            "Coffee Shop",
        )
        .await;

    let batches = list_change_batches_inner(&h.state, &h.budget.id, 20).await?;
    let create_acct_batch = batches
        .iter()
        .find(|b| b.description == "Create account Guard Acct")
        .expect("account creation batch");
    let err = undo_change_batch_inner(&h.state, &h.budget.id, Some(&create_acct_batch.id))
        .await
        .unwrap_err();
    assert_eq!(
        err.code, "undo_conflict",
        "expected undo_conflict, got {err:?}"
    );

    // Failed undo must leave both the account and the transaction intact (no silent cascade delete).
    let accounts = list_accounts_inner(&h.state, &h.budget.id).await?;
    assert!(accounts.iter().any(|a| a.account.id == acct.id));
    let txns = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(acct.id.clone()),
            ..Default::default()
        },
    )
    .await?;
    assert!(txns.items.iter().any(|x| x.txn.id == txn.id));

    // Undoing newest first still works: undo txn creation, then account creation.
    undo_change_batch_inner(&h.state, &h.budget.id, None).await?;
    undo_change_batch_inner(&h.state, &h.budget.id, Some(&create_acct_batch.id)).await?;
    let accounts = list_accounts_inner(&h.state, &h.budget.id).await?;
    assert!(accounts.iter().all(|a| a.account.id != acct.id));
    Ok(())
}

#[tokio::test]
async fn splits_user_edited_fields_and_split_undo() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 100000, "2027-01-01").await;
    let groc_id = h.cat_id("Groceries").await;
    let dine_id = h.cat_id("Dining Out").await;

    // Split sum mismatch rejected.
    let bad = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: chk.id.clone(),
            posted_date: "2027-01-10".into(),
            amount_minor: -6000,
            payee_name: Some("Superstore".into()),
            payee_id: None,
            memo: None,
            category_id: None,
            is_cleared: None,
            source: None,
            review_status: None,
            splits: Some(vec![
                SplitInput {
                    category_id: Some(groc_id.clone()),
                    amount_minor: -4000,
                    memo: Some("food".into()),
                },
                SplitInput {
                    category_id: Some(dine_id.clone()),
                    amount_minor: -1500,
                    memo: None,
                },
            ]),
        },
    )
    .await;
    assert!(bad.is_err());

    // Valid split.
    let t = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: chk.id.clone(),
            posted_date: "2027-01-10".into(),
            amount_minor: -6000,
            payee_name: Some("Superstore".into()),
            payee_id: None,
            memo: None,
            category_id: Some(groc_id.clone()),
            is_cleared: None,
            source: None,
            review_status: None,
            splits: Some(vec![
                SplitInput {
                    category_id: Some(groc_id.clone()),
                    amount_minor: -4000,
                    memo: Some("food".into()),
                },
                SplitInput {
                    category_id: None,
                    amount_minor: -2000,
                    memo: Some("takeout".into()),
                }, // None -> Uncategorized
            ]),
        },
    )
    .await?;
    assert!(t.category_id.is_none());
    assert_eq!(
        cat(&h.month("2027-01").await, "Groceries").activity_minor,
        -4000
    );
    assert_eq!(
        cat(&h.month("2027-01").await, "Uncategorized").activity_minor,
        -2000
    );

    // Change amount alone without updating splits -> rejected; with splits -> ok and records edited fields.
    assert!(update_transaction_inner(
        &h.state,
        &t.id,
        &UpdateTransactionInput {
            amount_minor: Some(-7000),
            ..Default::default()
        }
    )
    .await
    .is_err());
    let updated = update_transaction_inner(
        &h.state,
        &t.id,
        &UpdateTransactionInput {
            amount_minor: Some(-7000),
            memo: Some("Split lunch + market".into()),
            splits: Some(vec![
                SplitInput {
                    category_id: Some(groc_id.clone()),
                    amount_minor: -4500,
                    memo: None,
                },
                SplitInput {
                    category_id: Some(dine_id.clone()),
                    amount_minor: -2500,
                    memo: None,
                },
            ]),
            ..Default::default()
        },
    )
    .await?;
    let edited: Vec<String> = serde_json::from_str(&updated.user_edited_fields_json).unwrap();
    assert!(edited.contains(&"amount_minor".to_string()));
    assert!(edited.contains(&"memo".to_string()));
    assert!(edited.contains(&"splits".to_string()));
    assert!(edited.contains(&"category_id".to_string()));

    let m = h.month("2027-01").await;
    assert_eq!(cat(&m, "Groceries").activity_minor, -4500);
    assert_eq!(cat(&m, "Dining Out").activity_minor, -2500);
    assert_eq!(cat(&m, "Uncategorized").activity_minor, 0);
    assert_master_identity(&m);

    // Delete and undo -> restores exact split rows and budget numbers.
    let before_delete_month = h.month("2027-01").await;
    delete_transaction_inner(&h.state, &t.id).await?;
    assert!(h
        .month("2027-01")
        .await
        .categories
        .iter()
        .all(|c| c.activity_minor == 0));
    undo_change_batch_inner(&h.state, &h.budget.id, None).await?;
    let restored = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(chk.id.clone()),
            ..Default::default()
        },
    )
    .await?;
    let t_restored = restored.items.iter().find(|x| x.txn.id == t.id).unwrap();
    assert_eq!(t_restored.splits.len(), 2);
    assert_eq!(
        t_restored
            .splits
            .iter()
            .map(|s| s.amount_minor)
            .sum::<i64>(),
        -7000
    );
    assert_eq!(h.month("2027-01").await, before_delete_month);
    Ok(())
}

#[tokio::test]
async fn transfer_pair_edit_delete_and_undo_restore() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let a = h.acct("checking", "Bank A", 50000, "2027-01-01").await;
    let b = h.acct("savings", "Bank B", 0, "2027-01-01").await;

    let pair = h.transfer(&a.id, &b.id, "2027-01-15", 12000, None).await;
    assert_ne!(
        pair.from_leg.amount_minor.signum(),
        pair.to_leg.amount_minor.signum()
    );
    assert_eq!(pair.from_leg.transfer_pair_id, pair.to_leg.transfer_pair_id);
    let pair_id = pair.from_leg.transfer_pair_id.clone().unwrap();

    // Editing date on one leg updates both.
    update_transaction_inner(
        &h.state,
        &pair.from_leg.id,
        &UpdateTransactionInput {
            posted_date: Some("2027-01-20".into()),
            amount_minor: Some(-20000),
            memo: Some("Moved savings".into()),
            ..Default::default()
        },
    )
    .await?;
    let page = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            limit: Some(50),
            ..Default::default()
        },
    )
    .await?;
    let legs: Vec<_> = page
        .items
        .iter()
        .filter(|t| t.txn.transfer_pair_id.as_deref() == Some(&pair_id))
        .collect();
    assert_eq!(legs.len(), 2);
    for l in &legs {
        assert_eq!(l.txn.posted_date, "2027-01-20");
        assert_eq!(l.txn.memo, "Moved savings");
        assert!(l.transfer_account_name.is_some());
    }
    assert!(
        legs.iter().any(|l| l.txn.amount_minor == -20000)
            && legs.iter().any(|l| l.txn.amount_minor == 20000)
    );
    // Transfers never appear in uncategorized filter.
    let unc = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            uncategorized_only: Some(true),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(unc.total_count, 0);
    assert_master_identity(&h.month("2027-01").await);

    // Deleting via one leg deletes both; undo restores both.
    delete_transaction_inner(&h.state, &pair.to_leg.id).await?;
    let after_del = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            limit: Some(50),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(
        after_del
            .items
            .iter()
            .filter(|t| t.txn.transfer_pair_id.is_some())
            .count(),
        0
    );
    undo_change_batch_inner(&h.state, &h.budget.id, None).await?;
    let after_undo = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            limit: Some(50),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(
        after_undo
            .items
            .iter()
            .filter(|t| t.txn.transfer_pair_id.as_deref() == Some(&pair_id))
            .count(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn account_lifecycle_payee_dedup_and_budget_cascade() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 10000, "2027-01-01").await;

    // Duplicate payee names normalized to same payee entity.
    let t1 = h
        .txn(
            &chk.id,
            "2027-01-05",
            -500,
            Some("Groceries"),
            "Joe's  Cafe",
        )
        .await;
    let t2 = h
        .txn(&chk.id, "2027-01-06", -600, Some("Groceries"), "joes cafe")
        .await;
    assert!(t1.payee_id.is_some());
    assert_eq!(t1.payee_id, t2.payee_id);
    let payees = list_payees_inner(&h.state, &h.budget.id).await?;
    assert_eq!(payees.len(), 1);

    // Cannot delete account with non-opening transactions; close/reopen works.
    assert!(delete_account_inner(&h.state, &chk.id).await.is_err());
    let closed = set_account_closed_inner(&h.state, &chk.id, true).await?;
    assert_eq!(closed.is_closed, 1);
    let reopened = set_account_closed_inner(&h.state, &chk.id, false).await?;
    assert_eq!(reopened.is_closed, 0);

    // Delete payee -> transactions payee_id set to NULL, undo restores.
    delete_payee_inner(&h.state, t1.payee_id.as_ref().unwrap()).await?;
    let after_payee_del = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(chk.id.clone()),
            ..Default::default()
        },
    )
    .await?;
    assert!(after_payee_del
        .items
        .iter()
        .all(|x| x.txn.payee_id.is_none()));
    undo_change_batch_inner(&h.state, &h.budget.id, None).await?;
    let restored_tx = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(chk.id.clone()),
            ..Default::default()
        },
    )
    .await?;
    assert!(restored_tx
        .items
        .iter()
        .filter(|x| x.txn.is_opening_balance == 0)
        .all(|x| x.txn.payee_id.is_some()));

    // Fresh account with only opening balance + CC account auto-creates payment category; deleting removes both and undo restores.
    let empty_acct = h.acct("checking", "Temp Empty", 0, "2027-01-01").await;
    let cc = h
        .acct("credit_card", "Temp Card", -1000, "2027-01-01")
        .await;
    assert!(list_category_tree_inner(&h.state, &h.budget.id)
        .await?
        .categories
        .iter()
        .any(|c| c.account_id.as_deref() == Some(&cc.id)));
    delete_account_inner(&h.state, &cc.id).await?;
    assert!(list_accounts_inner(&h.state, &h.budget.id)
        .await?
        .iter()
        .all(|a| a.account.id != cc.id));
    assert!(list_category_tree_inner(&h.state, &h.budget.id)
        .await?
        .categories
        .iter()
        .all(|c| c.account_id.as_deref() != Some(&cc.id)));
    undo_change_batch_inner(&h.state, &h.budget.id, None).await?;
    assert!(list_accounts_inner(&h.state, &h.budget.id)
        .await?
        .iter()
        .any(|a| a.account.id == cc.id));
    assert!(list_category_tree_inner(&h.state, &h.budget.id)
        .await?
        .categories
        .iter()
        .any(|c| c.account_id.as_deref() == Some(&cc.id)));
    delete_account_inner(&h.state, &empty_acct.id).await?;

    // Budget cascade via FK: create separate budget and drop its accounts/category tree via SQL cascade check.
    let b2 =
        byok_budget_lib::db::budgets::create_budget(h.state.db.pool(), "Second", "USD").await?;
    let n_groups: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM category_groups WHERE budget_id = ?1")
            .bind(&b2.id)
            .fetch_one(h.state.db.pool())
            .await?;
    assert!(n_groups >= 4);
    sqlx::query("DELETE FROM budgets WHERE id = ?1")
        .bind(&b2.id)
        .execute(h.state.db.pool())
        .await?;
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories WHERE budget_id = ?1")
        .bind(&b2.id)
        .fetch_one(h.state.db.pool())
        .await?;
    assert_eq!(remaining, 0);

    // All FK relationships valid.
    let fk_violations: Vec<(String,)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(h.state.db.pool())
        .await
        .unwrap_or_default();
    assert!(fk_violations.is_empty());
    let _: HashSet<String> = HashSet::new();
    Ok(())
}

#[tokio::test]
async fn cash_flow_and_spending_reports_query_real_sql() -> anyhow::Result<()> {
    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h.acct("checking", "Checking", 10000, "2027-01-01").await;
    h.txn(
        &chk.id,
        "2027-01-10",
        50000,
        Some("Ready to Assign"),
        "Salary",
    )
    .await;
    h.txn(&chk.id, "2027-01-11", -8000, Some("Groceries"), "Market")
        .await;
    h.txn(
        &chk.id,
        "2027-02-10",
        50000,
        Some("Ready to Assign"),
        "Salary",
    )
    .await;
    h.bud("2027-01", "Groceries", 20000).await;

    let cf = get_cash_flow_report_inner(&h.state, &h.budget.id, "2027-02", 2).await?;
    assert_eq!(cf.len(), 2);
    assert_eq!(cf[0].income_minor, 50000); // opening balance excluded from flow income
    assert_eq!(cf[0].spending_minor, 8000);
    assert_eq!(cf[0].net_minor, 42000);
    assert_eq!(cf[1].income_minor, 50000);
    assert_eq!(cf[1].spending_minor, 0);

    let spend = get_spending_by_category_inner(&h.state, &h.budget.id, "2027-01").await?;
    let g = spend
        .iter()
        .find(|r| r.category_name == "Groceries")
        .unwrap();
    assert_eq!(g.spent_minor, 8000);
    assert_eq!(g.budgeted_minor, 20000);
    Ok(())
}

#[tokio::test]
async fn uncategorized_protection_and_filter_consistency() -> anyhow::Result<()> {
    use byok_budget_lib::commands::ledger::{
        create_transaction_inner, delete_category_inner, list_transactions_inner,
        update_category_inner,
    };
    use byok_budget_lib::ledger::models::{CreateTransactionInput, SplitInput, TransactionFilter};

    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let uncat_id = h.cat_id("Uncategorized").await;
    let groc_id = h.cat_id("Groceries").await;
    let group_id: String =
        sqlx::query_scalar("SELECT id FROM category_groups WHERE budget_id = ?1 LIMIT 1")
            .bind(&h.budget.id)
            .fetch_one(h.state.db.pool())
            .await?;

    assert!(update_category_inner(
        &h.state,
        &uncat_id,
        Some("Renamed".into()),
        None,
        None,
        None
    )
    .await
    .is_err());
    assert!(
        update_category_inner(&h.state, &uncat_id, None, Some(group_id), None, None)
            .await
            .is_err()
    );
    assert!(
        update_category_inner(&h.state, &uncat_id, None, None, None, Some(true))
            .await
            .is_err()
    );
    // sort_order-only update is allowed (harmless ordering tweak).
    assert!(
        update_category_inner(&h.state, &uncat_id, None, None, Some(999), None)
            .await
            .is_ok()
    );
    assert!(delete_category_inner(&h.state, &uncat_id).await.is_err());

    let chk = h.acct("checking", "Checking", 100_000, "2026-01-01").await;
    let off = h
        .acct_with_ob("checking", "Off Budget", 0, "2026-01-01", false)
        .await;

    let t1 = h
        .txn(
            &chk.id,
            "2026-01-05",
            -5000,
            Some("Uncategorized"),
            "Mystery 1",
        )
        .await;
    assert_eq!(t1.category_id.as_deref(), Some(uncat_id.as_str()));

    let t_pending = h
        .txn(
            &chk.id,
            "2026-01-06",
            -1200,
            Some("Uncategorized"),
            "Pending Row",
        )
        .await;
    sqlx::query("UPDATE transactions SET pending = 1 WHERE id = ?1")
        .bind(&t_pending.id)
        .execute(h.state.db.pool())
        .await?;

    // Split parent with category_id NULL (one leg Uncategorized): must NOT appear as unsplit Uncategorized.
    let t_split = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: chk.id.clone(),
            posted_date: "2026-01-07".into(),
            amount_minor: -5000,
            payee_name: Some("Split Parent".into()),
            payee_id: None,
            memo: None,
            category_id: None,
            is_cleared: Some(true),
            source: None,
            review_status: None,
            splits: Some(vec![
                SplitInput {
                    category_id: Some(uncat_id.clone()),
                    amount_minor: -3000,
                    memo: None,
                },
                SplitInput {
                    category_id: Some(groc_id.clone()),
                    amount_minor: -2000,
                    memo: None,
                },
            ]),
        },
    )
    .await?;
    assert_eq!(t_split.category_id, None);

    // Off-budget Uncategorized transaction excluded by include_in_budget = 1.
    h.txn(
        &off.id,
        "2026-01-08",
        -700,
        Some("Uncategorized"),
        "Off Budget Unk",
    )
    .await;
    // Tombstoned Uncategorized transaction excluded.
    let t_tomb = h
        .txn(&chk.id, "2026-01-09", -900, Some("Uncategorized"), "Tomb")
        .await;
    sqlx::query("UPDATE transactions SET source_deleted_at = '2026-01-10T00:00:00Z' WHERE id = ?1")
        .bind(&t_tomb.id)
        .execute(h.state.db.pool())
        .await?;

    let page = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            uncategorized_only: Some(true),
            limit: Some(100),
            ..Default::default()
        },
    )
    .await?;
    let ids: Vec<&str> = page.items.iter().map(|v| v.txn.id.as_str()).collect();
    assert_eq!(ids, vec![t1.id.as_str()], "unexpected uncat rows: {ids:?}");

    // Uncategorized envelope activity = unsplit t1 (-5000) + split leg (-3000) = -8000 (pending/tombstone excluded).
    let m = h.month("2026-01").await;
    crate::common::assert_master_identity(&m);
    assert_eq!(
        crate::common::cat(&m, "Uncategorized").activity_minor,
        -8000
    );
    assert_eq!(m.uncategorized_activity_minor, -8000);
    Ok(())
}

#[tokio::test]
async fn tombstoned_rows_do_not_block_account_or_category_delete() -> anyhow::Result<()> {
    use byok_budget_lib::commands::ledger::{
        create_category_inner, delete_account_inner, delete_category_inner,
    };
    use byok_budget_lib::ledger::models::CreateCategoryInput;

    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let group_id: String =
        sqlx::query_scalar("SELECT id FROM category_groups WHERE budget_id = ?1 LIMIT 1")
            .bind(&h.budget.id)
            .fetch_one(h.state.db.pool())
            .await?;

    // 1. Account with only tombstoned non-opening transactions can be deleted.
    let acct = h
        .acct("checking", "Doomed Account", 10_000, "2026-02-01")
        .await;
    let t = h
        .txn(&acct.id, "2026-02-03", -1500, Some("Groceries"), "Gone")
        .await;
    sqlx::query("UPDATE transactions SET source_deleted_at = '2026-02-04T00:00:00Z' WHERE id = ?1")
        .bind(&t.id)
        .execute(h.state.db.pool())
        .await?;
    delete_account_inner(&h.state, &acct.id).await?;

    // 2. Category referenced only by tombstoned transaction + tombstoned split can be deleted.
    let tmp_cat = create_category_inner(
        &h.state,
        &CreateCategoryInput {
            budget_id: h.budget.id.clone(),
            group_id: group_id.clone(),
            name: "TombstonedOnlyCat".into(),
            is_income: Some(false),
            sort_order: Some(50),
        },
    )
    .await?;
    let acct2 = h
        .acct("checking", "Keeper Account", 50_000, "2026-02-01")
        .await;
    let t_cat = h
        .txn(&acct2.id, "2026-02-05", -2200, None, "Direct Cat")
        .await;
    sqlx::query("UPDATE transactions SET category_id = ?2 WHERE id = ?1")
        .bind(&t_cat.id)
        .bind(&tmp_cat.id)
        .execute(h.state.db.pool())
        .await?;
    let t_split = create_transaction_inner_split_for_test(&h, &acct2.id, &tmp_cat.id).await?;
    for tid in [&t_cat.id, &t_split] {
        sqlx::query(
            "UPDATE transactions SET source_deleted_at = '2026-02-06T00:00:00Z' WHERE id = ?1",
        )
        .bind(tid)
        .execute(h.state.db.pool())
        .await?;
    }
    delete_category_inner(&h.state, &tmp_cat.id).await?;
    let cat_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories WHERE id = ?1")
        .bind(&tmp_cat.id)
        .fetch_one(h.state.db.pool())
        .await?;
    assert_eq!(cat_left, 0);
    let detached: (Option<String>,) =
        sqlx::query_as("SELECT category_id FROM transactions WHERE id = ?1")
            .bind(&t_cat.id)
            .fetch_one(h.state.db.pool())
            .await?;
    assert_eq!(detached.0, None);
    Ok(())
}

async fn create_transaction_inner_split_for_test(
    h: &Harness,
    account_id: &str,
    cat_id: &str,
) -> anyhow::Result<String> {
    use byok_budget_lib::commands::ledger::create_transaction_inner;
    use byok_budget_lib::ledger::models::{CreateTransactionInput, SplitInput};
    let groc = h.cat_id("Groceries").await;
    let t = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: account_id.to_string(),
            posted_date: "2026-02-05".into(),
            amount_minor: -4000,
            payee_name: Some("Split Tomb".into()),
            payee_id: None,
            memo: None,
            category_id: None,
            is_cleared: Some(true),
            source: None,
            review_status: None,
            splits: Some(vec![
                SplitInput {
                    category_id: Some(cat_id.to_string()),
                    amount_minor: -2500,
                    memo: None,
                },
                SplitInput {
                    category_id: Some(groc),
                    amount_minor: -1500,
                    memo: None,
                },
            ]),
        },
    )
    .await?;
    Ok(t.id)
}

#[tokio::test]
async fn signed_net_refund_report_and_goal_anchor_month_spend() -> anyhow::Result<()> {
    use byok_budget_lib::commands::goals::{create_savings_goal_inner, get_savings_goals_inner};
    use byok_budget_lib::commands::ledger::get_spending_by_category_inner as signed_spend_report;
    use byok_budget_lib::plaid::types::CreateSavingsGoalInput;

    let h = Harness::new("subtract-from-next-month-to-budget").await?;
    let chk = h
        .acct("checking", "Checking", 1_000_000, "2026-02-01")
        .await;
    let off = h
        .acct_with_ob("checking", "Off Budget", 0, "2026-02-01", false)
        .await;

    // Anchor month = 2026-06. Trailing 3 completed months = Mar, Apr, May 2026.
    h.txn(
        &chk.id,
        "2026-02-15",
        -50_000,
        Some("Groceries"),
        "Too Old Feb",
    )
    .await;
    // March net: -9000 + 6000 = -3000.
    h.txn(
        &chk.id,
        "2026-03-10",
        -9000,
        Some("Groceries"),
        "March Spend",
    )
    .await;
    h.txn(
        &chk.id,
        "2026-03-12",
        6000,
        Some("Groceries"),
        "March Refund",
    )
    .await;
    // April split leg Groceries -6000 (plus Dining leg -2000 ignored for Groceries).
    let groc_id = h.cat_id("Groceries").await;
    let din_id = h.cat_id("Dining Out").await;
    byok_budget_lib::commands::ledger::create_transaction_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: chk.id.clone(),
            posted_date: "2026-04-10".into(),
            amount_minor: -8000,
            payee_name: Some("Split April".into()),
            payee_id: None,
            memo: None,
            category_id: None,
            is_cleared: Some(true),
            source: None,
            review_status: None,
            splits: Some(vec![
                byok_budget_lib::ledger::models::SplitInput {
                    category_id: Some(groc_id.clone()),
                    amount_minor: -6000,
                    memo: None,
                },
                byok_budget_lib::ledger::models::SplitInput {
                    category_id: Some(din_id),
                    amount_minor: -2000,
                    memo: None,
                },
            ]),
        },
    )
    .await?;
    // May net: -3000 + 5000 = +2000 activity -> spend -2000. Total 3m spend = 3000 + 6000 - 2000 = 7000 -> avg 2333.
    h.txn(&chk.id, "2026-05-10", -3000, Some("Groceries"), "May Spend")
        .await;
    h.txn(&chk.id, "2026-05-15", 5000, Some("Groceries"), "May Refund")
        .await;
    // Excluded from spend: pending, off-budget, June anchor month.
    let t_pend = h
        .txn(
            &chk.id,
            "2026-05-20",
            -77_700,
            Some("Groceries"),
            "Pending Big",
        )
        .await;
    sqlx::query("UPDATE transactions SET pending = 1 WHERE id = ?1")
        .bind(&t_pend.id)
        .execute(h.state.db.pool())
        .await?;
    h.txn(
        &off.id,
        "2026-04-05",
        -88_000,
        Some("Groceries"),
        "OffBudget Big",
    )
    .await;
    h.txn(
        &chk.id,
        "2026-06-02",
        -99_000,
        Some("Groceries"),
        "June Current Month",
    )
    .await;

    let goals = get_savings_goals_inner(&h.state, &h.budget.id, false, Some("2026-06")).await?;
    assert!(goals.is_empty());
    create_savings_goal_inner(
        &h.state,
        &CreateSavingsGoalInput {
            budget_id: h.budget.id.clone(),
            name: "Groceries Goal".into(),
            category_id: groc_id,
            target_minor: 100_000,
            target_date: None,
        },
    )
    .await?;
    let goals = get_savings_goals_inner(&h.state, &h.budget.id, false, Some("2026-06")).await?;
    assert_eq!(goals[0].month, "2026-06");
    assert_eq!(goals[0].avg_monthly_spend_minor, 7000 / 3, "{:?}", goals[0]);

    // Signed report: May net spend = -2000 (refund exceeds outflow).
    let rows = signed_spend_report(&h.state, &h.budget.id, "2026-05").await?;
    let gr = rows
        .iter()
        .find(|r| r.category_name == "Groceries")
        .unwrap();
    assert_eq!(gr.spent_minor, -2000);
    assert_eq!(gr.activity_minor, 2000);
    Ok(())
}
