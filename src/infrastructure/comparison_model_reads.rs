//! One bounded read-only snapshot of a complete model's physical publication.
use super::{
    comparison_models::validate_sources,
    comparison_statistics_reads::{
        Encoded as OriginalEncoded, context, publication, training_publication,
    },
    facts::PgStore,
    research_batch_reads::limits,
};
use crate::{
    application::{
        comparison_model::PreparedComparisonModel,
        comparison_model_publication::ComparisonModelReadRepository,
        comparison_runs::ComparisonRegistration,
        comparison_samples::size,
        comparison_statistics_restoration::ComparisonPublication,
        comparison_training::ComparisonTraining,
        error::{AppError, Result},
        history_inputs::capacity,
    },
    domain::state_inputs::conflict,
};
use sqlx::{Postgres, Row, Transaction};
use std::time::Duration;
pub(super) struct Encoded {
    original: OriginalEncoded,
    model: String,
}
impl Encoded {
    pub(super) fn new(
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        model: &PreparedComparisonModel<'_>,
        reserved: usize,
    ) -> Result<Self> {
        model.validate_context(reg, training)?;
        let maximum = reg.request().rules.maximum_frozen_bytes;
        let model_bytes = size(model, maximum)?;
        // The borrowed model includes its nested preparations once; its encoding
        // and SQLx parameter copy share the original Train/context allowance.
        let model_space = model_bytes
            .checked_mul(3)
            .and_then(|n| n.checked_add(reserved))
            .ok_or_else(|| capacity("comparison_model_publication_workspace"))?;
        let original = OriginalEncoded::new(reg, training, None, model_space)?;
        let model = serde_json::to_string(model)
            .map_err(|_| conflict("comparison_model_publication_encoding"))?;
        Ok(Self { original, model })
    }
}
impl ComparisonModelReadRepository for PgStore {
    async fn comparison_model_publication(
        &self,
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        model: &PreparedComparisonModel<'_>,
        reserved_bytes: usize,
    ) -> Result<ComparisonPublication> {
        let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
        tokio::time::timeout(timeout, read(self, reg, training, model, reserved_bytes))
            .await
            .map_err(|_| AppError::WorkTimeout)?
    }
}
async fn read(
    store: &PgStore,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    model: &PreparedComparisonModel<'_>,
    reserved: usize,
) -> Result<ComparisonPublication> {
    let encoded = Encoded::new(reg, training, model, reserved)?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let value = read_in(&mut tx, reg, training, model, &encoded).await?;
    tx.commit().await?;
    Ok(value)
}

pub(super) async fn read_in(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    model: &PreparedComparisonModel<'_>,
    encoded: &Encoded,
) -> Result<ComparisonPublication> {
    context(tx, reg, &encoded.original).await?;
    training_publication(tx, reg, training, &encoded.original).await?;
    validate_sources(tx, reg.job_id(), &encoded.model).await?;
    let row=sqlx::query("SELECT m.ordinal,m.baseline,m.registered_samples,m.header_hash,m.training_hash,m.content_hash,m.generation,m.owner_token,m.committed_at,m.canonical_bytes,m.content=$3::text::jsonb AS body_matches,(CASE WHEN m.baseline='B0' THEN m.content#>'{model,prepared,input_page_hashes}' ELSE m.content#>'{model,tuning,input_page_hashes}' END)=(SELECT coalesce(jsonb_agg(content_hash ORDER BY ordinal),'[]'::jsonb) FROM comparison_input WHERE job_id=m.job_id) AS pages_match,a.owner_token AS attempt_owner,a.started_at AS attempt_started_at,a.ended_at AS attempt_ended_at,u.generation AS receipt_generation,u.committed_at AS receipt_at,j.generation AS current_generation,clock_timestamp() AS read_at FROM comparison_model m JOIN m1_job j ON j.id=m.job_id LEFT JOIN m1_attempt a ON a.job_id=m.job_id AND a.generation=m.generation LEFT JOIN m1_committed_unit u ON u.job_id=m.job_id AND u.ordinal=m.ordinal WHERE m.job_id=$1 AND m.ordinal=$2")
        .bind(reg.job_id()).bind(model.unit().ordinal as i32).bind(&encoded.model)
        .fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let value = publication(
        &row,
        reg,
        model.unit().ordinal,
        model.content_hash(),
        encoded.model.len(),
    )?;
    if row.try_get::<String, _>("baseline")? != format!("{:?}", model.baseline())
        || row.try_get::<i32, _>("registered_samples")? as usize != model.registered_samples()
        || row.try_get::<String, _>("training_hash")? != training.content_hash()
        || value.generation() > row.try_get::<i64, _>("current_generation")?
    {
        return Err(conflict("comparison_model_publication").into());
    }
    Ok(value)
}
