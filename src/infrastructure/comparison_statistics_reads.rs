//! Compare bounded prepared bodies in a read-only snapshot of actual publications.
use super::{facts::PgStore, research_batch_reads::limits};
use crate::{
    application::{
        comparison_runs::ComparisonRegistration,
        comparison_samples::size,
        comparison_statistics_preparation::PreparedComparisonStatistics,
        comparison_statistics_restoration::{
            ComparisonPublication, ComparisonStatisticsReadRepository, RestoredComparisonTraining,
        },
        comparison_training::ComparisonTraining,
        error::{AppError, Result},
        history_inputs::capacity,
    },
    domain::state_inputs::conflict,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use std::time::Duration;
use uuid::Uuid;

pub(super) struct Encoded {
    request: String,
    header: String,
    training: String,
    statistics: Option<String>,
}
fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| conflict("comparison_publication_encoding").into())
}
impl Encoded {
    pub(super) fn new(
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        statistics: Option<&PreparedComparisonStatistics>,
        reserved: usize,
    ) -> Result<Self> {
        training.validate_registration(reg)?;
        if let Some(statistics) = statistics {
            statistics.validate_context(reg, training)?;
        }
        let maximum = reg
            .request()
            .rules
            .maximum_frozen_bytes
            .checked_sub(reserved)
            .ok_or_else(|| capacity("comparison_publication_workspace"))?;
        let held = size(&(reg, training, statistics), maximum)?;
        let bodies = size(reg.request(), maximum)?
            + size(reg.header(), maximum)?
            + size(training, maximum)?
            + statistics
                .map(|s| size(s, maximum))
                .transpose()?
                .unwrap_or(0);
        // Retained originals, encodings and driver bind copies coexist; query
        // results contain fixed-size metadata/booleans, never decoded bodies.
        if bodies
            .checked_mul(2)
            .and_then(|n| n.checked_add(held))
            .and_then(|n| n.checked_add(8192))
            .is_none_or(|n| n > maximum)
        {
            return Err(capacity("comparison_publication_workspace").into());
        }
        Ok(Self {
            request: encode(reg.request())?,
            header: encode(reg.header())?,
            training: encode(training)?,
            statistics: statistics.map(encode).transpose()?,
        })
    }
}

impl ComparisonStatisticsReadRepository for PgStore {
    async fn comparison_training_publication(
        &self,
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        reserved_bytes: usize,
    ) -> Result<ComparisonPublication> {
        bounded(self, reg, training, None, reserved_bytes).await
    }
    async fn comparison_statistics_publication(
        &self,
        reg: &ComparisonRegistration,
        training: &RestoredComparisonTraining,
        statistics: &PreparedComparisonStatistics,
        reserved_bytes: usize,
    ) -> Result<ComparisonPublication> {
        training.validate_registration(reg)?;
        let reserved = reserved_bytes
            .checked_add(
                size(
                    training.publication(),
                    reg.request().rules.maximum_frozen_bytes,
                )? + 16,
            )
            .ok_or_else(|| capacity("comparison_publication_workspace"))?;
        bounded(
            self,
            reg,
            training.training(),
            Some((training.publication(), statistics)),
            reserved,
        )
        .await
    }
}
async fn bounded(
    store: &PgStore,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    statistics: Option<(&ComparisonPublication, &PreparedComparisonStatistics)>,
    reserved: usize,
) -> Result<ComparisonPublication> {
    let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
    tokio::time::timeout(timeout, read(store, reg, training, statistics, reserved))
        .await
        .map_err(|_| AppError::WorkTimeout)?
}

async fn read(
    store: &PgStore,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    statistics: Option<(&ComparisonPublication, &PreparedComparisonStatistics)>,
    reserved: usize,
) -> Result<ComparisonPublication> {
    let encoded = Encoded::new(reg, training, statistics.map(|(_, s)| s), reserved)?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let result = read_in(&mut tx, reg, training, statistics, &encoded).await?;
    tx.commit().await?;
    Ok(result)
}

pub(super) async fn read_in(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    statistics: Option<(&ComparisonPublication, &PreparedComparisonStatistics)>,
    encoded: &Encoded,
) -> Result<ComparisonPublication> {
    context(tx, reg, encoded).await?;
    let original = training_publication(tx, reg, training, encoded).await?;
    let result = if let Some((expected, statistics)) = statistics {
        if expected != &original {
            return Err(conflict("comparison_training_publication").into());
        }
        statistics_publication(tx, reg, training, statistics, encoded).await?
    } else {
        original
    };
    Ok(result)
}

pub(super) async fn context(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    encoded: &Encoded,
) -> Result<()> {
    context_bodies(tx, reg, &encoded.request, &encoded.header).await
}

pub(super) async fn context_bodies(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    request: &str,
    header: &str,
) -> Result<()> {
    let row = sqlx::query("SELECT j.kind,j.build_fingerprint,j.created_at,i.header_hash,i.expected_samples,i.expected_pages,i.header_bytes,i.payload=$2::text::jsonb AND i.header=$3::text::jsonb AS body_matches FROM comparison_intent i JOIN m1_job j ON j.id=i.job_id WHERE i.job_id=$1")
        .bind(reg.job_id()).bind(request).bind(header).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    if row.try_get::<String, _>("kind")? != "research_comparison"
        || row.try_get::<String, _>("build_fingerprint")? != reg.header().plan().build_fingerprint
        || row.try_get::<DateTime<Utc>, _>("created_at")? != reg.registered_at()
        || row.try_get::<String, _>("header_hash")? != reg.header().content_hash()
        || row.try_get::<i32, _>("expected_samples")? as usize
            != reg.header().plan().registered_samples()
        || row.try_get::<i32, _>("expected_pages")? as usize
            != reg.header().plan().input_pages().len()
        || row.try_get::<i32, _>("header_bytes")? as usize != header.len()
        || !row.try_get::<bool, _>("body_matches")?
    {
        return Err(conflict("comparison_publication_registration").into());
    }
    // This gate checks the whole physical prefix, including a missing other
    // receipt/batch. Its later additive migrations extend valid model progress.
    if let Err(error) = sqlx::query("SELECT check_comparison_progress($1)")
        .bind(reg.job_id())
        .execute(&mut **tx)
        .await
    {
        if error
            .as_database_error()
            .is_some_and(|e| e.code().as_deref() == Some("23514"))
        {
            return Err(conflict("comparison_publication_progress").into());
        }
        return Err(error.into());
    }
    Ok(())
}

pub(super) fn publication(
    row: &PgRow,
    reg: &ComparisonRegistration,
    ordinal: usize,
    root: &str,
    expected_bytes: usize,
) -> Result<ComparisonPublication> {
    let value = ComparisonPublication {
        job_id: reg.job_id(),
        ordinal: row.try_get::<i32, _>("ordinal")? as usize,
        header_hash: row.try_get("header_hash")?,
        content_hash: row.try_get("content_hash")?,
        build_fingerprint: reg.header().plan().build_fingerprint.clone(),
        generation: row.try_get("generation")?,
        owner_token: row.try_get("owner_token")?,
        committed_at: row.try_get("committed_at")?,
        receipt_committed_at: row
            .try_get::<Option<DateTime<Utc>>, _>("receipt_at")?
            .ok_or_else(|| conflict("comparison_publication_receipt"))?,
    };
    value.validate_binding(reg, ordinal, root)?;
    let read_at: DateTime<Utc> = row.try_get("read_at")?;
    let started: Option<DateTime<Utc>> = row.try_get("attempt_started_at")?;
    let ended: Option<DateTime<Utc>> = row.try_get("attempt_ended_at")?;
    if row.try_get::<Option<Uuid>, _>("attempt_owner")? != Some(value.owner_token)
        || row.try_get::<Option<i64>, _>("receipt_generation")? != Some(value.generation)
        || started.is_none_or(|at| at > value.committed_at)
        || ended.is_some_and(|at| at < value.receipt_committed_at)
        || value.receipt_committed_at > read_at
        || row.try_get::<i32, _>("canonical_bytes")? as usize != expected_bytes
        || !row.try_get::<bool, _>("body_matches")?
        || !row.try_get::<bool, _>("pages_match")?
    {
        return Err(conflict("comparison_publication_body").into());
    }
    Ok(value)
}

pub(super) async fn training_publication(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    encoded: &Encoded,
) -> Result<ComparisonPublication> {
    let row = sqlx::query("SELECT t.ordinal,t.header_hash,t.content_hash,t.generation,t.owner_token,t.committed_at,t.canonical_bytes,t.content=$2::text::jsonb AS body_matches,t.content->'input_page_hashes'=(SELECT coalesce(jsonb_agg(content_hash ORDER BY ordinal),'[]'::jsonb) FROM comparison_input WHERE job_id=t.job_id) AS pages_match,a.owner_token AS attempt_owner,a.started_at AS attempt_started_at,a.ended_at AS attempt_ended_at,u.generation AS receipt_generation,u.committed_at AS receipt_at,coalesce(b.generation,m.generation) AS first_generation,coalesce(b.owner_token,m.owner_token) AS first_owner,coalesce(b.training_hash,m.training_hash) AS first_training_hash,clock_timestamp() AS read_at FROM comparison_training t LEFT JOIN m1_attempt a ON a.job_id=t.job_id AND a.generation=t.generation LEFT JOIN m1_committed_unit u ON u.job_id=t.job_id AND u.ordinal=0 JOIN comparison_intent i ON i.job_id=t.job_id LEFT JOIN comparison_statistics_batch b ON b.job_id=t.job_id AND b.ordinal=0 AND i.expected_samples>0 LEFT JOIN comparison_model m ON m.job_id=t.job_id AND m.ordinal=0 AND m.baseline='B0' AND i.expected_samples=0 WHERE t.job_id=$1")
        .bind(reg.job_id()).bind(&encoded.training).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let value = publication(
        &row,
        reg,
        0,
        training.content_hash(),
        encoded.training.len(),
    )?;
    if row.try_get::<Option<i64>, _>("first_generation")? != Some(value.generation)
        || row.try_get::<Option<Uuid>, _>("first_owner")? != Some(value.owner_token)
        || row
            .try_get::<Option<String>, _>("first_training_hash")?
            .as_deref()
            != Some(training.content_hash())
    {
        return Err(conflict("comparison_training_publication").into());
    }
    Ok(value)
}
async fn statistics_publication(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    statistics: &PreparedComparisonStatistics,
    encoded: &Encoded,
) -> Result<ComparisonPublication> {
    let body = encoded
        .statistics
        .as_ref()
        .ok_or_else(|| conflict("comparison_publication_encoding"))?;
    let ordinal = statistics.unit().ordinal;
    let row = sqlx::query("SELECT b.ordinal,b.header_hash,b.content_hash,b.generation,b.owner_token,b.committed_at,b.canonical_bytes,b.training_hash,b.first_sample,b.sample_count,b.first_input_page,b.second_input_page,b.content=$3::text::jsonb AS body_matches,b.content->'input_page_hashes'=(SELECT jsonb_agg(content_hash ORDER BY ordinal) FROM comparison_input WHERE job_id=b.job_id AND ordinal BETWEEN b.first_input_page AND coalesce(b.second_input_page,b.first_input_page)) AS pages_match,a.owner_token AS attempt_owner,a.started_at AS attempt_started_at,a.ended_at AS attempt_ended_at,u.generation AS receipt_generation,u.committed_at AS receipt_at,clock_timestamp() AS read_at FROM comparison_statistics_batch b LEFT JOIN m1_attempt a ON a.job_id=b.job_id AND a.generation=b.generation LEFT JOIN m1_committed_unit u ON u.job_id=b.job_id AND u.ordinal=b.ordinal WHERE b.job_id=$1 AND b.ordinal=$2")
        .bind(reg.job_id()).bind(ordinal as i32).bind(body).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let value = publication(&row, reg, ordinal, statistics.content_hash(), body.len())?;
    if row.try_get::<String, _>("training_hash")? != training.content_hash()
        || row.try_get::<i32, _>("first_sample")? as usize != ordinal * 256
        || row.try_get::<i32, _>("sample_count")? as usize != statistics.samples()
        || row.try_get::<i32, _>("first_input_page")? as usize != ordinal * 2
        || row.try_get::<Option<i32>, _>("second_input_page")?
            != (statistics.samples() > 128).then_some((ordinal * 2 + 1) as i32)
    {
        return Err(conflict("comparison_statistics_publication").into());
    }
    Ok(value)
}
