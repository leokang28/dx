//! Revalidate full sources before the short fenced final transaction; never refit here.
use super::{
    comparison_predictions::validate_models,
    comparison_statistics_reads::context_bodies,
    facts::PgStore,
    history_lifecycle::ClaimScope,
    m1_jobs::{decode, lock_m1_owner},
    research_batch_reads::limits,
    research_batches::{advance, lost},
};
use crate::{
    application::{
        comparison_model::{ComparisonModelInput, freeze_comparison_model},
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_runs::ComparisonRegistration,
        comparison_samples::size,
        comparison_statistics_restoration::restore_comparison_statistics,
        comparison_summary_persistence::ComparisonSummaryRepository,
        comparison_summary_preparation::{PreparedComparisonSummary, budget},
        comparison_work_plan::ComparisonWorkKind,
        error::{AppError, Result},
    },
    domain::{
        m1_job::{M1Job, M1Lease},
        state_inputs::conflict,
    },
};
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use std::time::{Duration, Instant};

fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| conflict("comparison_summary_encoding").into())
}
pub(super) struct Encoded {
    request: String,
    header: String,
    models: String,
    pub(super) summary: String,
    publications: String,
}
impl Encoded {
    pub(super) fn new(
        reg: &ComparisonRegistration,
        summary: &PreparedComparisonSummary,
        reserved: usize,
    ) -> Result<Self> {
        let max = reg.request().rules.maximum_frozen_bytes;
        let bodies = budget(
            max,
            &[
                size(reg.request(), max)?,
                size(reg.header(), max)?,
                size(summary.models(), max)?,
                size(summary, max)?,
                size(&summary.prediction_publications(), max)?,
            ],
        )?;
        // Runtime proof is deliberately absent from the wire body, but remains in memory.
        budget(
            max,
            &[
                reserved,
                size(reg, max)?,
                summary.retained_bytes(max)?,
                bodies,
                bodies,
                8192,
            ],
        )?;
        Ok(Self {
            request: encode(reg.request())?,
            header: encode(reg.header())?,
            models: encode(summary.models())?,
            summary: encode(summary)?,
            publications: encode(&summary.prediction_publications())?,
        })
    }
}
impl ComparisonSummaryRepository for PgStore {
    async fn claim_comparison_summary(&self, id: uuid::Uuid) -> Result<Option<M1Lease>> {
        self.claim_m1_scope(Some(id), ClaimScope::ComparisonSummary)
            .await
    }
    async fn commit_comparison_summary(
        &self,
        lease: &M1Lease,
        reg: &ComparisonRegistration,
        summary: &PreparedComparisonSummary,
        reserved_bytes: usize,
    ) -> Result<M1Job> {
        let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
        tokio::time::timeout(
            timeout,
            commit(
                self,
                lease,
                reg,
                summary,
                reserved_bytes,
                Instant::now() + timeout,
            ),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}

// Successful retry checks the original final owner rather than demanding a nonexistent live lease.
async fn owner(
    tx: &mut Transaction<'_, Postgres>,
    lease: &M1Lease,
    reg: &ComparisonRegistration,
) -> Result<M1Job> {
    let job = decode(
        sqlx::query("SELECT * FROM m1_job WHERE id=$1 FOR UPDATE")
            .bind(reg.job_id())
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?,
    )?;
    if job.kind != "research_comparison"
        || job.build_fingerprint != crate::BUILD_FINGERPRINT
        || job.build_fingerprint != reg.header().plan().build_fingerprint
    {
        return Err(conflict("comparison_summary_executor").into());
    }
    if job.state == "succeeded" {
        let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comparison_result r JOIN m1_committed_unit u ON u.job_id=r.job_id AND u.ordinal=r.ordinal JOIN m1_attempt a ON a.job_id=r.job_id AND a.generation=r.generation WHERE r.job_id=$1 AND r.generation=$2 AND r.owner_token=$3 AND r.ordinal=$4 AND u.generation=r.generation AND a.owner_token=r.owner_token AND a.outcome='succeeded' AND a.started_at<=r.committed_at AND r.committed_at<=u.committed_at AND u.committed_at<=a.ended_at AND a.ended_at<=clock_timestamp())")
            .bind(job.id).bind(lease.job.generation).bind(lease.owner_token).bind(lease.job.checkpoint as i32).fetch_one(&mut **tx).await?;
        if !valid
            || job.generation != lease.job.generation
            || job.checkpoint != job.total_units
            || job.checkpoint != lease.job.checkpoint + 1
        {
            return Err(lost());
        }
    } else {
        lock_m1_owner(tx, lease).await?;
        let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=$1 AND generation=$2 AND owner_token=$3 AND ended_at IS NULL)")
            .bind(job.id).bind(job.generation).bind(lease.owner_token).fetch_one(&mut **tx).await?;
        if !active
            || job.checkpoint != lease.job.checkpoint
            || job.checkpoint + 1 != job.total_units
        {
            return Err(lost());
        }
    }
    Ok(job)
}

pub(super) async fn sources<R: ComparisonPredictionReadRepository + Sync>(
    store: &R,
    reg: &ComparisonRegistration,
    summary: &PreparedComparisonSummary,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<()> {
    let max = reg.request().rules.maximum_frozen_bytes;
    let models = summary.models();
    let train = models.training().training();
    let summary_space = budget(max, &[reserved, size(summary, max)?])?;
    let model_space = budget(max, &[summary_space, size(models, max)?])?;
    check()?;
    let actual = store
        .comparison_training_publication(reg, train, model_space)
        .await?;
    if &actual != models.training().publication() {
        return Err(conflict("comparison_summary_training").into());
    }
    // A model's stored publication coordinates alone cannot prove that the
    // actual statistical body still matches the complete original input.
    // Verify each shared batch once, keeping only this batch's material.
    for unit in reg.header().plan().units() {
        if !matches!(unit.work, ComparisonWorkKind::Statistics { .. }) {
            continue;
        }
        check()?;
        let batch = restore_comparison_statistics(
            store,
            reg,
            models.training(),
            unit.ordinal,
            model_space,
            check,
        )
        .await?;
        for model in models.models().values() {
            if let ComparisonModelInput::Linear { candidates, .. } = model.model()
                && candidates
                    .batches()
                    .get(unit.ordinal)
                    .map(|b| &b.publication)
                    != Some(batch.publication())
            {
                return Err(conflict("comparison_summary_statistics").into());
            }
        }
    }
    for model in models.models().values() {
        check()?;
        let frozen = freeze_comparison_model(reg, train, model.model(), model_space, check)?;
        let actual = store
            .comparison_model_publication(reg, train, &frozen, model_space)
            .await?;
        if &actual != model.publication() {
            return Err(conflict("comparison_summary_models").into());
        }
    }
    for expected in summary.prediction_publications() {
        check()?;
        let (_page, actual) = store
            .comparison_published_prediction(reg, models, expected.ordinal, summary_space, check)
            .await?;
        if &actual != expected {
            return Err(conflict("comparison_summary_predictions").into());
        }
    }
    check()
}

pub(super) async fn current_publications(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    encoded: &Encoded,
) -> Result<()> {
    context_bodies(tx, reg, &encoded.request, &encoded.header).await?;
    validate_models(tx, reg.job_id(), &encoded.models).await?;
    // Bodies were fully checked page by page before taking the write lock. Their
    // immutable rows, complete physical prefix and exact publication identities
    // must still agree at the final fence, including on a lost-ack retry.
    let valid:bool=sqlx::query_scalar(r#"
WITH expected AS (SELECT value,ordinality-1 AS page FROM jsonb_array_elements($2::text::jsonb) WITH ORDINALITY)
SELECT coalesce((SELECT count(*) FROM expected)=i.expected_pages
 AND (SELECT count(*) FROM comparison_prediction_batch WHERE job_id=j.id)=i.expected_pages
 AND NOT EXISTS(SELECT 1 FROM expected e LEFT JOIN comparison_prediction_batch p ON p.job_id=j.id AND p.input_page=e.page WHERE p.ordinal IS NULL
  OR comparison_model_publication_matches(e.value,j,i.header_hash,p.ordinal,p.content_hash,p.generation,p.owner_token,p.committed_at) IS DISTINCT FROM true
  OR (e.value->>'receipt_committed_at')::timestamptz>clock_timestamp()),false)
FROM m1_job j JOIN comparison_intent i ON i.job_id=j.id WHERE j.id=$1
"#).bind(reg.job_id()).bind(&encoded.publications).fetch_one(&mut **tx).await?;
    if !valid {
        return Err(conflict("comparison_summary_publications").into());
    }
    Ok(())
}

async fn commit(
    store: &PgStore,
    lease: &M1Lease,
    reg: &ComparisonRegistration,
    summary: &PreparedComparisonSummary,
    reserved: usize,
    deadline: Instant,
) -> Result<M1Job> {
    let check = || {
        if Instant::now() >= deadline {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    check()?;
    summary.validate_registration(reg)?;
    if lease.job.id != reg.job_id() || lease.job.checkpoint != summary.unit().ordinal {
        return Err(conflict("comparison_summary_checkpoint").into());
    }
    let max = reg.request().rules.maximum_frozen_bytes;
    budget(
        max,
        &[reserved, size(reg, max)?, summary.retained_bytes(max)?],
    )?;
    let mut preflight = store.pool.begin().await?;
    limits(&mut preflight).await?;
    owner(&mut preflight, lease, reg).await?;
    preflight.commit().await?;
    sources(store, reg, summary, reserved, &check).await?;
    let encoded = Encoded::new(reg, summary, reserved)?;
    check()?;
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let job = owner(&mut tx, lease, reg).await?;
    current_publications(&mut tx, reg, &encoded).await?;
    if job.state == "succeeded" {
        let matches:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comparison_result WHERE job_id=$1 AND ordinal=$2 AND content_hash=$3 AND content=$4::text::jsonb AND canonical_bytes=$5 AND model_set_hash=$6)")
            .bind(job.id).bind(summary.unit().ordinal as i32).bind(summary.content_hash()).bind(&encoded.summary).bind(encoded.summary.len() as i32).bind(summary.model_set_hash()).fetch_one(&mut *tx).await?;
        if !matches {
            return Err(conflict("comparison_summary_retry").into());
        }
        check()?;
        tx.commit().await?;
        return Ok(job);
    }
    sqlx::query("INSERT INTO comparison_result(job_id,ordinal,generation,owner_token,registered_samples,header_hash,training_hash,model_set_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11::text::jsonb)")
        .bind(job.id).bind(summary.unit().ordinal as i32).bind(job.generation).bind(lease.owner_token)
        .bind(reg.header().plan().registered_samples() as i32).bind(reg.header().content_hash()).bind(summary.models().training().training().content_hash())
        .bind(summary.model_set_hash()).bind(summary.content_hash()).bind(encoded.summary.len() as i32).bind(&encoded.summary).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO comparison_result_model(job_id,baseline,model_ordinal,model_hash) SELECT job_id,baseline,ordinal,content_hash FROM comparison_model WHERE job_id=$1")
        .bind(job.id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO comparison_result_prediction(job_id,input_page,prediction_ordinal,prediction_hash) SELECT job_id,input_page,ordinal,content_hash FROM comparison_prediction_batch WHERE job_id=$1")
        .bind(job.id).execute(&mut *tx).await?;
    check()?;
    advance(&mut tx, lease, job.checkpoint, true).await?;
    let complete = decode(
        sqlx::query("SELECT * FROM m1_job WHERE id=$1")
            .bind(job.id)
            .fetch_one(&mut *tx)
            .await?,
    )?;
    check()?;
    tx.commit().await?;
    Ok(complete)
}
