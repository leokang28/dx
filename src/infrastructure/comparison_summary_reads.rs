//! Complete original final body, sources and physical links in a read-only publication check.
use super::{
    comparison_statistics_reads::publication,
    comparison_summaries::{Encoded, current_publications, sources},
    facts::PgStore,
    research_batch_reads::limits,
};
use crate::{
    application::{
        comparison_runs::ComparisonRegistration,
        comparison_statistics_restoration::ComparisonPublication,
        comparison_summary_preparation::PreparedComparisonSummary,
        comparison_summary_publication::ComparisonSummaryReadRepository,
        error::{AppError, Result},
    },
    domain::state_inputs::conflict,
};
use sqlx::{Postgres, Row, Transaction};
use std::time::{Duration, Instant};

impl ComparisonSummaryReadRepository for PgStore {
    async fn comparison_summary_publication(
        &self,
        reg: &ComparisonRegistration,
        summary: &PreparedComparisonSummary,
        reserved_bytes: usize,
    ) -> Result<ComparisonPublication> {
        let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
        let deadline = Instant::now() + timeout;
        let check = || {
            if Instant::now() >= deadline {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        tokio::time::timeout(timeout, async {
            summary.validate_registration(reg)?;
            sources(self, reg, summary, reserved_bytes, &check).await?;
            let encoded = Encoded::new(reg, summary, reserved_bytes)?;
            check()?;
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            limits(&mut tx).await?;
            let actual = read_in(&mut tx, reg, summary, &encoded, &check).await?;
            tx.commit().await?;
            Ok(actual)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}

pub(super) async fn read_in(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    summary: &PreparedComparisonSummary,
    encoded: &Encoded,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonPublication> {
    current_publications(tx, reg, encoded).await?;
    let row = sqlx::query(r#"
SELECT r.ordinal,r.header_hash,r.content_hash,r.generation,r.owner_token,r.committed_at,r.canonical_bytes,
 r.registered_samples,r.training_hash,r.model_set_hash,r.content=$2::text::jsonb AS body_matches,
 a.owner_token AS attempt_owner,a.started_at AS attempt_started_at,a.ended_at AS attempt_ended_at,
 u.generation AS receipt_generation,u.committed_at AS receipt_at,clock_timestamp() AS read_at,
 ((SELECT count(*) FROM comparison_result_model WHERE job_id=r.job_id)=7
  AND NOT EXISTS(SELECT 1 FROM jsonb_each(($2::text::jsonb)->'model_publications') e
   LEFT JOIN comparison_result_model link ON link.job_id=r.job_id AND link.baseline=e.key
   WHERE link.model_ordinal IS DISTINCT FROM (e.value->>'ordinal')::int
    OR link.model_hash IS DISTINCT FROM e.value->>'content_hash')
  AND (SELECT count(*) FROM comparison_result_prediction WHERE job_id=r.job_id)=jsonb_array_length(($2::text::jsonb)->'prediction_publications')
  AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements(($2::text::jsonb)->'prediction_publications') WITH ORDINALITY e(value,page)
   LEFT JOIN comparison_result_prediction link ON link.job_id=r.job_id AND link.input_page=e.page-1
   WHERE link.prediction_ordinal IS DISTINCT FROM (e.value->>'ordinal')::int
    OR link.prediction_hash IS DISTINCT FROM e.value->>'content_hash')) AS pages_match
FROM comparison_result r
LEFT JOIN m1_attempt a ON a.job_id=r.job_id AND a.generation=r.generation
LEFT JOIN m1_committed_unit u ON u.job_id=r.job_id AND u.ordinal=r.ordinal
WHERE r.job_id=$1
"#).bind(reg.job_id()).bind(&encoded.summary).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let actual = publication(
        &row,
        reg,
        summary.unit().ordinal,
        summary.content_hash(),
        encoded.summary.len(),
    )?;
    if row.try_get::<i32, _>("registered_samples")? as usize
        != reg.header().plan().registered_samples()
        || row.try_get::<String, _>("training_hash")?
            != summary.models().training().training().content_hash()
        || row.try_get::<String, _>("model_set_hash")? != summary.model_set_hash()
    {
        return Err(conflict("comparison_summary_publication").into());
    }
    check()?;
    Ok(actual)
}
