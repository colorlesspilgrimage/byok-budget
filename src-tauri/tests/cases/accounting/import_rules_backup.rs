use std::path::{Path, PathBuf};

use crate::common::Harness;
use byok_budget_lib::backup::encrypted::{
    create_encrypted_backup, inspect_encrypted_backup, restore_encrypted_backup, BACKUP_MAGIC,
};
use byok_budget_lib::backup::{
    export_budget_allocations_csv_tx, export_categories_csv_tx, export_transactions_csv_tx,
};
use byok_budget_lib::budget::engine::get_budget_month;
use byok_budget_lib::commands::data::{
    export_full_json_inner, import_full_json_inner, import_full_json_preview_inner,
};
use byok_budget_lib::commands::import::{
    commit_csv_import_inner, list_import_batches_inner, preview_csv_file_inner,
    preview_csv_text_inner, rollback_import_batch_inner,
};
use byok_budget_lib::commands::ledger::{
    create_account_inner, create_category_inner, create_transaction_inner, get_budget_month_inner,
    list_category_tree_inner, list_transactions_inner, set_allocation_inner,
    update_transaction_inner,
};
use byok_budget_lib::commands::rules::{
    apply_rules_dry_run_inner, apply_rules_inner, create_rule_from_transaction_inner,
    create_rule_inner, list_merchant_memory_inner, list_rules_inner, remember_merchant_inner,
    reorder_rules_inner, toggle_rule_inner,
};
use byok_budget_lib::commands::undo::{list_change_batches_inner, undo_change_batch_inner};
use byok_budget_lib::demo::{
    create_demo_budget, is_demo_settings, remove_demo_budgets, DEMO_BUDGET_NAME,
};
use byok_budget_lib::importer::{csv_presets, preset_by_id, CommitCsvImportInput, CsvMapping};
use byok_budget_lib::ledger::models::{
    CreateAccountInput, CreateCategoryInput, CreateTransactionInput, TransactionFilter,
    UpdateTransactionInput,
};
use byok_budget_lib::rules::service::RuleScopeInput;
use byok_budget_lib::rules::CreateRuleInput;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("csv")
        .join(name)
}

async fn make_account(h: &Harness, name: &str, kind: &str) -> String {
    create_account_inner(
        &h.state,
        &CreateAccountInput {
            budget_id: h.budget.id.clone(),
            account_type: kind.to_string(),
            name: name.to_string(),
            mask: None,
            starting_balance_minor: Some(0),
            starting_balance_date: Some("2025-01-01".to_string()),
            include_in_budget: Some(true),
            sort_order: None,
        },
    )
    .await
    .unwrap()
    .id
}

async fn make_category(h: &Harness, name: &str, income: bool) -> String {
    let tree = list_category_tree_inner(&h.state, &h.budget.id)
        .await
        .unwrap();
    let gid = tree
        .groups
        .iter()
        .find(|g| g.name != "System")
        .map(|g| g.id.clone())
        .unwrap_or_else(|| tree.groups[0].id.clone());
    create_category_inner(
        &h.state,
        &CreateCategoryInput {
            budget_id: h.budget.id.clone(),
            group_id: gid,
            name: name.to_string(),
            is_income: Some(income),
            sort_order: Some(50),
        },
    )
    .await
    .unwrap()
    .id
}

async fn add_txn(h: &Harness, account_id: &str, date: &str, payee: &str, amount: i64) -> String {
    create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: account_id.to_string(),
            posted_date: date.to_string(),
            amount_minor: amount,
            payee_name: Some(payee.to_string()),
            payee_id: None,
            memo: Some(String::new()),
            category_id: None,
            is_cleared: Some(false),
            source: None,
            review_status: Some("ok".to_string()),
            splits: None,
        },
    )
    .await
    .unwrap()
    .id
}

fn mapping_for_preset(id: &str) -> CsvMapping {
    CsvMapping {
        preset_id: Some(id.to_string()),
        ..Default::default()
    }
}

#[tokio::test]
async fn csv_presets_and_all_fixtures_preview_cleanly() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = make_account(&h, "Checking", "checking").await;
    let presets = csv_presets();
    assert_eq!(presets.len(), 9);
    assert!(presets.iter().any(|p| p.name == "Chase Checking"));
    assert!(presets.iter().any(|p| p.name == "American Express"));
    assert!(presets.iter().any(|p| p.name == "YNAB / SimpleFIN"));
    assert_eq!(
        preset_by_id("chase_cc")
            .unwrap()
            .mapping
            .sign_convention
            .as_deref(),
        Some("positive_is_outflow")
    );

    let dir = fixture_path("");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let fname = path.file_name().unwrap().to_str().unwrap().to_string();
        let preset = match fname.as_str() {
            "chase_checking.csv" => "chase_checking",
            "chase_cc.csv" => "chase_cc",
            "amex.csv" => "amex",
            "bofa.csv" => "bofa",
            "capital_one.csv" => "capital_one",
            "wells_fargo.csv" => "wells_fargo",
            "discover.csv" => "discover",
            "ynab_export.csv" => "ynab",
            _ => "generic",
        };
        let mapping = mapping_for_preset(preset);
        let p = preview_csv_file_inner(&h.state, path.to_str().unwrap(), &acct, &mapping)
            .await
            .unwrap_or_else(|e| panic!("preview failed for {fname}: {}", e.message));
        assert!(p.total_rows > 0, "{fname} produced 0 rows");
        count += 1;
    }
    assert!(count >= 12, "expected >=12 CSV fixtures, found {count}");

    // Specific encoding & delimiter assertions.
    let p1252 = preview_csv_file_inner(
        &h.state,
        fixture_path("windows1252_latin1.csv").to_str().unwrap(),
        &acct,
        &mapping_for_preset("generic"),
    )
    .await
    .unwrap();
    assert!(
        p1252.encoding.to_uppercase().contains("1252")
            || p1252.encoding.to_uppercase().contains("WINDOWS")
    );
    assert!(p1252.rows.iter().any(|r| r.payee.contains("Café")));

    let p16 = preview_csv_file_inner(
        &h.state,
        fixture_path("utf16le_bom.csv").to_str().unwrap(),
        &acct,
        &mapping_for_preset("generic"),
    )
    .await
    .unwrap();
    assert!(p16.encoding.to_uppercase().contains("UTF-16"));
    assert!(p16.rows.iter().any(|r| r.payee.contains("Münch")));

    let psemi = preview_csv_file_inner(
        &h.state,
        fixture_path("semicolon_delimited.csv").to_str().unwrap(),
        &acct,
        &mapping_for_preset("generic"),
    )
    .await
    .unwrap();
    assert_eq!(psemi.delimiter, ";");
    assert_eq!(psemi.date_format, "DD/MM/YYYY");
    assert!(psemi
        .rows
        .iter()
        .any(|r| r.date.as_deref() == Some("2025-03-25") && r.balance_impact_minor == Some(-840)));

    let ppre = preview_csv_file_inner(
        &h.state,
        fixture_path("preamble_and_reordered.csv").to_str().unwrap(),
        &acct,
        &mapping_for_preset("generic"),
    )
    .await
    .unwrap();
    assert_eq!(ppre.header_row, 3); // 0-based among non-empty rows
    assert_eq!(ppre.error_count, 0);
    assert!(ppre
        .rows
        .iter()
        .any(|r| r.balance_impact_minor == Some(-1299))); // parentheses = negative
    assert!(ppre
        .rows
        .iter()
        .any(|r| r.balance_impact_minor == Some(-6215)));

    // CC sign convention: purchase +42.18 -> -4218 balance impact, payment -650 -> +65000.
    let pcc = preview_csv_file_inner(
        &h.state,
        fixture_path("chase_cc.csv").to_str().unwrap(),
        &acct,
        &mapping_for_preset("chase_cc"),
    )
    .await
    .unwrap();
    assert_eq!(pcc.rows[0].balance_impact_minor, Some(-4218));
    assert_eq!(pcc.rows[2].balance_impact_minor, Some(65000));

    // Debit/Credit columns.
    let pcap = preview_csv_file_inner(
        &h.state,
        fixture_path("capital_one.csv").to_str().unwrap(),
        &acct,
        &mapping_for_preset("capital_one"),
    )
    .await
    .unwrap();
    assert_eq!(pcap.rows[0].balance_impact_minor, Some(45000));
    assert_eq!(pcap.rows[1].balance_impact_minor, Some(-7812));

    // Parentheses and currency symbols in error fixture.
    let pfz = preview_csv_file_inner(
        &h.state,
        fixture_path("fuzzy_duplicates_and_errors.csv")
            .to_str()
            .unwrap(),
        &acct,
        &mapping_for_preset("generic"),
    )
    .await
    .unwrap();
    assert_eq!(pfz.exact_count, 1, "duplicate row within file is exact");
    assert_eq!(
        pfz.possible_count, 1,
        "similar payee + amount within 3 days is possible"
    );
    assert_eq!(pfz.error_count, 2);
    assert!(pfz
        .rows
        .iter()
        .any(|r| r.balance_impact_minor == Some(-1234)));
    assert!(pfz
        .rows
        .iter()
        .any(|r| r.balance_impact_minor == Some(1599)));

    // Ambiguous DD/MM vs MM/DD only parsed as DD/MM when explicit or unambiguous.
    let ddmm_text =
        "Date,Payee,Amount\n05/06/2025,Ambiguous,-10.00\n13/06/2025,Unambiguous,-20.00\n";
    let amb_explicit = preview_csv_text_inner(
        &h.state,
        ddmm_text,
        &acct,
        &CsvMapping {
            date: Some("Date".into()),
            payee: Some("Payee".into()),
            amount: Some("Amount".into()),
            date_format: Some("DD/MM/YYYY".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(amb_explicit.rows[0].date.as_deref(), Some("2025-06-05"));
}

#[tokio::test]
async fn import_commit_dedupe_possible_override_and_apply_rules() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = make_account(&h, "Checking", "checking").await;
    let groceries = make_category(&h, "Groceries", false).await;

    create_rule_inner(
        &h.state,
        &CreateRuleInput {
            budget_id: h.budget.id.clone(),
            name: Some("Supermarket groceries".into()),
            priority: Some(10),
            conditions: json!({"match": "all", "conditions": [{"field": "payee", "op": "contains", "value": "freshmart"}]}),
            actions: json!({"category_id": groceries}),
            enabled: Some(true),
            source: None,
        },
    )
    .await
    .unwrap();

    let path = fixture_path("chase_checking.csv");
    let commit1 = commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: acct.clone(),
            path: Some(path.to_string_lossy().into_owned()),
            text: None,
            mapping: mapping_for_preset("chase_checking"),
            import_possible_duplicates: None,
            selected_row_indices: None,
            apply_rules: Some(true),
            label: Some("March Chase".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(commit1.imported_count, 4);
    assert_eq!(commit1.error_row_count, 0);

    // Rule categorized the Freshmart purchase; salary/payee categorized or Uncategorized default.
    let txns = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(acct.clone()),
            limit: Some(100),
            include_opening: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(txns.total_count, 4);
    assert!(txns
        .items
        .iter()
        .any(|t| t.txn.category_id.as_deref() == Some(groceries.as_str())));

    // Re-import same file: all exact duplicates skipped, non-destructive no new rows.
    let p2 = preview_csv_file_inner(
        &h.state,
        path.to_str().unwrap(),
        &acct,
        &mapping_for_preset("chase_checking"),
    )
    .await
    .unwrap();
    assert_eq!(p2.exact_count, 4);
    let commit2 = commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: acct.clone(),
            path: Some(path.to_string_lossy().into_owned()),
            text: None,
            mapping: mapping_for_preset("chase_checking"),
            import_possible_duplicates: Some(true), // even override never imports exact!
            selected_row_indices: None,
            apply_rules: Some(true),
            label: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(commit2.imported_count, 0);
    assert_eq!(commit2.skipped_exact_count, 4);

    // Possible duplicate in DB: existing txn was -8432 on 2025-03-04 Freshmart Supermarket #19.
    let txt = "Date,Payee,Amount\n2025-03-06,FRESHMART SUPERMARKET 19,-84.32\n";
    let pv = preview_csv_text_inner(&h.state, txt, &acct, &mapping_for_preset("generic"))
        .await
        .unwrap();
    // normalize_payee may strip store number so payee normalized equal; check classification is possible or exact, never silently imported.
    assert_ne!(
        pv.rows[0].kind, "new",
        "near-match payee/amount/date must not be classified as new"
    );

    let txt2 = "Date,Payee,Amount\n2025-03-07,Freshmart Supermarket,-50.00\n";
    let txt3 = "Date,Payee,Amount\n2025-03-06,Freshmart Supermarket,-84.32\n";
    let pv3 = preview_csv_text_inner(&h.state, txt3, &acct, &mapping_for_preset("generic"))
        .await
        .unwrap();
    assert_eq!(pv3.rows[0].kind, "possible");
    let skip_p = commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: acct.clone(),
            text: Some(txt3.to_string()),
            mapping: mapping_for_preset("generic"),
            import_possible_duplicates: Some(false),
            path: None,
            selected_row_indices: None,
            apply_rules: None,
            label: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(skip_p.imported_count, 0);
    assert_eq!(skip_p.skipped_possible_count, 1);

    let import_p = commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: acct.clone(),
            text: Some(txt3.to_string()),
            mapping: mapping_for_preset("generic"),
            import_possible_duplicates: Some(true),
            path: None,
            selected_row_indices: None,
            apply_rules: None,
            label: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(import_p.imported_count, 1);
    let _ = txt2;

    let batches = list_import_batches_inner(&h.state, &h.budget.id)
        .await
        .unwrap();
    assert_eq!(batches.len(), 4); // 3 non-empty batch attempts + initial? actually 1+0+0+1 = 4 commit calls
}

#[tokio::test]
async fn import_rollback_skips_user_edited_and_undo_works() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = make_account(&h, "Checking", "checking").await;
    let csv = "Date,Payee,Amount\n2025-03-01,Alpha Market,-20.00\n2025-03-02,Beta Cafe,-8.50\n";
    let res = commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: acct.clone(),
            path: None,
            text: Some(csv.to_string()),
            mapping: mapping_for_preset("generic"),
            import_possible_duplicates: None,
            selected_row_indices: None,
            apply_rules: None,
            label: Some("Small batch".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(res.imported_count, 2);

    let txns = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(acct.clone()),
            limit: Some(10),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let alpha = txns
        .items
        .iter()
        .find(|t| t.txn.raw_payee.contains("Alpha"))
        .unwrap()
        .txn
        .clone();
    update_transaction_inner(
        &h.state,
        &alpha.id,
        &UpdateTransactionInput {
            memo: Some("user edited note".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let rb = rollback_import_batch_inner(&h.state, &res.batch_id)
        .await
        .unwrap();
    assert_eq!(rb.deleted_count, 1);
    assert_eq!(rb.skipped_count, 1);
    assert!(rb.skipped[0].reason.contains("edited"));

    // Second rollback is refused cleanly.
    assert!(rollback_import_batch_inner(&h.state, &res.batch_id)
        .await
        .is_err());

    // Rollback itself is undoable: undo the rollback's change batch restores the deleted Beta row.
    let cb_id = rb.change_batch_id.expect("rollback recorded change batch");
    undo_change_batch_inner(&h.state, &h.budget.id, Some(&cb_id))
        .await
        .unwrap();
    let txns_after = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(acct.clone()),
            limit: Some(10),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(txns_after
        .items
        .iter()
        .any(|t| t.txn.raw_payee.contains("Beta")));

    // Undoing original import conflicts on Alpha because Alpha was edited after the import (non-destructive guard).
    let batches = list_import_batches_inner(&h.state, &h.budget.id)
        .await
        .unwrap();
    let orig_cb = batches
        .iter()
        .find(|b| b.label == "Small batch")
        .unwrap()
        .change_batch_id
        .clone()
        .unwrap();
    assert!(
        undo_change_batch_inner(&h.state, &h.budget.id, Some(&orig_cb))
            .await
            .is_err()
    );

    // A clean import (no subsequent edits) is undoable via change batch and marks batch rolled_back.
    let clean = commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: acct.clone(),
            path: None,
            text: Some("Date,Payee,Amount\n2025-03-03,Gamma Clean,-15.00\n".to_string()),
            mapping: mapping_for_preset("generic"),
            import_possible_duplicates: None,
            selected_row_indices: None,
            apply_rules: None,
            label: Some("Clean import".into()),
        },
    )
    .await
    .unwrap();
    undo_change_batch_inner(&h.state, &h.budget.id, clean.change_batch_id.as_deref())
        .await
        .unwrap();
    let batches_after = list_import_batches_inner(&h.state, &h.budget.id)
        .await
        .unwrap();
    assert_eq!(
        batches_after
            .iter()
            .find(|b| b.id == clean.batch_id)
            .unwrap()
            .status,
        "rolled_back"
    );

    let _ = list_change_batches_inner(&h.state, &h.budget.id, 20)
        .await
        .unwrap();
}

#[tokio::test]
async fn rules_validation_priority_dry_run_hash_undo_and_memory() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let checking = make_account(&h, "Checking", "checking").await;
    let cc = make_account(&h, "Visa", "credit_card").await;
    let c1 = make_category(&h, "Rule Cat One", false).await;
    let c2 = make_category(&h, "Rule Cat Two", false).await;
    let income_cat = make_category(&h, "Extra Income", true).await;

    // Unknown field (deny_unknown_fields / whitelist) rejected.
    assert!(create_rule_inner(
        &h.state,
        &CreateRuleInput {
            budget_id: h.budget.id.clone(),
            name: None,
            priority: None,
            conditions: json!({"match": "all", "conditions": [{"field": "amount_minor", "op": "equals", "value": -500}]}),
            actions: json!({"category_id": c1}),
            enabled: None,
            source: None,
        },
    ).await.is_err());

    // Unknown key inside condition object rejected by deny_unknown_fields.
    assert!(create_rule_inner(
        &h.state,
        &CreateRuleInput {
            budget_id: h.budget.id.clone(),
            name: None,
            priority: None,
            conditions: json!({"match": "all", "conditions": [{"field": "payee", "op": "contains", "value": "x", "evil": 1}]}),
            actions: json!({"category_id": c1}),
            enabled: None,
            source: None,
        },
    ).await.is_err());

    // Regex > 200 chars and invalid regex rejected without panic.
    for pat in ["a".repeat(201), "([unclosed".to_string()] {
        assert!(create_rule_inner(
            &h.state,
            &CreateRuleInput {
                budget_id: h.budget.id.clone(),
                name: None,
                priority: None,
                conditions: json!({"match": "all", "conditions": [{"field": "payee", "op": "regex", "value": pat}]}),
                actions: json!({"category_id": c1}),
                enabled: None,
                source: None,
            },
        ).await.is_err());
    }

    // CC payment category cannot be rule target.
    let cc_pay_cat: String = sqlx::query_scalar(
        "SELECT id FROM categories WHERE budget_id = ?1 AND is_credit_card_payment = 1 LIMIT 1",
    )
    .bind(&h.budget.id)
    .fetch_optional(h.state.db.pool())
    .await
    .unwrap()
    .unwrap_or_default();
    if !cc_pay_cat.is_empty() {
        assert!(create_rule_inner(
            &h.state,
            &CreateRuleInput {
                budget_id: h.budget.id.clone(),
                name: None,
                priority: None,
                conditions: json!({"match": "all", "conditions": [{"field": "payee", "op": "contains", "value": "pay"}]}),
                actions: json!({"category_id": cc_pay_cat}),
                enabled: None,
                source: None,
            },
        ).await.is_err());
    }

    // Create two competing rules: priority 10 (r_first -> c1) and priority 20 (r_second -> c2).
    let mk_rule = |name: &str, prio: i64, cat: &str| CreateRuleInput {
        budget_id: h.budget.id.clone(),
        name: Some(name.to_string()),
        priority: Some(prio),
        conditions: json!({"match": "all", "conditions": [{"field": "payee", "op": "contains", "value": "Costco"}]}),
        actions: json!({"category_id": cat}),
        enabled: Some(true),
        source: None,
    };
    let r_first = create_rule_inner(&h.state, &mk_rule("First", 10, &c1))
        .await
        .unwrap();
    let r_second = create_rule_inner(&h.state, &mk_rule("Second", 20, &c2))
        .await
        .unwrap();

    // Also an income rule matching a payee on CC: must never apply income category on CC.
    let income_rule = create_rule_inner(
        &h.state,
        &CreateRuleInput {
            budget_id: h.budget.id.clone(),
            name: Some("Income on CC guard".into()),
            priority: Some(1),
            conditions: json!({"match": "all", "conditions": [{"field": "payee", "op": "contains", "value": "Cashback"}]}),
            actions: json!({"category_id": income_cat}),
            enabled: Some(true),
            source: None,
        },
    )
    .await
    .unwrap();

    let t_cc_costco = add_txn(&h, &cc, "2025-03-05", "Costco Wholesale", -5000).await;
    let t_cash = add_txn(&h, &checking, "2025-03-05", "Costco Wholesale", -5000).await;
    let t_cc_cashback = add_txn(&h, &cc, "2025-03-06", "Cashback Bonus", 1000).await;

    let scope = RuleScopeInput {
        scope: "all_uncategorized".to_string(),
        transaction_ids: None,
    };
    let dry = apply_rules_dry_run_inner(&h.state, &h.budget.id, &scope)
        .await
        .unwrap();
    assert_eq!(dry.matched_count, 2);
    assert!(dry.proposed_changes.len() <= 200);
    assert_eq!(dry.dry_run_hash.len(), 64);

    // Mutate rule priority -> stale dry_run_hash rejected on apply.
    let rules = list_rules_inner(&h.state, &h.budget.id).await.unwrap();
    assert_eq!(
        rules.iter().find(|r| r.id == r_first.id).unwrap().priority,
        10
    );
    reorder_rules_inner(
        &h.state,
        &h.budget.id,
        vec![
            r_second.id.clone(),
            r_first.id.clone(),
            income_rule.id.clone(),
        ],
    )
    .await
    .unwrap();
    assert!(
        apply_rules_inner(&h.state, &h.budget.id, &scope, Some(&dry.dry_run_hash))
            .await
            .is_err()
    );

    // Dry run again and apply with matching hash.
    let t_cash_before_cat: Option<String> =
        sqlx::query_scalar("SELECT category_id FROM transactions WHERE id = ?1")
            .bind(&t_cash)
            .fetch_one(h.state.db.pool())
            .await
            .unwrap();
    let dry2 = apply_rules_dry_run_inner(&h.state, &h.budget.id, &scope)
        .await
        .unwrap();
    let applied = apply_rules_inner(&h.state, &h.budget.id, &scope, Some(&dry2.dry_run_hash))
        .await
        .unwrap();
    assert_eq!(applied.updated_count, 2);
    assert!(applied.change_batch_id.is_some());

    let get_cat = |id: &str| {
        let pool = h.state.db.pool().clone();
        let id = id.to_string();
        async move {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT category_id FROM transactions WHERE id = ?1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };

    assert_eq!(get_cat(&t_cash).await.as_deref(), Some(c2.as_str()));
    assert_eq!(get_cat(&t_cc_costco).await.as_deref(), Some(c2.as_str()));
    assert_ne!(
        get_cat(&t_cc_cashback).await.as_deref(),
        Some(income_cat.as_str()),
        "income rule never applied on credit card"
    );

    // Undo rule apply change batch restores prior category (None for t_cash).
    undo_change_batch_inner(&h.state, &h.budget.id, applied.change_batch_id.as_deref())
        .await
        .unwrap();
    assert_eq!(get_cat(&t_cash).await, t_cash_before_cat);

    // Toggle off r_second: subsequent matching transactions use the next matching rule.

    toggle_rule_inner(&h.state, &r_second.id, false)
        .await
        .unwrap();
    let t_new = add_txn(&h, &checking, "2025-03-07", "Costco Gas", -3000).await;
    let scope_sel = RuleScopeInput {
        scope: "selected_ids".to_string(),
        transaction_ids: Some(vec![t_new.clone()]),
    };
    apply_rules_inner(&h.state, &h.budget.id, &scope_sel, None)
        .await
        .unwrap();
    assert_eq!(get_cat(&t_new).await.as_deref(), Some(c1.as_str()));

    // Merchant memory and create_rule_from_transaction.
    remember_merchant_inner(&h.state, &h.budget.id, "LOCAL BAKERY #99", &c1)
        .await
        .unwrap();
    let mems = list_merchant_memory_inner(&h.state, &h.budget.id)
        .await
        .unwrap();
    assert!(mems
        .iter()
        .any(|m| m.category_id == c1 && m.normalized_payee.contains("bakery")));

    // Import CSV with merchant memory and no rule -> categorized by memory.
    let m_csv = "Date,Payee,Amount\n2025-03-10,LOCAL BAKERY #99,-12.00\n";
    commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: checking.clone(),
            path: None,
            text: Some(m_csv.to_string()),
            mapping: mapping_for_preset("generic"),
            import_possible_duplicates: None,
            selected_row_indices: None,
            apply_rules: Some(true),
            label: None,
        },
    )
    .await
    .unwrap();
    let all = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &TransactionFilter {
            account_id: Some(checking.clone()),
            limit: Some(100),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let bakery = all
        .items
        .iter()
        .find(|t| t.txn.raw_payee.contains("BAKERY"))
        .unwrap();
    assert_eq!(bakery.txn.category_id.as_deref(), Some(c1.as_str()));

    let made_rule = create_rule_from_transaction_inner(&h.state, &bakery.txn.id, Some(c2.clone()))
        .await
        .unwrap();
    assert!(made_rule.conditions_json.contains("LOCAL BAKERY"));

    // Explicitly categorized txn not overwritten by rules unless scope=all (precedence explicit > rules).
    let explicit = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: checking.clone(),
            posted_date: "2025-03-11".into(),
            amount_minor: -1500,
            payee_name: Some("Costco Explicit".into()),
            payee_id: None,
            memo: Some(String::new()),
            category_id: Some(make_category(&h, "Explicit Cat", false).await),
            is_cleared: None,
            source: None,
            review_status: Some("ok".into()),
            splits: None,
        },
    )
    .await
    .unwrap();
    apply_rules_inner(&h.state, &h.budget.id, &scope, None)
        .await
        .unwrap();
    assert_eq!(get_cat(&explicit.id).await, explicit.category_id);
}

#[tokio::test]
async fn csv_exports_and_full_json_roundtrip_preserve_budget_math() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let checking = make_account(&h, "Main Checking", "checking").await;
    let savings = make_account(&h, "Savings", "savings").await;
    let c1 = make_category(&h, "Dining", false).await;
    let c2 = make_category(&h, "Coffee", false).await;
    let _ = make_category(&h, "Extra Income X", true).await;

    // Find default income category.
    let income_cat: String = sqlx::query_scalar(
        "SELECT id FROM categories WHERE budget_id = ?1 AND is_income = 1 LIMIT 1",
    )
    .bind(&h.budget.id)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();

    // Opening balances 0; add salary 5000 -> RTA 5000.
    let _salary = create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: checking.clone(),
            posted_date: "2025-03-01".into(),
            amount_minor: 500000,
            payee_name: Some("Employer".into()),
            payee_id: None,
            memo: Some(String::new()),
            category_id: Some(income_cat.clone()),
            is_cleared: Some(true),
            source: None,
            review_status: Some("ok".into()),
            splits: None,
        },
    )
    .await
    .unwrap();

    // Split transaction: -100 on c1, -50 on c2.
    create_transaction_inner(
        &h.state,
        &CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: checking.clone(),
            posted_date: "2025-03-05".into(),
            amount_minor: -15000,
            payee_name: Some("Superstore Split".into()),
            payee_id: None,
            memo: Some("split receipt".into()),
            category_id: None,
            is_cleared: Some(true),
            source: None,
            review_status: Some("ok".into()),
            splits: Some(vec![
                byok_budget_lib::ledger::models::SplitInput {
                    category_id: Some(c1.clone()),
                    amount_minor: -10000,
                    memo: None,
                },
                byok_budget_lib::ledger::models::SplitInput {
                    category_id: Some(c2.clone()),
                    amount_minor: -5000,
                    memo: None,
                },
            ]),
        },
    )
    .await
    .unwrap();

    // Transfer checking -> savings $1,000.
    byok_budget_lib::commands::ledger::create_transfer_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateTransferInput {
            budget_id: h.budget.id.clone(),
            from_account_id: checking.clone(),
            to_account_id: savings.clone(),
            amount_minor: 100000,
            posted_date: "2025-03-10".into(),
            memo: Some("save".into()),
            category_id: None,
            is_cleared: Some(true),
        },
    )
    .await
    .unwrap();

    set_allocation_inner(&h.state, &h.budget.id, "2025-03", &c1, 80000)
        .await
        .unwrap();

    // Export CSVs.
    let dir = h.tmp.path().join("exports");
    std::fs::create_dir_all(&dir).unwrap();
    let txn_csv = dir.join("txns.csv");
    let alloc_csv = dir.join("alloc.csv");
    let cat_csv = dir.join("cats.csv");
    export_transactions_csv_inner_pub(&h, &txn_csv).await;
    assert_eq!(
        std::fs::metadata(&txn_csv).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let csv_content = std::fs::read_to_string(&txn_csv).unwrap();
    let mut rdr = csv::Reader::from_reader(csv_content.as_bytes());
    let headers: Vec<String> = rdr.headers().unwrap().iter().map(str::to_string).collect();
    for req in [
        "account",
        "date",
        "payee",
        "category",
        "memo",
        "cleared",
        "amount",
        "transfer_id",
    ] {
        assert!(headers.iter().any(|h| h == req), "missing CSV column {req}");
    }
    let records: Vec<csv::StringRecord> = rdr.records().map(|r| r.unwrap()).collect();
    assert_eq!(records.len(), 6); // 2 opening balances + salary + split + 2 transfer legs
    let split_rec = records
        .iter()
        .find(|r| r.iter().any(|f| f == "Superstore Split"))
        .unwrap();
    let cat_idx = headers.iter().position(|h| h == "category").unwrap();
    assert_eq!(&split_rec[cat_idx], "Split");

    {
        let mut tx = h.state.db.pool().begin().await.unwrap();
        let a = export_budget_allocations_csv_tx(
            &mut tx,
            &h.budget.id,
            alloc_csv.to_str().unwrap(),
            Some("2025-03"),
            None,
        )
        .await
        .unwrap();
        let c = export_categories_csv_tx(&mut tx, &h.budget.id, cat_csv.to_str().unwrap())
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(a.row_count > 0);
        assert!(c.row_count > 0);
    }

    // Export full JSON via inner command, preview, then import into a NEW budget in the SAME DB.
    let json_path = dir.join("full.json");
    export_full_json_inner(&h.state, &h.budget.id, json_path.to_str().unwrap())
        .await
        .unwrap();
    let raw_text = std::fs::read_to_string(&json_path).unwrap();
    assert!(!raw_text.contains("\"api_key\"") && !raw_text.contains("secret_store"));
    let preview = import_full_json_preview_inner(json_path.to_str().unwrap())
        .await
        .unwrap();
    assert_eq!(preview.format_version, 1);
    assert_eq!(preview.transaction_count, 6);
    assert_eq!(preview.split_count, 2);

    // Pre-export summary & account balances.
    let before_month = get_budget_month_inner(&h.state, &h.budget.id, "2025-03")
        .await
        .unwrap();
    let before_balances: Vec<(String, i64)> = sqlx::query_as(
        "SELECT a.name, a.starting_balance_minor + COALESCE(SUM(t.amount_minor), 0) FROM accounts a LEFT JOIN transactions t ON t.account_id = a.id WHERE a.budget_id = ?1 GROUP BY a.id ORDER BY a.name",
    )
    .bind(&h.budget.id)
    .fetch_all(h.state.db.pool())
    .await
    .unwrap();

    let imported =
        import_full_json_inner(&h.state, json_path.to_str().unwrap(), Some("Restored Copy"))
            .await
            .unwrap();
    assert_ne!(imported.budget_id, h.budget.id);

    let after_month = get_budget_month_inner(&h.state, &imported.budget_id, "2025-03")
        .await
        .unwrap();
    assert_eq!(before_month.rta_minor, after_month.rta_minor);
    assert_eq!(
        before_month.available_total_minor,
        after_month.available_total_minor
    );
    assert_eq!(
        before_month.budgeted_total_minor,
        after_month.budgeted_total_minor
    );
    assert_eq!(before_month.cash_total_minor, after_month.cash_total_minor);
    assert_eq!(
        before_month.master_identity_ok,
        after_month.master_identity_ok
    );

    let after_balances: Vec<(String, i64)> = sqlx::query_as(
        "SELECT a.name, a.starting_balance_minor + COALESCE(SUM(t.amount_minor), 0) FROM accounts a LEFT JOIN transactions t ON t.account_id = a.id WHERE a.budget_id = ?1 GROUP BY a.id ORDER BY a.name",
    )
    .bind(&imported.budget_id)
    .fetch_all(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(before_balances, after_balances);

    // Every PK must be remapped (zero overlap of transaction/account/category IDs).
    let overlap: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM transactions a JOIN transactions b ON a.id = b.id WHERE a.budget_id != b.budget_id",
    )
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(overlap, 0);

    // Bad format_version rejected.
    let mut bad: Value = serde_json::from_str(&raw_text).unwrap();
    bad["format_version"] = json!(99);
    std::fs::write(dir.join("bad.json"), serde_json::to_vec(&bad).unwrap()).unwrap();
    assert!(
        import_full_json_preview_inner(dir.join("bad.json").to_str().unwrap())
            .await
            .is_err()
    );
}

async fn export_transactions_csv_inner_pub(h: &Harness, path: &Path) {
    let mut tx = h.state.db.pool().begin().await.unwrap();
    export_transactions_csv_tx(&mut tx, &h.budget.id, path.to_str().unwrap())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn encrypted_backup_roundtrip_wrong_password_tamper_header_and_perms() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let checking = make_account(&h, "SecretNamed Checking", "checking").await;
    add_txn(
        &h,
        &checking,
        "2025-04-01",
        "ULTRA_SECRET_MERCHANT_XYZ",
        -4242,
    )
    .await;
    let pass = "correct horse battery staple 42";

    // Short passphrase rejected.
    assert!(create_encrypted_backup(
        &h.state.db,
        "0.1.0-test",
        h.tmp.path().join("short.bbkp").to_str().unwrap(),
        "short"
    )
    .await
    .is_err());

    let bk_path = h.tmp.path().join("my-backup.bbkp");
    let created =
        create_encrypted_backup(&h.state.db, "0.1.0-test", bk_path.to_str().unwrap(), pass)
            .await
            .unwrap();
    assert!(created.size_bytes > 100);
    let bytes = std::fs::read(&bk_path).unwrap();
    assert_eq!(&bytes[..8], BACKUP_MAGIC);
    assert_eq!(
        std::fs::metadata(&bk_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // No plaintext budget name / merchant strings in backup bytes.
    assert!(!find_subslice(&bytes, b"SecretNamed Checking"));
    assert!(!find_subslice(&bytes, b"ULTRA_SECRET_MERCHANT_XYZ"));

    let insp = inspect_encrypted_backup(&h.state.db, bk_path.to_str().unwrap(), pass)
        .await
        .unwrap();
    assert_eq!(insp.budget_names, vec!["Test Budget".to_string()]);
    assert_eq!(insp.budget_count, 1);
    assert_eq!(insp.transaction_count, 2); // opening balance + 1 txn

    // Wrong password: clean error, no temp leftovers.
    let err = inspect_encrypted_backup(
        &h.state.db,
        bk_path.to_str().unwrap(),
        "wrong passphrase altogether",
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains("wrong passphrase")
            || err.to_string().contains("decryption failed")
    );

    // Tampered ciphertext byte -> error.
    let mut tampered = bytes.clone();
    let last = tampered.len() - 20;
    tampered[last] ^= 0x01;
    let t_path = h.tmp.path().join("tampered.bbkp");
    std::fs::write(&t_path, &tampered).unwrap();
    assert!(
        inspect_encrypted_backup(&h.state.db, t_path.to_str().unwrap(), pass)
            .await
            .is_err()
    );

    // Tampered header byte (manifest JSON) -> auth tag fails (AAD).
    let mut tampered_h = bytes.clone();
    tampered_h[20] ^= 0x01;
    let th_path = h.tmp.path().join("tampered_header.bbkp");
    std::fs::write(&th_path, &tampered_h).unwrap();
    assert!(
        inspect_encrypted_backup(&h.state.db, th_path.to_str().unwrap(), pass)
            .await
            .is_err()
    );

    // Bad magic -> specific header error.
    let mut bad_magic = bytes.clone();
    bad_magic[0] = b'X';
    let bm_path = h.tmp.path().join("bad_magic.bbkp");
    std::fs::write(&bm_path, &bad_magic).unwrap();
    let bm_err = inspect_encrypted_backup(&h.state.db, bm_path.to_str().unwrap(), pass)
        .await
        .unwrap_err();
    assert!(bm_err.to_string().to_lowercase().contains("header"));

    // Mutate live DB (add a budget and delete original transactions) then restore.
    let created_b = create_demo_budget(&h.state).await.unwrap();
    assert!(is_demo_settings(&created_b.settings_json));
    sqlx::query("DELETE FROM transactions WHERE budget_id = ?1 AND is_opening_balance = 0")
        .bind(&h.budget.id)
        .execute(h.state.db.pool())
        .await
        .unwrap();

    let restored = restore_encrypted_backup(
        &h.state.db,
        bk_path.to_str().unwrap(),
        pass,
        "replace_current_database",
    )
    .await
    .unwrap();
    assert_eq!(
        restored.restored_budget_names,
        vec!["Test Budget".to_string()]
    );
    assert_eq!(restored.restored_transaction_count, 2);
    assert!(Path::new(&restored.pre_restore_backup_path).exists());
    assert_eq!(
        std::fs::metadata(&restored.pre_restore_backup_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // foreign_keys still ON and pool healthy afterwards; no leftover .bbkp temp dirs.
    let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    assert_eq!(fk, 1);
    let leftover: Vec<String> = std::fs::read_dir(h.state.db.app_data_dir())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(".bbkp-"))
        .collect();
    assert!(leftover.is_empty(), "temp backup dirs leaked: {leftover:?}");
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn demo_budget_created_with_is_demo_and_removed_selectively() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    // Give h.budget a non-demo settings_json (it is real user budget).
    let d1 = create_demo_budget(&h.state).await.unwrap();
    assert_eq!(d1.name, DEMO_BUDGET_NAME);
    assert!(is_demo_settings(&d1.settings_json));
    let _d2 = create_demo_budget(&h.state).await.unwrap();

    // Check 3 named accounts, CC payment category, allocations & overspent dining, Costco split.
    let acct_names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM accounts WHERE budget_id = ?1 ORDER BY sort_order")
            .bind(&d1.id)
            .fetch_all(h.state.db.pool())
            .await
            .unwrap();
    assert_eq!(
        acct_names,
        vec![
            "Everyday Checking",
            "High-Yield Savings",
            "Rewards Credit Card"
        ]
    );

    let cat_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM categories WHERE budget_id = ?1")
        .bind(&d1.id)
        .fetch_one(h.state.db.pool())
        .await
        .unwrap();
    assert!(cat_count >= 15);

    let ccp_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM categories c JOIN accounts a ON a.id = c.account_id WHERE c.budget_id = ?1 AND c.is_credit_card_payment = 1 AND a.name = 'Rewards Credit Card'",
    )
    .bind(&d1.id)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(ccp_count, 1);

    // Costco split exists with 2 splits summing to parent amount.
    let split_parent: (String, i64) = sqlx::query_as(
        "SELECT id, amount_minor FROM transactions WHERE budget_id = ?1 AND raw_payee = 'Costco Wholesale Split' LIMIT 1",
    )
    .bind(&d1.id)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    let sum_splits: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM transaction_splits WHERE transaction_id = ?1",
    )
    .bind(&split_parent.0)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(sum_splits, split_parent.1);

    // Find a month with positive overspent dining (month index 2 from 5 months back).
    let months: Vec<String> = sqlx::query_scalar(
        "SELECT month FROM budget_months WHERE budget_id = ?1 ORDER BY month ASC",
    )
    .bind(&d1.id)
    .fetch_all(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(months.len(), 6);
    let m3 = get_budget_month(h.state.db.pool(), &d1.id, &months[2][..7])
        .await
        .unwrap();
    assert!(
        m3.overspent_total_minor > 0
            || m3
                .categories
                .iter()
                .any(|c| c.name == "Dining Out" && c.activity_minor.abs() > c.budgeted_minor)
    );
    assert!(m3.master_identity_ok);
    assert!(m3.rta_minor >= 0);

    // Remove demo budgets: only demo ones removed, real budget untouched.
    let removed = remove_demo_budgets(&h.state).await.unwrap();
    assert_eq!(removed.removed_count, 2);
    let remaining: Vec<String> = sqlx::query_scalar("SELECT name FROM budgets")
        .fetch_all(h.state.db.pool())
        .await
        .unwrap();
    assert_eq!(remaining, vec!["Test Budget".to_string()]);
}

#[tokio::test]
async fn full_json_backup_roundtrips_ai_columns_and_tolerates_legacy_rows() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let acct = h.acct("checking", "Checking", 100_000, "2026-03-01").await;
    let t = h
        .txn(&acct.id, "2026-03-05", -4321, None, "AI Meta Merchant")
        .await;
    let groc_id = h.cat_id("Groceries").await;
    sqlx::query(
        "UPDATE transactions SET suggested_category_id = ?2, suggested_payee = 'Suggested Payee', ai_confidence = 0.875, ai_dismissed = 1, ai_suggested_at = '2026-03-06T00:00:00Z' WHERE id = ?1",
    )
    .bind(&t.id)
    .bind(&groc_id)
    .execute(h.state.db.pool())
    .await
    .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let p1 = dir.path().join("with_ai.json");
    export_full_json_inner(&h.state, &h.budget.id, p1.to_str().unwrap())
        .await
        .unwrap();
    let imported = import_full_json_inner(&h.state, p1.to_str().unwrap(), Some("AI Copy 1"))
        .await
        .unwrap();
    let row: (Option<String>, Option<String>, Option<f64>, i64, Option<String>) = sqlx::query_as(
        "SELECT t.suggested_category_id, t.suggested_payee, t.ai_confidence, t.ai_dismissed, t.ai_suggested_at FROM transactions t JOIN categories c ON c.id = t.suggested_category_id WHERE t.budget_id = ?1 AND t.raw_payee = 'AI Meta Merchant' AND c.name = 'Groceries'",
    )
    .bind(&imported.budget_id)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(row.1.as_deref(), Some("Suggested Payee"));
    assert_eq!(row.2, Some(0.875));
    assert_eq!(row.3, 1);
    assert_eq!(row.4.as_deref(), Some("2026-03-06T00:00:00Z"));

    // Strip the 5 newer keys to simulate an older export and re-import.
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&p1).unwrap()).unwrap();
    for tx in v.get_mut("transactions").unwrap().as_array_mut().unwrap() {
        let obj = tx.as_object_mut().unwrap();
        for k in [
            "suggested_category_id",
            "suggested_payee",
            "ai_confidence",
            "ai_dismissed",
            "ai_suggested_at",
        ] {
            obj.remove(k);
        }
    }
    let p2 = dir.path().join("legacy_no_ai.json");
    std::fs::write(&p2, serde_json::to_vec(&v).unwrap()).unwrap();
    let imported2 = import_full_json_inner(&h.state, p2.to_str().unwrap(), Some("AI Copy 2"))
        .await
        .unwrap();
    let row2: (Option<String>, Option<String>, Option<f64>, i64, Option<String>) = sqlx::query_as(
        "SELECT suggested_category_id, suggested_payee, ai_confidence, ai_dismissed, ai_suggested_at FROM transactions WHERE budget_id = ?1 AND raw_payee = 'AI Meta Merchant'",
    )
    .bind(&imported2.budget_id)
    .fetch_one(h.state.db.pool())
    .await
    .unwrap();
    assert_eq!(row2, (None, None, None, 0, None));
}

#[tokio::test]
async fn csv_exports_neutralize_formula_cells_and_encrypted_cap_is_512_mib() {
    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();

    // 1. Oversize sparse encrypted file rejected via size cap before decrypt (512 MiB + 1).
    let big_bk = dir.path().join("huge.bbkp");
    let f = std::fs::File::create(&big_bk).unwrap();
    f.set_len(512 * 1024 * 1024 + 1).unwrap();
    drop(f);
    let err = inspect_encrypted_backup(&h.state.db, big_bk.to_str().unwrap(), "passphrase-12345")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("512 MiB"), "{err}");

    // 2. Formula payloads in account/group/category/payee/memo/splits are prefixed with '.
    let group = byok_budget_lib::commands::ledger::create_category_group_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateGroupInput {
            budget_id: h.budget.id.clone(),
            name: "@Group".into(),
            sort_order: Some(99),
        },
    )
    .await
    .unwrap();
    let cat = create_category_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateCategoryInput {
            budget_id: h.budget.id.clone(),
            group_id: group.id.clone(),
            name: "=WeirdCat".into(),
            is_income: Some(false),
            sort_order: Some(1),
        },
    )
    .await
    .unwrap();
    let acct = create_account_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateAccountInput {
            budget_id: h.budget.id.clone(),
            account_type: "checking".into(),
            name: "+Acct".into(),
            mask: None,
            starting_balance_minor: Some(50_000),
            starting_balance_date: Some("2026-03-01".into()),
            include_in_budget: Some(true),
            sort_order: None,
        },
    )
    .await
    .unwrap();
    create_transaction_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: acct.id.clone(),
            posted_date: "2026-03-05".into(),
            amount_minor: -12345,
            payee_name: Some("-cmd".into()),
            payee_id: None,
            memo: Some("\t=SUM(1,2)".into()),
            category_id: Some(cat.id.clone()),
            is_cleared: Some(false),
            source: None,
            review_status: None,
            splits: None,
        },
    )
    .await
    .unwrap();

    set_allocation_inner(&h.state, &h.budget.id, "2026-03", &cat.id, 10_000)
        .await
        .unwrap();
    let tx_csv = dir.path().join("tx.csv");
    let mut tx1 = h.state.db.pool().begin().await.unwrap();
    export_transactions_csv_tx(&mut tx1, &h.budget.id, tx_csv.to_str().unwrap())
        .await
        .unwrap();
    tx1.commit().await.unwrap();
    let raw = std::fs::read_to_string(&tx_csv).unwrap();
    assert!(
        !raw.contains("=WeirdCat") || raw.contains("'=WeirdCat"),
        "{raw}"
    );
    let mut rdr = csv::Reader::from_reader(raw.as_bytes());
    let mut saw_row = false;
    for rec in rdr.records() {
        let r = rec.unwrap();
        if r.get(2) == Some("'-cmd") {
            saw_row = true;
            assert_eq!(r.get(0), Some("'+Acct"));
            assert_eq!(r.get(2), Some("'-cmd"));
            assert_eq!(r.get(3), Some("'=WeirdCat"));
            assert_eq!(r.get(4), Some("'\t=SUM(1,2)"));
            assert_eq!(
                r.get(6),
                Some("-123.45"),
                "numeric amount must not be prefixed: {}",
                &r[6]
            );
        }
    }
    assert!(
        saw_row,
        "exported CSV missing guarded transaction row: {raw}"
    );

    let alloc_csv = dir.path().join("alloc.csv");
    let mut tx2 = h.state.db.pool().begin().await.unwrap();
    export_budget_allocations_csv_tx(
        &mut tx2,
        &h.budget.id,
        alloc_csv.to_str().unwrap(),
        Some("2026-03"),
        None,
    )
    .await
    .unwrap();
    tx2.commit().await.unwrap();
    let alloc_raw = std::fs::read_to_string(&alloc_csv).unwrap();
    assert!(
        alloc_raw.contains(",'@Group,'=WeirdCat,") || alloc_raw.contains("'@Group,'=WeirdCat,"),
        "{alloc_raw}"
    );

    let cat_csv = dir.path().join("cat.csv");
    let mut tx3 = h.state.db.pool().begin().await.unwrap();
    export_categories_csv_tx(&mut tx3, &h.budget.id, cat_csv.to_str().unwrap())
        .await
        .unwrap();
    tx3.commit().await.unwrap();
    let cat_raw = std::fs::read_to_string(&cat_csv).unwrap();
    assert!(cat_raw.contains("'@Group,'=WeirdCat"), "{cat_raw}");
}

#[tokio::test]
async fn migration_0007_indexes_cache_drop_and_coalesced_csv_undo() -> anyhow::Result<()> {
    use crate::common::cat;
    use byok_budget_lib::commands::undo::undo_change_batch_inner;
    use byok_budget_lib::importer::{CommitCsvImportInput, CsvMapping};

    let h = Harness::new("subtract-from-next-month-to-budget")
        .await
        .unwrap();
    assert_eq!(h.state.db.migration_count().await?, 11);
    for tbl in ["budget_month_category_cache", "budget_month_summary_cache"] {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        )
        .bind(tbl)
        .fetch_one(h.state.db.pool())
        .await?;
        assert_eq!(n, 0, "{tbl} should be dropped");
    }
    for idx in [
        "ix_txn_ext",
        "ix_txn_pending_txn",
        "ix_txn_manual_amt",
        "ix_txn_b_date_id_live",
        "ix_txn_b_rev_live",
        "ix_txn_bal_cov",
        "ix_change_batches_budget_rev",
    ] {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
        )
        .bind(idx)
        .fetch_one(h.state.db.pool())
        .await?;
        assert_eq!(n, 1, "index {idx} missing");
    }

    let acct = create_account_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateAccountInput {
            budget_id: h.budget.id.clone(),
            account_type: "checking".into(),
            name: "ImportAcct".into(),
            mask: None,
            starting_balance_minor: Some(0),
            starting_balance_date: Some("2026-05-01".into()),
            include_in_budget: Some(true),
            sort_order: None,
        },
    )
    .await?;

    let csv = "Date,Description,Amount\n2026-05-01,Coffee Shop,-4.50\n2026-05-31,Grocery Mart,-25.00\n2026-05-31,Grocery Mart,-25.00\n2026-06-01,Pharmacy,-12.75\n2026-06-15,Book Store,-20.00\n";
    let mapping = CsvMapping {
        preset_id: Some("generic".into()),
        ..Default::default()
    };
    let preview = preview_csv_text_inner(&h.state, csv, &acct.id, &mapping).await?;
    assert_eq!(preview.new_count, 4);
    assert_eq!(preview.exact_count, 1);

    let committed = commit_csv_import_inner(
        &h.state,
        &CommitCsvImportInput {
            account_id: acct.id.clone(),
            path: None,
            text: Some(csv.into()),
            mapping,
            import_possible_duplicates: None,
            selected_row_indices: None,
            apply_rules: Some(false),
            label: Some("boundary batch".into()),
        },
    )
    .await?;
    assert_eq!(committed.imported_count, 4);

    let cb_id = committed.change_batch_id.clone().unwrap();
    let (inv_json,): (String,) =
        sqlx::query_as("SELECT inverse_json FROM change_batches WHERE id = ?1")
            .bind(&cb_id)
            .fetch_one(h.state.db.pool())
            .await?;
    let ops: serde_json::Value = serde_json::from_str(&inv_json)?;
    let mut create_arrs = 0;
    for op in ops.as_array().unwrap() {
        if op.get("op").and_then(|v| v.as_str()) == Some("createRows")
            && op.get("table").and_then(|v| v.as_str()) == Some("transactions")
        {
            create_arrs += 1;
            assert_eq!(op.get("rows").unwrap().as_array().unwrap().len(), 4);
        }
    }
    assert_eq!(
        create_arrs, 1,
        "expected single coalesced transactions CreateRows op: {inv_json}"
    );

    let groc = h.cat_id("Groceries").await;
    let income_cat: String = sqlx::query_scalar(
        "SELECT id FROM categories WHERE budget_id = ?1 AND is_income = 1 LIMIT 1",
    )
    .bind(&h.budget.id)
    .fetch_one(h.state.db.pool())
    .await?;
    create_transaction_inner(
        &h.state,
        &byok_budget_lib::ledger::models::CreateTransactionInput {
            budget_id: h.budget.id.clone(),
            account_id: acct.id.clone(),
            posted_date: "2026-05-02".into(),
            amount_minor: 100_000,
            payee_name: Some("Paycheck".into()),
            payee_id: None,
            memo: None,
            category_id: Some(income_cat),
            is_cleared: Some(true),
            source: None,
            review_status: None,
            splits: None,
        },
    )
    .await?;
    set_allocation_inner(&h.state, &h.budget.id, "2026-05", &groc, 10_000).await?;
    set_allocation_inner(&h.state, &h.budget.id, "2026-06", &groc, 20_000).await?;
    let m5 = get_budget_month_inner(&h.state, &h.budget.id, "2026-05").await?;
    let m6 = get_budget_month_inner(&h.state, &h.budget.id, "2026-06").await?;
    assert_eq!(cat(&m5, "Groceries").budgeted_minor, 10_000);
    assert_eq!(cat(&m6, "Groceries").budgeted_minor, 20_000);

    undo_change_batch_inner(&h.state, &h.budget.id, Some(&cb_id)).await?;
    let remaining = list_transactions_inner(
        &h.state,
        &h.budget.id,
        &byok_budget_lib::ledger::models::TransactionFilter {
            account_id: Some(acct.id.clone()),
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(
        remaining
            .items
            .iter()
            .filter(|t| t.txn.source == "csv")
            .count(),
        0,
        "all imported csv txns removed after undo: {remaining:?}"
    );
    Ok(())
}
