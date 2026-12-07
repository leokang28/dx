//! Encode verified inputs before taking ownership locks; publish one bounded page atomically.
use super::{
    facts::PgStore,
    history_lifecycle::ClaimScope,
    m1_jobs::lock_m1_owner,
    research_batch_reads::limits,
    research_batches::{advance, lost},
};
use crate::{
    application::{
        comparison_model_restoration::RestoredComparisonModels,
        comparison_prediction_persistence::ComparisonPredictionRepository,
        comparison_prediction_preparation::PreparedComparisonPrediction,
        comparison_runs::{ComparisonInputPage, ComparisonRegistration, ComparisonRepository},
        comparison_samples::size,
        comparison_work_plan::ComparisonWorkKind,
        error::{AppError, Result},
        history_inputs::capacity,
    },
    domain::{
        m1_job::{M1Job, M1Lease},
        state_inputs::conflict,
    },
};
use serde::Serialize;
use std::time::{Duration, Instant};

pub(super) struct Encoded {
    pub(super) request: String,
    pub(super) header: String,
    pub(super) models: String,
    pub(super) prediction: String,
    pub(super) input: String,
}
fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| conflict("comparison_prediction_encoding").into())
}
impl Encoded {
    pub(super) async fn new<R: ComparisonRepository + Sync>(
        store: &R,
        input_page: usize,
        reg: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        reserved: usize,
    ) -> Result<Self> {
        let maximum = reg
            .request()
            .rules
            .maximum_frozen_bytes
            .checked_sub(reserved)
            .ok_or_else(|| capacity("comparison_prediction_encoding"))?;
        let borrowed = size(&(reg, models, prediction), maximum)?;
        prediction.validate_context(reg, models)?;
        // Reconstitute the actual frozen page outside the write transaction. A hash
        // alone must not authorize publication after the underlying body changes.
        let page = store
            .comparison_input_page_reserved(reg, input_page, reserved + borrowed)
            .await?;
        Self::from_input(reg, models, prediction, &page, reserved)
    }

    /// Reuse an already restored actual page only within its owning read snapshot.
    /// The caller still compares every encoded body and physical publication relation.
    pub(super) fn from_input(
        reg: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        page: &ComparisonInputPage,
        reserved: usize,
    ) -> Result<Self> {
        let maximum = reg
            .request()
            .rules
            .maximum_frozen_bytes
            .checked_sub(reserved)
            .ok_or_else(|| capacity("comparison_prediction_encoding"))?;
        prediction.validate_context(reg, models)?;
        if page.frozen().content_hash() != prediction.input_page_hash() {
            return Err(conflict("comparison_prediction_source").into());
        }
        let held = size(&(reg, models, prediction, &page), maximum)?;
        let bodies = size(reg.request(), maximum)?
            + size(reg.header(), maximum)?
            + size(models, maximum)?
            + size(prediction, maximum)?
            + size(page.frozen(), maximum)?;
        if bodies
            .checked_mul(2)
            .and_then(|n| n.checked_add(held))
            .and_then(|n| n.checked_add(8192))
            .is_none_or(|n| n > maximum)
        {
            return Err(capacity("comparison_prediction_encoding").into());
        }
        Ok(Self {
            request: encode(reg.request())?,
            header: encode(reg.header())?,
            models: encode(models)?,
            prediction: encode(prediction)?,
            input: encode(page.frozen())?,
        })
    }
}
impl ComparisonPredictionRepository for PgStore {
    async fn claim_comparison_prediction(&self, id: uuid::Uuid) -> Result<Option<M1Lease>> {
        self.claim_m1_scope(Some(id), ClaimScope::ComparisonPrediction)
            .await
    }
    async fn commit_comparison_prediction(
        &self,
        lease: &M1Lease,
        registration: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        reserved_bytes: usize,
    ) -> Result<M1Job> {
        let timeout = Duration::from_secs(registration.request().retry.unit_timeout_seconds.into());
        tokio::time::timeout(
            timeout,
            commit(
                self,
                lease,
                registration,
                models,
                prediction,
                reserved_bytes,
                Instant::now() + timeout,
            ),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
async fn commit(
    store: &PgStore,
    lease: &M1Lease,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    prediction: &PreparedComparisonPrediction,
    reserved: usize,
    deadline: Instant,
) -> Result<M1Job> {
    let ordinal = prediction.unit().ordinal;
    let ComparisonWorkKind::Prediction { input_page, .. } = prediction.unit().work else {
        return Err(conflict("comparison_prediction_unit").into());
    };
    if lease.job.id != reg.job_id() || lease.job.checkpoint != ordinal {
        return Err(conflict("comparison_prediction_checkpoint").into());
    }
    let encoded = Encoded::new(store, input_page, reg, models, prediction, reserved).await?;
    if Instant::now() >= deadline {
        return Err(AppError::WorkTimeout);
    }
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let mut job = lock_m1_owner(&mut tx, lease).await?;
    if job.kind != "research_comparison" || job.build_fingerprint != crate::BUILD_FINGERPRINT {
        return Err(conflict("comparison_prediction_executor").into());
    }
    let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=$1 AND generation=$2 AND owner_token=$3 AND ended_at IS NULL)")
        .bind(job.id).bind(job.generation).bind(lease.owner_token).fetch_one(&mut *tx).await?;
    if !active {
        return Err(lost());
    }
    let matches: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comparison_intent i JOIN m1_job j ON j.id=i.job_id WHERE i.job_id=$1 AND i.header_hash=$2 AND i.payload=$3::text::jsonb AND i.header=$4::text::jsonb AND i.header_bytes=$5 AND i.expected_samples=$6 AND i.expected_pages=$7 AND j.created_at=$8 AND j.build_fingerprint=i.header#>>'{plan,build_fingerprint}')")
        .bind(job.id).bind(reg.header().content_hash()).bind(&encoded.request).bind(&encoded.header)
        .bind(encoded.header.len() as i32).bind(reg.header().plan().registered_samples() as i32)
        .bind(reg.header().plan().input_pages().len() as i32).bind(reg.registered_at())
        .fetch_one(&mut *tx).await?;
    if !matches {
        return Err(conflict("comparison_prediction_registration").into());
    }
    sqlx::query("SELECT check_comparison_progress($1)")
        .bind(job.id)
        .execute(&mut *tx)
        .await?;
    validate_models(&mut tx, job.id, &encoded.models).await?;
    // This bounded comparison remains outside the duplicate branch: a retry cannot
    // accept a changed original input merely because its prior receipt exists.
    let source_matches: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comparison_input p JOIN research_batch r ON r.job_id=p.original_job_id AND r.ordinal=p.ordinal WHERE p.job_id=$1 AND p.ordinal=$2 AND p.content_hash=$3 AND p.original_page_hash=r.content_hash AND p.sample_count=$4 AND p.first_sample=$5 AND p.content=$6::text::jsonb AND p.canonical_bytes=$7)")
        .bind(job.id).bind(input_page as i32).bind(prediction.input_page_hash())
        .bind(prediction.samples().len() as i32).bind(prediction.first_sample() as i32).bind(&encoded.input).bind(encoded.input.len() as i32).fetch_one(&mut *tx).await?;
    if !source_matches {
        return Err(conflict("comparison_prediction_source").into());
    }
    if job.checkpoint > ordinal {
        let saved: Option<bool> = sqlx::query_scalar("SELECT content_hash=$3 AND content=$4::text::jsonb AND canonical_bytes=$5 FROM comparison_prediction_batch WHERE job_id=$1 AND ordinal=$2")
            .bind(job.id).bind(ordinal as i32).bind(prediction.content_hash()).bind(&encoded.prediction).bind(encoded.prediction.len() as i32)
            .fetch_optional(&mut *tx).await?;
        if saved != Some(true) {
            return Err(conflict("comparison_prediction_retry").into());
        }
        tx.commit().await?;
        return Ok(job);
    }
    if job.checkpoint != ordinal {
        return Err(lost());
    }
    sqlx::query("INSERT INTO comparison_prediction_batch(job_id,ordinal,input_page,generation,owner_token,first_sample,sample_count,registered_samples,header_hash,input_page_hash,model_set_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14::text::jsonb)")
        .bind(job.id).bind(ordinal as i32).bind(input_page as i32).bind(job.generation).bind(lease.owner_token)
        .bind(prediction.first_sample() as i32).bind(prediction.samples().len() as i32).bind(reg.header().plan().registered_samples() as i32)
        .bind(reg.header().content_hash()).bind(prediction.input_page_hash()).bind(prediction.model_set_hash())
        .bind(prediction.content_hash()).bind(encoded.prediction.len() as i32).bind(&encoded.prediction).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO comparison_prediction_model(job_id,prediction_ordinal,baseline,model_ordinal,model_hash) SELECT $1,$2,key,(value->>'ordinal')::int,value->>'content_hash' FROM jsonb_each($3::text::jsonb->'model_publications')")
        .bind(job.id).bind(ordinal as i32).bind(&encoded.prediction).execute(&mut *tx).await?;
    if Instant::now() >= deadline {
        return Err(AppError::WorkTimeout);
    }
    advance(&mut tx, lease, job.checkpoint, false).await?;
    tx.commit().await?;
    job.checkpoint += 1;
    Ok(job)
}

pub(super) async fn validate_models(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    job_id: uuid::Uuid,
    body: &str,
) -> Result<()> {
    let valid: bool = sqlx::query_scalar(r#"
WITH supplied AS (SELECT $2::text::jsonb AS v)
SELECT coalesce(
 (SELECT count(*) FROM comparison_model WHERE job_id=j.id)=7
 AND EXISTS(SELECT 1 FROM comparison_training t WHERE t.job_id=j.id
   AND t.content=v#>'{training,training}' AND t.content_hash=v#>>'{training,training,content_hash}'
   AND comparison_model_publication_matches(v#>'{training,publication}',j,t.header_hash,0,t.content_hash,t.generation,t.owner_token,t.committed_at))
 AND NOT EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=j.id AND (
   comparison_model_publication_matches(v#>ARRAY['models',m.baseline,'publication'],j,m.header_hash,m.ordinal,m.content_hash,m.generation,m.owner_token,m.committed_at) IS DISTINCT FROM true
   OR m.content IS DISTINCT FROM jsonb_build_object(
     'version','m4-comparison-model-v1','job_id',j.id,'header_hash',v->'header_hash',
     'training_hash',v#>'{training,training,content_hash}','unit',i.header#>'{plan,units}'->m.ordinal,
     'baseline',m.baseline,'registered_samples',i.expected_samples,
     'model',v#>ARRAY['models',m.baseline,'model'],'content_hash',v#>ARRAY['models',m.baseline,'content_hash'])
 )),false)
FROM supplied CROSS JOIN m1_job j JOIN comparison_intent i ON i.job_id=j.id WHERE j.id=$1
"#).bind(job_id).bind(body).fetch_one(&mut **tx).await?;
    if !valid {
        return Err(conflict("comparison_prediction_model_sources").into());
    }
    Ok(())
}
