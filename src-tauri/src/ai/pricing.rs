//! Model price lookup (with prefix fallback) and integer cost estimation in micro-dollars.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ModelPrice {
    pub provider_id: String,
    pub model: String,
    pub input_per_million_micros: i64,
    pub output_per_million_micros: i64,
    pub updated_at: String,
}

pub async fn list_model_prices(
    pool: &SqlitePool,
    provider_id: Option<&str>,
) -> Result<Vec<ModelPrice>, sqlx::Error> {
    match provider_id {
        Some(pid) => {
            sqlx::query_as::<_, ModelPrice>(
                "SELECT provider_id, model, input_per_million_micros, output_per_million_micros, updated_at \
                 FROM model_prices WHERE provider_id = ?1 ORDER BY model ASC",
            )
            .bind(pid)
            .fetch_all(pool)
            .await
        }
        None => {
            sqlx::query_as::<_, ModelPrice>(
                "SELECT provider_id, model, input_per_million_micros, output_per_million_micros, updated_at \
                 FROM model_prices ORDER BY provider_id ASC, model ASC",
            )
            .fetch_all(pool)
            .await
        }
    }
}

pub fn match_model_price_from_rows(
    rows: &[ModelPrice],
    provider_row_id: &str,
    provider_kind: &str,
    model: &str,
) -> Option<(i64, i64)> {
    // Prefer concrete provider_id overrides over kind-wide defaults, then longest prefix.
    for scope_id in [provider_row_id, provider_kind] {
        let mut candidates: Vec<&ModelPrice> = rows
            .iter()
            .filter(|r| r.provider_id == scope_id)
            .filter(|r| {
                model == r.model
                    || model
                        .strip_prefix(&r.model)
                        .is_some_and(|rest| rest.starts_with('-') || rest.starts_with('.'))
            })
            .collect();
        if candidates.is_empty() {
            // Broader prefix fallback (e.g. snapshot aliases without punctuation separator).
            candidates = rows
                .iter()
                .filter(|r| r.provider_id == scope_id && model.starts_with(&r.model))
                .collect();
        }
        candidates.sort_by_key(|r| std::cmp::Reverse(r.model.len()));
        if let Some(best) = candidates.first() {
            return Some((
                best.input_per_million_micros,
                best.output_per_million_micros,
            ));
        }
    }
    None
}

pub async fn lookup_price(
    pool: &SqlitePool,
    provider_row_id: &str,
    provider_kind: &str,
    model: &str,
) -> Result<Option<(i64, i64)>, sqlx::Error> {
    let rows = list_model_prices(pool, None).await?;
    Ok(match_model_price_from_rows(
        &rows,
        provider_row_id,
        provider_kind,
        model,
    ))
}

pub fn estimate_cost_micros(
    input_per_million_micros: i64,
    output_per_million_micros: i64,
    prompt_tokens: u32,
    completion_tokens: u32,
) -> i64 {
    let in_cost = (prompt_tokens as u128) * (input_per_million_micros.max(0) as u128);
    let out_cost = (completion_tokens as u128) * (output_per_million_micros.max(0) as u128);
    let rounded = (in_cost + out_cost + 500_000) / 1_000_000;
    rounded.min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: &str, m: &str, i: i64, o: i64) -> ModelPrice {
        ModelPrice {
            provider_id: pid.into(),
            model: m.into(),
            input_per_million_micros: i,
            output_per_million_micros: o,
            updated_at: "now".into(),
        }
    }

    #[test]
    fn prefix_fallback_and_override_ordering() {
        let rows = vec![
            row("openai", "gpt-4o-mini", 150_000, 600_000),
            row("openai", "gpt-4o", 2_500_000, 10_000_000),
            row("prov-123", "gpt-4o-mini", 100_000, 200_000),
        ];
        assert_eq!(
            match_model_price_from_rows(&rows, "other-prov", "openai", "gpt-4o-mini-2024-07-18"),
            Some((150_000, 600_000))
        );
        assert_eq!(
            match_model_price_from_rows(&rows, "prov-123", "openai", "gpt-4o-mini-2024-07-18"),
            Some((100_000, 200_000))
        );
        assert_eq!(
            estimate_cost_micros(150_000, 600_000, 1_000_000, 1_000_000),
            750_000
        );
    }
}
