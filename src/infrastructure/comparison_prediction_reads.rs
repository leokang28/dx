//! One bounded read-only snapshot binds the prepared page to its actual publication.
use super::{
    comparison_predictions::{Encoded, validate_models},
    comparison_statistics_reads::{context_bodies, publication},
    facts::PgStore,
    research_batch_reads::limits,
};
use crate::{
    application::{
        comparison_model_restoration::RestoredComparisonModels,
        comparison_prediction_preparation::PreparedComparisonPrediction,
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_runs::ComparisonRegistration,
        comparison_statistics_restoration::ComparisonPublication,
        comparison_work_plan::ComparisonWorkKind,
        error::{AppError, Result},
    },
    domain::state_inputs::conflict,
};
use sqlx::{Postgres, Row, Transaction};
use std::time::Duration;

impl ComparisonPredictionReadRepository for PgStore {
    async fn comparison_prediction_publication(
        &self,
        reg: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        reserved_bytes: usize,
    ) -> Result<ComparisonPublication> {
        let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
        tokio::time::timeout(timeout, read(self, reg, models, prediction, reserved_bytes))
            .await
            .map_err(|_| AppError::WorkTimeout)?
    }
}

async fn read(
    store: &PgStore,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    prediction: &PreparedComparisonPrediction,
    reserved: usize,
) -> Result<ComparisonPublication> {
    let ComparisonWorkKind::Prediction { input_page, .. } = prediction.unit().work else {
        return Err(conflict("comparison_prediction_unit").into());
    };
    // Reuse the writer's complete input reconstruction and shared encoding budget.
    // Finish its connection use before acquiring the publication snapshot.
    let encoded = Encoded::new(store, input_page, reg, models, prediction, reserved).await?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let result = read_in(&mut tx, reg, models, prediction, &encoded).await?;
    tx.commit().await?;
    Ok(result)
}

pub(super) async fn read_in(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    prediction: &PreparedComparisonPrediction,
    encoded: &Encoded,
) -> Result<ComparisonPublication> {
    let ComparisonWorkKind::Prediction { input_page, .. } = prediction.unit().work else {
        return Err(conflict("comparison_prediction_unit").into());
    };
    context_bodies(tx, reg, &encoded.request, &encoded.header).await?;
    validate_models(tx, reg.job_id(), &encoded.models).await?;
    let row = sqlx::query(r#"
SELECT p.ordinal,p.header_hash,p.content_hash,p.generation,p.owner_token,p.committed_at,
 p.input_page,p.first_sample,p.sample_count,p.registered_samples,p.input_page_hash,p.model_set_hash,
 p.canonical_bytes,p.content=$3::text::jsonb AS body_matches,
 (i.content=$4::text::jsonb AND i.canonical_bytes=$5 AND i.content_hash=p.input_page_hash
  AND i.original_page_hash=r.content_hash AND i.first_sample=p.first_sample AND i.sample_count=p.sample_count
  AND (SELECT count(*) FROM comparison_prediction_model WHERE job_id=p.job_id AND prediction_ordinal=p.ordinal)=7
  AND NOT EXISTS(SELECT 1 FROM comparison_prediction_model ref
   LEFT JOIN comparison_model m ON m.job_id=ref.job_id AND m.ordinal=ref.model_ordinal
   LEFT JOIN m1_committed_unit u ON u.job_id=m.job_id AND u.ordinal=m.ordinal
   WHERE ref.job_id=p.job_id AND ref.prediction_ordinal=p.ordinal AND
    (m.ordinal IS NULL OR ref.baseline IS DISTINCT FROM m.baseline OR ref.model_hash IS DISTINCT FROM m.content_hash
     OR u.committed_at IS NULL OR u.committed_at>p.committed_at))) AS pages_match,
 a.owner_token AS attempt_owner,a.started_at AS attempt_started_at,a.ended_at AS attempt_ended_at,
 receipt.generation AS receipt_generation,receipt.committed_at AS receipt_at,
 j.generation AS current_generation,clock_timestamp() AS read_at
FROM comparison_prediction_batch p
 JOIN m1_job j ON j.id=p.job_id
 JOIN comparison_input i ON i.job_id=p.job_id AND i.ordinal=p.input_page
 JOIN research_batch r ON r.job_id=i.original_job_id AND r.ordinal=i.ordinal
 LEFT JOIN m1_attempt a ON a.job_id=p.job_id AND a.generation=p.generation
 LEFT JOIN m1_committed_unit receipt ON receipt.job_id=p.job_id AND receipt.ordinal=p.ordinal
WHERE p.job_id=$1 AND p.ordinal=$2
"#)
        .bind(reg.job_id())
        .bind(prediction.unit().ordinal as i32)
        .bind(&encoded.prediction)
        .bind(&encoded.input)
        .bind(encoded.input.len() as i32)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(AppError::NotFound)?;
    let result = publication(
        &row,
        reg,
        prediction.unit().ordinal,
        prediction.content_hash(),
        encoded.prediction.len(),
    )?;
    if row.try_get::<i32, _>("input_page")? as usize != input_page
        || row.try_get::<i32, _>("first_sample")? as usize != prediction.first_sample()
        || row.try_get::<i32, _>("sample_count")? as usize != prediction.samples().len()
        || row.try_get::<i32, _>("registered_samples")? as usize
            != reg.header().plan().registered_samples()
        || row.try_get::<String, _>("input_page_hash")? != prediction.input_page_hash()
        || row.try_get::<String, _>("model_set_hash")? != models.content_hash()
        || result.generation() > row.try_get::<i64, _>("current_generation")?
    {
        return Err(conflict("comparison_prediction_publication").into());
    }
    Ok(result)
}
