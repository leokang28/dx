use crate::{
    application::{
        datasets::DatasetRepository,
        error::{AppError, Result},
        reading::InputRepository,
        replay::JobRepository,
    },
    domain::{
        error::DomainError,
        policy::content_hash,
        replay::{FrozenRun, Job, JobRequest},
    },
    infrastructure::facts::PgStore,
};
use sqlx::{Row, postgres::PgRow};
use uuid::Uuid;

pub(crate) fn decode_job(row: PgRow) -> Result<Job> {
    Ok(Job {
        quality_summary: row.try_get("quality_summary")?,
        id: row.try_get("id")?,
        state: row.try_get("state")?,
        checkpoint: row.try_get::<i32, _>("checkpoint")? as u32,
        tick_count: row.try_get::<i32, _>("tick_count")? as u32,
        attempt_count: row.try_get::<i32, _>("attempt_count")? as u32,
        generation: row.try_get("generation")?,
        deadline_at: row.try_get("deadline_at")?,
        last_error: row.try_get("last_error")?,
        empty_result: row.try_get("empty_result")?,
        frozen: serde_json::from_value(row.try_get("frozen")?).map_err(|_| {
            DomainError::new("invariant_violation", "job", "invalid frozen configuration")
        })?,
    })
}
impl JobRepository for PgStore {
    async fn create_job(&self, request: JobRequest) -> Result<Job> {
        request.validate()?;
        let hash = content_hash(&request)?;
        let existing = sqlx::query("SELECT * FROM replay_job WHERE idempotency_key=$1")
            .bind(&request.idempotency_key)
            .fetch_optional(&self.pool)
            .await?;
        if let Some(row) = existing {
            if row.try_get::<String, _>("request_hash")? != hash {
                return Err(DomainError::new(
                    "idempotency_conflict",
                    "idempotency_key",
                    "same key has different request",
                )
                .into());
            }
            return decode_job(row);
        }
        if request
            .expected_build
            .as_ref()
            .is_some_and(|expected| expected != crate::BUILD_FINGERPRINT)
        {
            return Err(DomainError::new(
                "capability_missing",
                "expected_build",
                "this binary cannot execute that build",
            )
            .into());
        }
        let dataset = self.dataset(request.context.data_version).await?;
        let input = self.load(request.context.clone()).await?;
        let ticks = input.session_grid(request.range_start, request.range_end)?;
        let frozen = FrozenRun {
            request: request.clone(),
            ticks,
            build_fingerprint: crate::BUILD_FINGERPRINT.into(),
            dataset_hash: dataset.content_hash,
        };
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO replay_job(id,idempotency_key,request_hash,request,frozen,dataset_id,tick_count,deadline_at) VALUES($1,$2,$3,$4,$5,$6,$7,clock_timestamp()+make_interval(secs=>$8)) ON CONFLICT(idempotency_key) DO NOTHING")
            .bind(id).bind(&request.idempotency_key).bind(&hash).bind(serde_json::to_value(&request).unwrap()).bind(serde_json::to_value(&frozen).unwrap()).bind(request.context.data_version).bind(frozen.ticks.len() as i32).bind(f64::from(request.retry.total_timeout_seconds)).execute(&self.pool).await?;
        let row = sqlx::query("SELECT * FROM replay_job WHERE idempotency_key=$1")
            .bind(&request.idempotency_key)
            .fetch_one(&self.pool)
            .await?;
        if row.try_get::<String, _>("request_hash")? != hash {
            return Err(DomainError::new(
                "idempotency_conflict",
                "idempotency_key",
                "concurrent request used different content",
            )
            .into());
        }
        decode_job(row)
    }
    async fn job(&self, id: Uuid) -> Result<Job> {
        decode_job(
            sqlx::query("SELECT * FROM replay_job WHERE id=$1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(AppError::NotFound)?,
        )
    }
}
