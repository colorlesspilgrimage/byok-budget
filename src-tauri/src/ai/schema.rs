//! JSON Schema generation (Draft 2020-12) and strict validation helpers.

use schemars::{r#gen::SchemaSettings, JsonSchema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::AiError;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CategorizationItemOut {
    pub transaction_id: String,
    pub category_id: String,
    pub confidence: f64,
    #[serde(default)]
    pub cleaned_payee: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CategorizationBatchOut {
    pub items: Vec<CategorizationItemOut>,
}

pub fn categorization_schema() -> Value {
    let settings = SchemaSettings::draft2019_09().with(|s| {
        s.definitions_path = "#/$defs/".to_string();
        s.meta_schema = Some("https://json-schema.org/draft/2020-12/schema".to_string());
        s.option_add_null_type = true;
        s.option_nullable = false;
    });
    let gen: SchemaGenerator = settings.into_generator();
    let root = gen.into_root_schema_for::<CategorizationBatchOut>();
    let mut value = serde_json::to_value(root).unwrap_or_else(|_| json!({"type":"object"}));
    // schemars 0.8 emits `"definitions"` map even with `#/$defs/` ref paths; align map key with refs.
    if let Some(obj) = value.as_object_mut() {
        if let Some(defs) = obj.remove("definitions") {
            obj.insert("$defs".to_string(), defs);
        }
    }
    strip_unsupported_schema_keys(&mut value);
    // Ensure every object denies unknown keys (matches #[serde(deny_unknown_fields)]).
    deny_unknown_recursive(&mut value);
    value
}

/// OpenAI `strict: true` requires every property key present in `required` (optional fields are nullable).
pub fn openai_strict_schema(mut schema: Value) -> Value {
    make_strict_schema(&mut schema);
    schema
}

fn deny_unknown_recursive(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("object") {
                map.insert("additionalProperties".to_string(), Value::Bool(false));
            }
            for v in map.values_mut() {
                deny_unknown_recursive(v);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                deny_unknown_recursive(v);
            }
        }
        _ => {}
    }
}

fn strip_unsupported_schema_keys(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("title");
            for v in map.values_mut() {
                strip_unsupported_schema_keys(v);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                strip_unsupported_schema_keys(v);
            }
        }
        _ => {}
    }
}

fn make_strict_schema(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("object") {
                map.insert("additionalProperties".to_string(), Value::Bool(false));
                if let Some(props) = map.get("properties").and_then(Value::as_object) {
                    let mut keys: Vec<String> = props.keys().cloned().collect();
                    keys.sort();
                    map.insert(
                        "required".to_string(),
                        serde_json::to_value(keys).unwrap_or_default(),
                    );
                }
            }
            // Convert Option's anyOf [T, null] cleanly already produced by schemars; also support {type:[T,"null"]}.
            for v in map.values_mut() {
                make_strict_schema(v);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                make_strict_schema(v);
            }
        }
        _ => {}
    }
}

pub fn schema_for_task(task: &str) -> Value {
    match task {
        "probe_ping" => probe_ping_schema(),
        "categorize" | "merchant_clean" => categorization_schema(),
        "budget_plan" => schemars_value_for::<crate::ai::budget_plan::BudgetPlanDraft>(),
        _ => json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "additionalProperties": false,
            "properties": { "items": { "type": "array", "items": { "type": "object" } } },
            "required": ["items"]
        }),
    }
}

pub fn schemars_value_for<T: schemars::JsonSchema>() -> Value {
    let settings = SchemaSettings::draft2019_09().with(|s| {
        s.definitions_path = "#/$defs/".to_string();
        s.meta_schema = Some("https://json-schema.org/draft/2020-12/schema".to_string());
        s.option_add_null_type = true;
        s.option_nullable = false;
    });
    let gen: SchemaGenerator = settings.into_generator();
    let root = gen.into_root_schema_for::<T>();
    let mut value = serde_json::to_value(root).unwrap_or_else(|_| json!({"type":"object"}));
    if let Some(obj) = value.as_object_mut() {
        if let Some(defs) = obj.remove("definitions") {
            obj.insert("$defs".to_string(), defs);
        }
    }
    strip_unsupported_schema_keys(&mut value);
    deny_unknown_recursive(&mut value);
    value
}

pub fn probe_ping_schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": false,
        "properties": { "ok": { "type": "boolean" } },
        "required": ["ok"]
    })
}

pub fn validate_json_against_schema(schema: &Value, instance: &Value) -> Result<(), String> {
    let validator =
        jsonschema::validator_for(schema).map_err(|e| format!("invalid schema: {e}"))?;
    if validator.is_valid(instance) {
        return Ok(());
    }
    let mut details = Vec::new();
    if let Err(first) = validator.validate(instance) {
        details.push(first.to_string());
    }
    details.truncate(3);
    Err(if details.is_empty() {
        "JSON value does not match schema".to_string()
    } else {
        details.join("; ")
    })
}

pub fn extract_balanced_json_object(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text.trim()) {
        if v.is_object() {
            return Some(v);
        }
    }
    // Prefer fenced ```json ... ``` blocks if present.
    let mut search_rest = text;
    while let Some(fence_idx) = search_rest.find("```") {
        let after_open = &search_rest[fence_idx + 3..];
        let content_start = after_open.find('\n').map(|i| i + 1).unwrap_or(0);
        let body_after = &after_open[content_start.min(after_open.len())..];
        if let Some(close_idx) = body_after.find("```") {
            if let Some(v) = longest_balanced_object(&body_after[..close_idx]) {
                return Some(v);
            }
            search_rest = &body_after[close_idx + 3..];
        } else {
            break;
        }
    }
    longest_balanced_object(text)
}

fn longest_balanced_object(text: &str) -> Option<Value> {
    let chars: Vec<char> = text.chars().collect();
    let mut best: Option<(usize, Value)> = None;
    for start in 0..chars.len() {
        if chars[start] != '{' {
            continue;
        }
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        for (offset, ch) in chars[start..].iter().enumerate() {
            let idx = start + offset;
            if in_string {
                if escaped {
                    escaped = false;
                } else if *ch == '\\' {
                    escaped = true;
                } else if *ch == '"' {
                    in_string = false;
                }
                continue;
            }
            match *ch {
                '"' => in_string = true,
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let candidate: String = chars[start..=idx].iter().collect();
                        if let Ok(v) = serde_json::from_str::<Value>(&candidate) {
                            if v.is_object()
                                && best
                                    .as_ref()
                                    .map(|(len, _)| candidate.len() > *len)
                                    .unwrap_or(true)
                            {
                                best = Some((candidate.len(), v));
                            }
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    best.map(|(_, v)| v)
}

pub fn validation_error_detail(err: &AiError) -> String {
    match err {
        AiError::StructuredOutputFailed { detail } => detail.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_is_draft_2020_12_strict_and_validates() {
        let schema = categorization_schema();
        assert_eq!(
            schema.get("$schema").and_then(Value::as_str),
            Some("https://json-schema.org/draft/2020-12/schema")
        );
        assert_eq!(
            schema.get("additionalProperties"),
            Some(&Value::Bool(false))
        );
        let valid = json!({"items":[{"transactionId":"t1","categoryId":"c1","confidence":0.8,"cleanedPayee":null}]});
        assert!(validate_json_against_schema(&schema, &valid).is_ok());
        let unknown = json!({"items":[],"extra":1});
        assert!(validate_json_against_schema(&schema, &unknown).is_err());
        let missing_opt =
            json!({"items":[{"transactionId":"t1","categoryId":"c1","confidence":0.8}]});
        assert!(validate_json_against_schema(&schema, &missing_opt).is_ok());
        assert!(validate_json_against_schema(&openai_strict_schema(schema), &missing_opt).is_err());
    }

    #[test]
    fn balanced_braces_ignore_string_literals_and_prose() {
        let text = r#"Here is the result (use {"x":1} shape):
```json
{"items":[{"transactionId":"a}b{c","categoryId":"cat","confidence":0.9,"cleanedPayee":"{Store} {Open}"}],"note":"brace } inside string"}
```
Thanks!"#;
        let v = extract_balanced_json_object(text).expect("balanced object");
        assert_eq!(v["items"][0]["transactionId"], "a}b{c");
        assert_eq!(v["note"], "brace } inside string");
    }
}
