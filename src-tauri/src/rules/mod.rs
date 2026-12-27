pub mod service;

use regex::RegexBuilder;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;

use crate::ledger::{is_cash_account_type, LedgerError};

pub const MAX_REGEX_CHARS: usize = 200;
pub const MAX_CONDITIONS: usize = 25;

pub const CONDITION_FIELDS: [&str; 5] = ["payee", "raw_payee", "memo", "amount", "account_id"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleConditions {
    #[serde(rename = "match")]
    pub match_mode: String,
    pub conditions: Vec<RuleCondition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleCondition {
    pub field: String,
    pub op: String,
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value2: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleActions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_tag: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark_cleared: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub budget_id: String,
    pub priority: i64,
    pub name: String,
    pub conditions_json: String,
    pub actions_json: String,
    pub enabled: i64,
    pub source: String,
    pub hit_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

pub const RULE_COLS: &str = "id, budget_id, priority, name, conditions_json, actions_json, enabled, source, hit_count, created_at, updated_at";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRuleInput {
    pub budget_id: String,
    pub name: Option<String>,
    pub priority: Option<i64>,
    pub conditions: Value,
    pub actions: Value,
    pub enabled: Option<bool>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRuleInput {
    pub name: Option<String>,
    pub priority: Option<i64>,
    pub conditions: Option<Value>,
    pub actions: Option<Value>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MerchantMemoryRow {
    pub id: String,
    pub budget_id: String,
    pub normalized_payee: String,
    pub category_id: String,
    pub confirmed_count: i64,
    pub last_used_at: String,
    pub created_at: String,
}

/// Parsed & compiled rule ready for fast, panic-free matching.
pub struct CompiledRule {
    pub id: String,
    pub name: String,
    pub priority: i64,
    pub conditions: RuleConditions,
    pub actions: RuleActions,
    /// (index, compiled regex) for regex conditions; invalid patterns are never stored here.
    pub regexes: Vec<(usize, regex::Regex)>,
}

pub fn value_to_string_lossy(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

pub fn amount_value_to_minor(v: &Value) -> Result<i64, LedgerError> {
    let s = value_to_string_lossy(v).replace(['$', ','], "");
    let trimmed = s.trim();
    let dec: Decimal = trimmed
        .parse::<Decimal>()
        .map_err(|_| LedgerError::validation(format!("invalid amount value '{trimmed}'")))?;
    let cents = (dec.abs() * Decimal::from(100))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    cents
        .to_i64()
        .ok_or_else(|| LedgerError::validation("amount value out of range"))
}

pub fn compile_regex(pattern: &str) -> Result<regex::Regex, LedgerError> {
    if pattern.chars().count() > MAX_REGEX_CHARS {
        return Err(LedgerError::validation(format!(
            "regex pattern exceeds {MAX_REGEX_CHARS} character limit"
        )));
    }
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|e| LedgerError::validation(format!("invalid regex '{pattern}': {e}")))
}

pub fn validate_conditions(
    cond: &RuleConditions,
) -> Result<Vec<(usize, regex::Regex)>, LedgerError> {
    if cond.match_mode != "all" && cond.match_mode != "any" {
        return Err(LedgerError::validation(
            "conditions.match must be 'all' or 'any'",
        ));
    }
    if cond.conditions.is_empty() || cond.conditions.len() > MAX_CONDITIONS {
        return Err(LedgerError::validation(format!(
            "conditions must contain between 1 and {MAX_CONDITIONS} items"
        )));
    }
    let mut regexes = Vec::new();
    for (idx, c) in cond.conditions.iter().enumerate() {
        if !CONDITION_FIELDS.contains(&c.field.as_str()) {
            return Err(LedgerError::validation(format!(
                "unknown rule field '{}'",
                c.field
            )));
        }
        match c.field.as_str() {
            "amount" => {
                if !matches!(c.op.as_str(), "gt" | "lt" | "between" | "equals") {
                    return Err(LedgerError::validation(format!(
                        "unsupported op '{}' for amount (use gt, lt, between, equals)",
                        c.op
                    )));
                }
                amount_value_to_minor(&c.value)?;
                if c.op == "between" {
                    let v2 = c
                        .value2
                        .as_ref()
                        .ok_or_else(|| LedgerError::validation("between op requires value2"))?;
                    amount_value_to_minor(v2)?;
                }
            }
            "account_id" => {
                if !matches!(c.op.as_str(), "equals" | "in") {
                    return Err(LedgerError::validation(
                        "account_id conditions support 'equals' or 'in'",
                    ));
                }
                if c.op == "in" {
                    let ok = c.value.is_array()
                        || c.value.as_str().is_some_and(|s| !s.trim().is_empty());
                    if !ok {
                        return Err(LedgerError::validation(
                            "'in' condition value must be an array or non-empty string",
                        ));
                    }
                } else if value_to_string_lossy(&c.value).trim().is_empty() {
                    return Err(LedgerError::validation("condition value must not be empty"));
                }
            }
            _ => {
                if !matches!(
                    c.op.as_str(),
                    "contains" | "equals" | "starts_with" | "regex" | "in"
                ) {
                    return Err(LedgerError::validation(format!(
                        "unsupported op '{}' for text field '{}'",
                        c.op, c.field
                    )));
                }
                if c.op == "regex" {
                    let pat = value_to_string_lossy(&c.value);
                    let re = compile_regex(&pat)?;
                    regexes.push((idx, re));
                } else if c.op == "in" {
                    let ok = c.value.is_array()
                        || c.value.as_str().is_some_and(|s| !s.trim().is_empty());
                    if !ok {
                        return Err(LedgerError::validation(
                            "'in' condition value must be an array or non-empty string",
                        ));
                    }
                } else if value_to_string_lossy(&c.value).trim().is_empty() {
                    return Err(LedgerError::validation("condition value must not be empty"));
                }
            }
        }
    }
    Ok(regexes)
}

pub fn validate_actions(actions: &RuleActions) -> Result<(), LedgerError> {
    let has_cat = actions
        .category_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_payee = actions
        .payee_name
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_memo = actions.memo.is_some();
    let has_cleared = actions.mark_cleared.is_some();
    if !(has_cat || has_payee || has_memo || has_cleared) {
        return Err(LedgerError::validation(
            "rule must specify at least one action (category_id, payee_name, memo, mark_cleared)",
        ));
    }
    if let Some(p) = &actions.payee_name {
        if p.trim().chars().count() > 200 {
            return Err(LedgerError::validation("payee_name action too long"));
        }
    }
    Ok(())
}

/// Subject fields used when evaluating a rule against a transaction (or CSV row).
#[derive(Debug, Clone)]
pub struct RuleSubject {
    pub payee_display: String,
    pub raw_payee: String,
    pub memo: String,
    pub amount_minor: i64,
    pub account_id: String,
    pub account_type: String,
}

fn eval_condition(
    c: &RuleCondition,
    compiled_re: Option<&regex::Regex>,
    subj: &RuleSubject,
) -> bool {
    match c.field.as_str() {
        "payee" | "raw_payee" | "memo" => {
            let hay = match c.field.as_str() {
                "payee" => {
                    if subj.payee_display.trim().is_empty() {
                        &subj.raw_payee
                    } else {
                        &subj.payee_display
                    }
                }
                "raw_payee" => &subj.raw_payee,
                _ => &subj.memo,
            }
            .to_lowercase();
            match c.op.as_str() {
                "contains" => hay.contains(&value_to_string_lossy(&c.value).to_lowercase()),
                "equals" => hay.trim() == value_to_string_lossy(&c.value).trim().to_lowercase(),
                "starts_with" => hay.starts_with(&value_to_string_lossy(&c.value).to_lowercase()),
                "regex" => match compiled_re {
                    Some(re) => re.is_match(&hay),
                    None => compile_regex(&value_to_string_lossy(&c.value))
                        .is_ok_and(|re| re.is_match(&hay)),
                },
                "in" => in_values(&c.value, &hay, true),
                _ => false,
            }
        }
        "amount" => {
            let abs_minor = subj.amount_minor.saturating_abs();
            match c.op.as_str() {
                "gt" => amount_value_to_minor(&c.value).is_ok_and(|v| abs_minor > v),
                "lt" => amount_value_to_minor(&c.value).is_ok_and(|v| abs_minor < v),
                "equals" => amount_value_to_minor(&c.value).is_ok_and(|v| abs_minor == v),
                "between" => match (&c.value2, amount_value_to_minor(&c.value)) {
                    (Some(v2), Ok(lo)) => amount_value_to_minor(v2)
                        .is_ok_and(|hi| abs_minor >= lo.min(hi) && abs_minor <= lo.max(hi)),
                    _ => false,
                },
                _ => false,
            }
        }
        "account_id" => match c.op.as_str() {
            "equals" => subj.account_id == value_to_string_lossy(&c.value),
            "in" => in_values(&c.value, &subj.account_id, false),
            _ => false,
        },
        _ => false,
    }
}

fn in_values(value: &Value, needle: &str, case_insensitive: bool) -> bool {
    let cmp = |item: &str| {
        if case_insensitive {
            item.trim().eq_ignore_ascii_case(needle)
        } else {
            item.trim() == needle
        }
    };
    if let Some(arr) = value.as_array() {
        arr.iter().any(|v| cmp(&value_to_string_lossy(v)))
    } else if let Some(s) = value.as_str() {
        s.split(',').any(cmp)
    } else {
        false
    }
}

pub fn compile_rule(
    id: &str,
    name: &str,
    priority: i64,
    conditions_json: &str,
    actions_json: &str,
) -> Result<CompiledRule, LedgerError> {
    let conditions: RuleConditions = serde_json::from_str(conditions_json)
        .map_err(|e| LedgerError::validation(format!("invalid rule conditions: {e}")))?;
    let actions: RuleActions = serde_json::from_str(actions_json)
        .map_err(|e| LedgerError::validation(format!("invalid rule actions: {e}")))?;
    let regexes = validate_conditions(&conditions)?;
    validate_actions(&actions)?;
    Ok(CompiledRule {
        id: id.to_string(),
        name: name.to_string(),
        priority,
        conditions,
        actions,
        regexes,
    })
}

impl CompiledRule {
    pub fn matches(&self, subj: &RuleSubject) -> bool {
        let results = self
            .conditions
            .conditions
            .iter()
            .enumerate()
            .map(|(idx, c)| {
                let re = self.regexes.iter().find(|(i, _)| *i == idx).map(|(_, r)| r);
                eval_condition(c, re, subj)
            });
        if self.conditions.match_mode == "all" {
            results.into_iter().all(|r| r)
        } else {
            results.into_iter().any(|r| r)
        }
    }
}

/// Check whether rule's category action (if any) is legal on this account type.
pub fn action_compatible_with_account(
    actions: &RuleActions,
    account_type: &str,
    category_flags: Option<(i64, i64)>,
) -> bool {
    // category_flags = (is_income, is_credit_card_payment)
    if let Some(cid) = actions.category_id.as_deref().filter(|s| !s.is_empty()) {
        let _ = cid;
        let Some((is_income, is_ccp)) = category_flags else {
            return false;
        };
        if is_ccp == 1 {
            return false;
        }
        if is_income == 1 && !is_cash_account_type(account_type) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conditions_and_regex_safety() {
        let subj = RuleSubject {
            payee_display: "COSTCO WHSE".into(),
            raw_payee: "COSTCO WHSE #1234".into(),
            memo: "Weekly groceries".into(),
            amount_minor: -8500,
            account_id: "acc1".into(),
            account_type: "checking".into(),
        };
        let c: RuleConditions = serde_json::from_value(json!({
            "match": "all",
            "conditions": [
                {"field": "raw_payee", "op": "contains", "value": "costco"},
                {"field": "amount", "op": "between", "value": 50, "value2": 100}
            ]
        }))
        .unwrap();
        let regexes = validate_conditions(&c).unwrap();
        assert!(regexes.is_empty());
        let cr = CompiledRule {
            id: "r1".into(),
            name: "Costco".into(),
            priority: 1,
            conditions: c,
            actions: RuleActions {
                category_id: Some("cat1".into()),
                ..Default::default()
            },
            regexes,
        };
        assert!(cr.matches(&subj));

        // Bad regex rejected cleanly, never panics
        let bad = json!({"match": "all", "conditions": [{"field": "payee", "op": "regex", "value": "([unclosed"}]});
        let parsed: RuleConditions = serde_json::from_value(bad).unwrap();
        assert!(validate_conditions(&parsed).is_err());

        // Oversize regex rejected
        let long = "a".repeat(201);
        let long_c: RuleConditions = serde_json::from_value(json!({
            "match": "all",
            "conditions": [{"field": "payee", "op": "regex", "value": long}]
        }))
        .unwrap();
        assert!(validate_conditions(&long_c).is_err());

        // Unknown field rejected by serde deny_unknown_fields
        assert!(serde_json::from_value::<RuleCondition>(
            json!({"field": "payee", "op": "equals", "value": "x", "bogus": 1})
        )
        .is_err());
    }

    #[test]
    fn regex_condition_matches_and_in_op() {
        let re = compile_regex("^starbucks.*").unwrap();
        let c = RuleCondition {
            field: "payee".into(),
            op: "regex".into(),
            value: json!("^starbucks.*"),
            value2: None,
        };
        let subj = RuleSubject {
            payee_display: "Starbucks #99".into(),
            raw_payee: "STARBUCKS".into(),
            memo: "".into(),
            amount_minor: -550,
            account_id: "a1".into(),
            account_type: "credit_card".into(),
        };
        assert!(eval_condition(&c, Some(&re), &subj));
    }
}
