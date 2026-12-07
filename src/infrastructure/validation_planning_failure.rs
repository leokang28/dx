//! Size-admitted physical original readers; never convert storage or validation errors to failure.
use super::{facts::PgStore, research_batch_reads::limits};
use crate::{
    application::{
        comparison_runs::ComparisonRepository,
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        research_runs::ResearchRepository,
        validation_planning_failure::{
            FailureBinding, ValidationFailedChildKind as Kind, ValidationFailureCheck,
            ValidationFailureQuery, ValidationPlanningFailure, ValidationPlanningFailureRepository,
        },
    },
    domain::{policy::content_hash, state_inputs::conflict},
};
use sqlx::Row;
use std::time::Duration;

impl ValidationPlanningFailureRepository for PgStore {
    async fn validation_planning_failure(
        &self,
        query: ValidationFailureQuery<'_>,
        check: ValidationFailureCheck<'_>,
    ) -> Result<ValidationPlanningFailure> {
        tokio::time::timeout(Duration::from_secs(300), read(self, query, check))
            .await
            .map_err(|_| AppError::WorkTimeout)?
    }
}
async fn read(
    store: &PgStore,
    query: ValidationFailureQuery<'_>,
    check: ValidationFailureCheck<'_>,
) -> Result<ValidationPlanningFailure> {
    let binding = FailureBinding::new(&query, check)?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let sql = match query.kind {
        Kind::Research => {
            "SELECT j.kind,j.state,(octet_length(to_jsonb(j)::text)::bigint + octet_length(i.payload::text)::bigint + octet_length(i.frozen_input::text)::bigint) AS bytes FROM m1_job j JOIN research_intent i ON i.job_id=j.id WHERE j.id=$1"
        }
        Kind::Comparison => {
            "SELECT j.kind,j.state,(octet_length(to_jsonb(j)::text)::bigint + octet_length(i.payload::text)::bigint + octet_length(i.header::text)::bigint + octet_length(r.payload::text)::bigint + octet_length(r.frozen_input::text)::bigint) AS bytes FROM m1_job j JOIN comparison_intent i ON i.job_id=j.id JOIN research_intent r ON r.job_id=i.original_job_id WHERE j.id=$1"
        }
    };
    let row = sqlx::query(sql)
        .bind(query.job_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
    check()?;
    if row.try_get::<String, _>("kind")? != query.kind.job_kind()
        || !matches!(
            row.try_get::<String, _>("state")?.as_str(),
            "failed" | "cancelled"
        )
    {
        return Err(conflict("validation_failure_terminal_job").into());
    }
    let raw = usize::try_from(row.try_get::<i64, _>("bytes")?)
        .map_err(|_| conflict("validation_failure_bytes"))?;
    let working = binding.admit(raw)?;
    drop(row);
    // No connection is retained across existing readers: supports pools limited to one connection.
    tx.commit().await?;
    check()?;
    let job = store.m1_job(query.job_id).await?;
    binding.check_job(&job)?;
    let original_job = content_hash(&job)?;
    let out = match query.kind {
        Kind::Research => {
            let reg = store.research_registration(query.job_id).await?;
            check()?;
            binding.research(job, &reg, working, check)?
        }
        Kind::Comparison => {
            let reg = store.comparison_registration(query.job_id).await?;
            check()?;
            binding.comparison(job, &reg, working, check)?
        }
    };
    check()?;
    if content_hash(&store.m1_job(query.job_id).await?)? != original_job {
        return Err(conflict("validation_failure_changed_job").into());
    }
    check()?;
    Ok(out)
}

/// Restore an original terminal source inside a larger caller-owned snapshot and budget.
/// No transaction, connection, deadline or cumulative counter is restarted here.
pub(super) async fn read_in(
    snapshot: &super::validation_history_snapshot::HistorySnapshot<'_>,
    query: ValidationFailureQuery<'_>,
    check: ValidationFailureCheck<'_>,
) -> Result<ValidationPlanningFailure> {
    let meter = &snapshot.meter;
    let checked = || {
        check()?;
        meter.charge(0, 1)
    };
    let check: ValidationFailureCheck<'_> = &checked;
    let binding = FailureBinding::new(&query, check)?;
    let bytes: i32 = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar("SELECT octet_length(to_jsonb(j)::text) FROM m1_job j WHERE id=$1")
            .bind(query.job_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?
    };
    let bytes = usize::try_from(bytes).map_err(|_| conflict("validation_failure_bytes"))?;
    meter.preflight(bytes, 6)?;
    meter.charge(bytes, 1)?;
    let job = {
        let mut tx = snapshot.tx.lock().await;
        super::m1_jobs::decode(
            sqlx::query("SELECT * FROM m1_job WHERE id=$1")
                .bind(query.job_id)
                .fetch_one(&mut **tx)
                .await?,
        )?
    };
    binding.check_job(&job)?;
    let _job = meter.retain(bytes * 6)?;
    check()?;
    let out = match query.kind {
        Kind::Research => {
            let reg = snapshot.research_registration(query.job_id).await?;
            let working = binding.admit(crate::application::comparison_samples::size(
                &reg,
                crate::domain::validation_rules::ValidationRules::baseline().maximum_frozen_bytes,
            )?)?;
            binding.research(job, &reg, working, check)?
        }
        Kind::Comparison => {
            let reg = snapshot.comparison_registration(query.job_id).await?;
            let working = binding.admit(crate::application::comparison_samples::size(
                &reg,
                crate::domain::validation_rules::ValidationRules::baseline().maximum_frozen_bytes,
            )?)?;
            binding.comparison(job, &reg, working, check)?
        }
    };
    check()?;
    meter.charge(0, 1)?;
    Ok(out)
}
