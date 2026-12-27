//! Persistent SQLite-backed AI job queue with interactive/background lanes,
//! chunked self-rescheduling background jobs, per-provider semaphores, circuit breakers,
//! bounded retries, cancellation, and startup stale-job recovery.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, SqlitePool};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::ai::categorize::{
    execute_categorization, fetch_candidates, resolve_categorize_target, CategorizeRunOptions,
    CategorizeSummary, GatewayExecContext,
};
use crate::ai::store::{load_settings, AiProviderRow};
use crate::ai::{AiError, InferenceGateway};
use crate::ledger::{new_id, now_iso};
use crate::secrets::SecretStore;

pub const LANE_INTERACTIVE: &str = "interactive";
pub const LANE_BACKGROUND: &str = "background";
pub const JOB_KIND_CATEGORIZE: &str = "ai_categorize";
const MAX_INTERACTIVE_RUNNING: usize = 4;
const MAX_BACKGROUND_RUNNING: usize = 2;
const CIRCUIT_FAILURE_THRESHOLD: u32 = 3;
const CIRCUIT_OPEN_SECS: u64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct JobRow {
    pub id: String,
    pub budget_id: Option<String>,
    pub kind: String,
    pub lane: String,
    pub status: String,
    pub payload_json: String,
    pub result_json: Option<String>,
    pub progress_done: i64,
    pub progress_total: i64,
    pub attempts: i64,
    pub max_attempts: i64,
    pub run_after: String,
    pub last_error: Option<String>,
    pub cancel_requested: i64,
    pub created_at: String,
    pub updated_at: String,
}

const JOB_COLS: &str = "id, budget_id, kind, lane, status, payload_json, result_json, progress_done, progress_total, attempts, max_attempts, run_after, last_error, cancel_requested, created_at, updated_at";

struct CircuitState {
    consecutive_failures: u32,
    open_until: Option<Instant>,
}

pub struct JobRunnerInner {
    pool: SqlitePool,
    secrets: Arc<dyn SecretStore>,
    gateway_override: Option<Arc<dyn InferenceGateway>>,
    notify: Arc<Notify>,
    shutdown: CancellationToken,
    cancel_tokens: Mutex<HashMap<String, CancellationToken>>,
    active_ids: Mutex<HashSet<String>>,
    semaphores: Mutex<HashMap<String, Arc<Semaphore>>>,
    circuits: Mutex<HashMap<String, CircuitState>>,
}

#[derive(Clone)]
pub struct JobRunner {
    inner: Arc<JobRunnerInner>,
}

impl Drop for JobRunnerInner {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.notify.notify_waiters();
    }
}

pub async fn recover_stale_jobs(pool: &SqlitePool) -> Result<u64, sqlx::Error> {
    let now = now_iso();
    let res = sqlx::query(
        "UPDATE jobs SET status = 'queued', updated_at = ?1 WHERE status = 'running' AND cancel_requested = 0",
    )
    .bind(&now)
    .execute(pool)
    .await?;
    sqlx::query(
        "UPDATE jobs SET status = 'cancelled', updated_at = ?1 WHERE status = 'running' AND cancel_requested = 1",
    )
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
}

impl JobRunner {
    pub fn new(pool: SqlitePool, secrets: Arc<dyn SecretStore>) -> Self {
        Self::build(pool, secrets, None)
    }

    pub fn new_with_gateway(
        pool: SqlitePool,
        secrets: Arc<dyn SecretStore>,
        gateway: Arc<dyn InferenceGateway>,
    ) -> Self {
        Self::build(pool, secrets, Some(gateway))
    }

    fn build(
        pool: SqlitePool,
        secrets: Arc<dyn SecretStore>,
        gateway_override: Option<Arc<dyn InferenceGateway>>,
    ) -> Self {
        let runner = Self {
            inner: Arc::new(JobRunnerInner {
                pool,
                secrets,
                gateway_override,
                notify: Arc::new(Notify::new()),
                shutdown: CancellationToken::new(),
                cancel_tokens: Mutex::new(HashMap::new()),
                active_ids: Mutex::new(HashSet::new()),
                semaphores: Mutex::new(HashMap::new()),
                circuits: Mutex::new(HashMap::new()),
            }),
        };
        runner.spawn_dispatcher();
        runner
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.inner.pool
    }

    /// Acquire a shared per-provider concurrency permit for interactive AI work (chat / budget plan).
    /// Shares the exact semaphore map used by background job batches so local model concurrency=1 is
    /// respected, while background jobs release permits between batches (bounded one-batch wait).
    pub async fn acquire_interactive_permit(
        &self,
        provider_id: &str,
        model: &str,
        is_local: bool,
        token: &CancellationToken,
    ) -> Result<OwnedSemaphorePermit, AiError> {
        acquire_permit_and_check_circuit(&self.inner, provider_id, model, is_local, token).await
    }

    pub fn wake(&self) {
        self.inner.notify.notify_waiters();
    }

    pub fn shutdown(&self) {
        self.inner.shutdown.cancel();
        self.inner.notify.notify_waiters();
    }

    pub async fn enqueue(
        &self,
        kind: &str,
        budget_id: Option<&str>,
        lane: &str,
        payload: Value,
    ) -> Result<JobRow, AiError> {
        let lane = normalize_lane(lane)?;
        let now = now_iso();
        let id = new_id();
        sqlx::query(
            "INSERT INTO jobs (id, budget_id, kind, lane, status, payload_json, progress_done, progress_total, \
             attempts, max_attempts, run_after, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, 'queued', ?5, 0, 0, 0, 2, ?6, ?7, ?7)",
        )
        .bind(&id)
        .bind(budget_id)
        .bind(kind)
        .bind(lane)
        .bind(payload.to_string())
        .bind(&now)
        .bind(&now)
        .execute(&self.inner.pool)
        .await?;
        self.wake();
        get_job(&self.inner.pool, &id).await
    }

    pub async fn cancel(&self, job_id: &str) -> Result<JobRow, AiError> {
        let now = now_iso();
        sqlx::query(
            "UPDATE jobs SET cancel_requested = 1, \
             status = CASE WHEN status = 'queued' THEN 'cancelled' ELSE status END, updated_at = ?1 \
             WHERE id = ?2 AND status IN ('queued', 'running')",
        )
        .bind(&now)
        .bind(job_id)
        .execute(&self.inner.pool)
        .await?;
        if let Some(tok) = self
            .inner
            .cancel_tokens
            .lock()
            .ok()
            .and_then(|m| m.get(job_id).cloned())
        {
            tok.cancel();
        }
        self.wake();
        get_job(&self.inner.pool, job_id).await
    }

    fn spawn_dispatcher(&self) {
        let weak: Weak<JobRunnerInner> = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                if inner.shutdown.is_cancelled() {
                    break;
                }
                let notify = Arc::clone(&inner.notify);
                let shutdown = inner.shutdown.clone();
                drop(inner);

                tokio::select! {
                    _ = shutdown.cancelled() => break,
                    _ = notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(2_000)) => {}
                }

                let Some(inner) = weak.upgrade() else {
                    break;
                };
                if let Err(e) = dispatch_once(&inner).await {
                    tracing::warn!(error = %e, "job dispatcher tick failed");
                }
            }
        });
    }
}

fn normalize_lane(lane: &str) -> Result<&'static str, AiError> {
    match lane {
        "interactive" => Ok(LANE_INTERACTIVE),
        "background" | "" => Ok(LANE_BACKGROUND),
        other => Err(AiError::Config(format!("invalid job lane '{other}'"))),
    }
}

async fn claim_and_spawn(inner: &Arc<JobRunnerInner>, job_id: &str, lane: &str) -> bool {
    {
        let Ok(active) = inner.active_ids.lock() else {
            return false;
        };
        if active.contains(job_id) {
            return false;
        }
    }
    let max_running = if lane == LANE_INTERACTIVE {
        MAX_INTERACTIVE_RUNNING
    } else {
        MAX_BACKGROUND_RUNNING
    };
    if count_runner_lane_active(inner, lane).await >= max_running {
        return false;
    }
    {
        let Ok(mut active) = inner.active_ids.lock() else {
            return false;
        };
        if !active.insert(job_id.to_string()) {
            return false;
        }
    }

    let inner_c = Arc::clone(inner);
    let jid = job_id.to_string();
    tokio::spawn(async move {
        run_claimed_job(&inner_c, &jid).await;
        if let Ok(mut active) = inner_c.active_ids.lock() {
            active.remove(&jid);
        }
    });
    true
}

async fn count_runner_lane_active(inner: &Arc<JobRunnerInner>, lane: &str) -> usize {
    let ids: Vec<String> = inner
        .active_ids
        .lock()
        .map(|s| s.iter().cloned().collect())
        .unwrap_or_default();
    if ids.is_empty() {
        return 0;
    }
    let placeholders = (1..=ids.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT COUNT(*) FROM jobs WHERE status = 'running' AND lane = ?{} AND id IN ({placeholders})",
        ids.len() + 1
    );
    let mut q = sqlx::query_scalar::<_, i64>(&sql);
    for id in &ids {
        q = q.bind(id);
    }
    let n = q.bind(lane).fetch_one(&inner.pool).await.unwrap_or(0);
    n.max(0) as usize
}

async fn dispatch_once(inner: &Arc<JobRunnerInner>) -> Result<(), AiError> {
    // 1. Strict lane priority: interactive jobs first.
    let interactive_rows = sqlx::query_as::<_, JobRow>(&format!(
        "SELECT {JOB_COLS} FROM jobs WHERE status = 'queued' AND lane = 'interactive' AND cancel_requested = 0 AND run_after <= ?1 ORDER BY created_at ASC LIMIT 32"
    ))
    .bind(now_iso())
    .fetch_all(&inner.pool)
    .await?;
    for job in interactive_rows {
        if inner.shutdown.is_cancelled() {
            return Ok(());
        }
        claim_and_spawn(inner, &job.id, LANE_INTERACTIVE).await;
    }

    // Only dispatch background work if no interactive job is queued right now.
    let interactive_queued: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs WHERE status = 'queued' AND lane = 'interactive' AND cancel_requested = 0 AND run_after <= ?1",
    )
    .bind(now_iso())
    .fetch_one(&inner.pool)
    .await?;
    if interactive_queued > 0 {
        return Ok(());
    }

    // 2. Background jobs (<=2 concurrent).
    let bg_rows = sqlx::query_as::<_, JobRow>(&format!(
        "SELECT {JOB_COLS} FROM jobs WHERE status = 'queued' AND lane = 'background' AND cancel_requested = 0 AND run_after <= ?1 ORDER BY created_at ASC LIMIT 8"
    ))
    .bind(now_iso())
    .fetch_all(&inner.pool)
    .await?;
    for job in bg_rows {
        if count_runner_lane_active(inner, LANE_BACKGROUND).await >= MAX_BACKGROUND_RUNNING {
            break;
        }
        claim_and_spawn(inner, &job.id, LANE_BACKGROUND).await;
    }
    Ok(())
}

pub async fn get_job(pool: &SqlitePool, job_id: &str) -> Result<JobRow, AiError> {
    sqlx::query_as::<_, JobRow>(&format!("SELECT {JOB_COLS} FROM jobs WHERE id = ?1"))
        .bind(job_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AiError::Config(format!("job {job_id} not found")))
}

pub async fn list_jobs(
    pool: &SqlitePool,
    budget_id: Option<&str>,
    limit: i64,
) -> Result<Vec<JobRow>, AiError> {
    let limit = limit.clamp(1, 500);
    match budget_id {
        Some(bid) => Ok(sqlx::query_as::<_, JobRow>(&format!(
            "SELECT {JOB_COLS} FROM jobs WHERE budget_id = ?1 ORDER BY created_at DESC LIMIT ?2"
        ))
        .bind(bid)
        .bind(limit)
        .fetch_all(pool)
        .await?),
        None => Ok(sqlx::query_as::<_, JobRow>(&format!(
            "SELECT {JOB_COLS} FROM jobs ORDER BY created_at DESC LIMIT ?1"
        ))
        .bind(limit)
        .fetch_all(pool)
        .await?),
    }
}

async fn run_claimed_job(inner: &Arc<JobRunnerInner>, job_id: &str) {
    let now = now_iso();
    let claimed = sqlx::query(
        "UPDATE jobs SET status = 'running', attempts = attempts + 1, updated_at = ?1 \
         WHERE id = ?2 AND status = 'queued' AND cancel_requested = 0",
    )
    .bind(&now)
    .bind(job_id)
    .execute(&inner.pool)
    .await;
    match claimed {
        Ok(r) if r.rows_affected() == 1 => {}
        _ => return,
    }

    let job = match get_job(&inner.pool, job_id).await {
        Ok(j) => j,
        Err(_) => return,
    };

    let token = CancellationToken::new();
    if let Ok(mut m) = inner.cancel_tokens.lock() {
        m.insert(job_id.to_string(), token.clone());
    }
    let (watch_stop_tx, mut watch_stop_rx) = tokio::sync::oneshot::channel::<()>();
    {
        let pool = inner.pool.clone();
        let jid = job_id.to_string();
        let tok = token.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut watch_stop_rx => break,
                    _ = tokio::time::sleep(Duration::from_millis(2_000)) => {
                        let flag: Option<i64> = sqlx::query_scalar("SELECT cancel_requested FROM jobs WHERE id = ?1")
                            .bind(&jid)
                            .fetch_optional(&pool)
                            .await
                            .ok()
                            .flatten();
                        if flag.unwrap_or(0) != 0 {
                            tok.cancel();
                            break;
                        }
                    }
                }
            }
        });
    }

    let exec_result = execute_job(inner, &job, token.clone()).await;
    let _ = watch_stop_tx.send(());
    if let Ok(mut m) = inner.cancel_tokens.lock() {
        m.remove(job_id);
    }

    let finished_at = now_iso();
    let cancel_in_db: bool =
        sqlx::query_scalar::<_, i64>("SELECT cancel_requested FROM jobs WHERE id = ?1")
            .bind(job_id)
            .fetch_one(&inner.pool)
            .await
            .unwrap_or(0)
            != 0;

    match exec_result {
        Ok(_outcome) if token.is_cancelled() || cancel_in_db => {
            sqlx::query("UPDATE jobs SET status = 'cancelled', updated_at = ?1 WHERE id = ?2")
                .bind(&finished_at)
                .bind(job_id)
                .execute(&inner.pool)
                .await
                .ok();
        }
        Ok(outcome) if outcome.requeue => {
            sqlx::query(
                "UPDATE jobs SET status = 'queued', payload_json = ?1, result_json = ?2, progress_done = ?3, progress_total = ?4, run_after = ?5, updated_at = ?5 WHERE id = ?6 AND cancel_requested = 0",
            )
            .bind(&outcome.payload_json)
            .bind(outcome.result_json.to_string())
            .bind(outcome.progress_done)
            .bind(outcome.progress_total)
            .bind(&finished_at)
            .bind(job_id)
            .execute(&inner.pool)
            .await
            .ok();
            // Yield to any interactive jobs that queued during the background chunk.
            tokio::task::yield_now().await;
            inner.notify.notify_waiters();
        }
        Ok(outcome) => {
            sqlx::query(
                "UPDATE jobs SET status = 'succeeded', result_json = ?1, progress_done = ?2, progress_total = ?3, updated_at = ?4 WHERE id = ?5",
            )
            .bind(outcome.result_json.to_string())
            .bind(outcome.progress_done)
            .bind(outcome.progress_total)
            .bind(&finished_at)
            .bind(job_id)
            .execute(&inner.pool)
            .await
            .ok();
        }
        Err(e) if token.is_cancelled() || cancel_in_db || matches!(e, AiError::Cancelled) => {
            sqlx::query("UPDATE jobs SET status = 'cancelled', updated_at = ?1 WHERE id = ?2")
                .bind(&finished_at)
                .bind(job_id)
                .execute(&inner.pool)
                .await
                .ok();
        }
        Err(AiError::CircuitOpen { retry_after_secs }) => {
            let retry_at = (chrono::Utc::now()
                + chrono::Duration::seconds(retry_after_secs as i64))
            .to_rfc3339();
            sqlx::query(
                "UPDATE jobs SET status = 'queued', run_after = ?1, last_error = 'circuit breaker open', updated_at = ?2 WHERE id = ?3",
            )
            .bind(retry_at)
            .bind(&finished_at)
            .bind(job_id)
            .execute(&inner.pool)
            .await
            .ok();
        }
        Err(e) if e.is_transient() && job.attempts < job.max_attempts => {
            let backoff_secs = (job.attempts.max(1) as u64) * 2;
            let retry_at =
                (chrono::Utc::now() + chrono::Duration::seconds(backoff_secs as i64)).to_rfc3339();
            sqlx::query(
                "UPDATE jobs SET status = 'queued', run_after = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4",
            )
            .bind(retry_at)
            .bind(sanitize_job_error(&e))
            .bind(&finished_at)
            .bind(job_id)
            .execute(&inner.pool)
            .await
            .ok();
            inner.notify.notify_waiters();
        }
        Err(e) => {
            sqlx::query(
                "UPDATE jobs SET status = 'failed', last_error = ?1, updated_at = ?2 WHERE id = ?3",
            )
            .bind(sanitize_job_error(&e))
            .bind(&finished_at)
            .bind(job_id)
            .execute(&inner.pool)
            .await
            .ok();
        }
    }
}

fn sanitize_job_error(e: &AiError) -> String {
    let s = match e {
        AiError::Http { status, detail } => format!("HTTP {status}: {detail}"),
        other => other.to_string(),
    };
    s.chars().take(400).collect()
}

struct JobOutcome {
    requeue: bool,
    payload_json: String,
    progress_done: i64,
    progress_total: i64,
    result_json: Value,
}

async fn execute_job(
    inner: &Arc<JobRunnerInner>,
    job: &JobRow,
    token: CancellationToken,
) -> Result<JobOutcome, AiError> {
    if token.is_cancelled() || job.cancel_requested != 0 {
        return Err(AiError::Cancelled);
    }
    match job.kind.as_str() {
        JOB_KIND_CATEGORIZE => {
            let budget_id = job
                .budget_id
                .clone()
                .ok_or_else(|| AiError::Config("categorize job missing budget_id".into()))?;
            let mut payload: Value =
                serde_json::from_str(&job.payload_json).unwrap_or_else(|_| json!({}));
            let settings = load_settings(&inner.pool).await?;
            if !settings.enabled {
                return Err(AiError::Disabled);
            }

            let target = resolve_categorize_target(&inner.pool).await?;
            let (provider_id, model, kind, is_local) = match target {
                Some(t) => t,
                None if inner.gateway_override.is_some() => {
                    let prow = sqlx::query_as::<_, AiProviderRow>(
                        "SELECT id, kind, name, base_url, allow_private_network, context_window, key_last4, capabilities_json, probed_at, created_at, updated_at FROM ai_providers ORDER BY created_at ASC LIMIT 1",
                    )
                    .fetch_optional(&inner.pool)
                    .await?;
                    match prow {
                        Some(p) => {
                            let ep = crate::ai::ssrf::validate_llm_base_url_with_options(
                                &p.base_url,
                                p.allow_private_network != 0,
                                settings.local_only_mode,
                            )
                            .await?;
                            (
                                p.id,
                                inner
                                    .gateway_override
                                    .as_ref()
                                    .map(|g| g.model().to_string())
                                    .unwrap_or_else(|| "mock".into()),
                                p.kind,
                                ep.is_local,
                            )
                        }
                        None => (
                            "mock-local".to_string(),
                            inner
                                .gateway_override
                                .as_ref()
                                .map(|g| g.model().to_string())
                                .unwrap_or_else(|| "mock".into()),
                            "openai_compatible".to_string(),
                            true,
                        ),
                    }
                }
                None => {
                    return Err(AiError::Config(
                        "no model routed for categorize task".into(),
                    ))
                }
            };

            let _permit =
                acquire_permit_and_check_circuit(inner, &provider_id, &model, is_local, &token)
                    .await?;

            let opts: CategorizeRunOptions =
                serde_json::from_value(payload.clone()).unwrap_or_default();

            if job.lane == LANE_INTERACTIVE {
                let summary = run_categorize_with_ctx(
                    inner,
                    &provider_id,
                    &model,
                    &kind,
                    is_local,
                    &budget_id,
                    &opts,
                    &token,
                    &job.id,
                )
                .await?;
                let result_json = serde_json::to_value(&summary).unwrap_or_else(|_| json!({}));
                let progress_total = summary.candidate_count.max(summary.processed_count);
                return Ok(JobOutcome {
                    requeue: false,
                    payload_json: payload.to_string(),
                    progress_done: summary.processed_count,
                    progress_total,
                    result_json,
                });
            }

            // Background lane: one batch per execution, then self-reschedule so interactive work runs first.
            let ids: Vec<String> = match payload
                .get("candidateIds")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
            {
                Some(ids) => ids,
                None => fetch_candidates(
                    &inner.pool,
                    &budget_id,
                    &provider_id,
                    opts.transaction_ids.as_deref(),
                    opts.limit.unwrap_or(200).clamp(1, 20_000),
                )
                .await?
                .into_iter()
                .map(|r| r.id)
                .collect(),
            };
            let total = ids.len() as i64;
            let cursor = payload
                .get("cursor")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0)
                .min(total);
            let chunk = opts.batch_size.unwrap_or(25).clamp(1, 25);
            let end = (cursor + chunk).min(total);

            let mut summary = if cursor < total {
                let mut sub_opts = opts.clone();
                sub_opts.transaction_ids = Some(ids[cursor as usize..end as usize].to_vec());
                sub_opts.limit = Some(chunk);
                run_categorize_with_ctx(
                    inner,
                    &provider_id,
                    &model,
                    &kind,
                    is_local,
                    &budget_id,
                    &sub_opts,
                    &token,
                    &job.id,
                )
                .await?
            } else {
                CategorizeSummary::default()
            };

            // Merge with prior chunk stats persisted in jobs.result_json for cumulative job result.
            if let Some(prev) = job
                .result_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<CategorizeSummary>(s).ok())
            {
                summary.merge(&prev);
                summary.candidate_count = total;
            }

            payload["candidateIds"] = json!(ids);
            payload["cursor"] = json!(end);
            let requeue = end < total && !summary.cancelled && !summary.cost_cap_reached;
            let progress_done = if requeue { end } else { total };
            let result_json = serde_json::to_value(&summary).unwrap_or_else(|_| json!({}));
            Ok(JobOutcome {
                requeue,
                payload_json: payload.to_string(),
                progress_done,
                progress_total: total,
                result_json,
            })
        }
        other => Err(AiError::Config(format!("unsupported job kind '{other}'"))),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_categorize_with_ctx(
    inner: &Arc<JobRunnerInner>,
    provider_id: &str,
    model: &str,
    kind: &str,
    is_local: bool,
    budget_id: &str,
    opts: &CategorizeRunOptions,
    token: &CancellationToken,
    job_id: &str,
) -> Result<CategorizeSummary, AiError> {
    let ctx = GatewayExecContext {
        pool: &inner.pool,
        secrets: inner.secrets.as_ref(),
        gateway_override: inner.gateway_override.clone(),
        provider_id,
        model,
        provider_kind: kind,
        is_local,
    };
    let pool = inner.pool.clone();
    let jid = job_id.to_string();
    let token_c = token.clone();
    let on_progress = move |done: i64, total: i64| {
        let pool = pool.clone();
        let jid = jid.clone();
        let token = token_c.clone();
        Box::pin(async move {
            if token.is_cancelled() {
                return;
            }
            sqlx::query("UPDATE jobs SET progress_done = ?1, progress_total = ?2, updated_at = ?3 WHERE id = ?4 AND status = 'running'")
                .bind(done)
                .bind(total)
                .bind(now_iso())
                .bind(jid)
                .execute(&pool)
                .await
                .ok();
        }) as futures::future::BoxFuture<'_, ()>
    };
    let res = execute_categorization(&ctx, budget_id, opts, token.clone(), &on_progress).await?;
    let failed_hard =
        !res.errors.is_empty() && res.suggested_count == 0 && res.auto_applied_count == 0;
    record_circuit_outcome(inner, provider_id, !failed_hard);
    Ok(res)
}

fn record_circuit_outcome(inner: &Arc<JobRunnerInner>, provider_id: &str, success: bool) {
    if let Ok(mut circuits) = inner.circuits.lock() {
        let entry = circuits
            .entry(provider_id.to_string())
            .or_insert(CircuitState {
                consecutive_failures: 0,
                open_until: None,
            });
        if success {
            entry.consecutive_failures = 0;
            entry.open_until = None;
        } else {
            entry.consecutive_failures += 1;
            if entry.consecutive_failures >= CIRCUIT_FAILURE_THRESHOLD {
                entry.open_until = Some(Instant::now() + Duration::from_secs(CIRCUIT_OPEN_SECS));
            }
        }
    }
}

async fn acquire_permit_and_check_circuit(
    inner: &Arc<JobRunnerInner>,
    provider_id: &str,
    model: &str,
    is_local: bool,
    token: &CancellationToken,
) -> Result<OwnedSemaphorePermit, AiError> {
    let settings = load_settings(&inner.pool).await?;
    let key = format!("{provider_id}:{model}");
    let sem = {
        let mut map = inner
            .semaphores
            .lock()
            .map_err(|_| AiError::Config("semaphore map poisoned".into()))?;
        map.entry(key)
            .or_insert_with(|| {
                let n = if is_local {
                    settings.default_max_concurrency_local.clamp(1, 32)
                } else {
                    settings.default_max_concurrency_cloud.clamp(1, 64)
                } as usize;
                Arc::new(Semaphore::new(n))
            })
            .clone()
    };

    if let Ok(mut circuits) = inner.circuits.lock() {
        if let Some(st) = circuits.get_mut(provider_id) {
            if let Some(until) = st.open_until {
                let now = Instant::now();
                if until > now {
                    let retry_after = until.duration_since(now).as_secs().max(1);
                    return Err(AiError::CircuitOpen {
                        retry_after_secs: retry_after,
                    });
                }
                st.open_until = None;
            }
        }
    }

    let permit = tokio::select! {
        _ = token.cancelled() => return Err(AiError::Cancelled),
        p = sem.acquire_owned() => p.map_err(|_| AiError::Cancelled)?,
    };

    if let Ok(circuits) = inner.circuits.lock() {
        if let Some(st) = circuits.get(provider_id) {
            if let Some(until) = st.open_until {
                if until > Instant::now() {
                    let retry_after = until.duration_since(Instant::now()).as_secs().max(1);
                    return Err(AiError::CircuitOpen {
                        retry_after_secs: retry_after,
                    });
                }
            }
        }
    }
    Ok(permit)
}

pub async fn enqueue_categorize_job(
    runner: &JobRunner,
    budget_id: &str,
    opts: &CategorizeRunOptions,
) -> Result<JobRow, AiError> {
    let lane = opts.lane.as_deref().unwrap_or(LANE_INTERACTIVE);
    runner
        .enqueue(
            JOB_KIND_CATEGORIZE,
            Some(budget_id),
            lane,
            serde_json::to_value(opts).unwrap_or_else(|_| json!({})),
        )
        .await
}
