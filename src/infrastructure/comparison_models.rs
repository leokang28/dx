//! Complete encodings precede a short transaction fenced by database ownership.
use super::{
    facts::PgStore,
    history_lifecycle::ClaimScope,
    m1_jobs::lock_m1_owner,
    research_batch_reads::limits,
    research_batches::{advance, lost},
};
use crate::{
    application::{
        comparison_model::PreparedComparisonModel,
        comparison_model_persistence::ComparisonModelRepository,
        comparison_runs::ComparisonRegistration,
        comparison_samples::size,
        comparison_training::ComparisonTraining,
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

struct Encoded {
    request: String,
    header: String,
    training: String,
    model: String,
}
fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| conflict("comparison_model_encoding").into())
}
impl Encoded {
    fn new(
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        model: &PreparedComparisonModel<'_>,
        reserved: usize,
    ) -> Result<Self> {
        model.validate_context(reg, training)?;
        let maximum = reg
            .request()
            .rules
            .maximum_frozen_bytes
            .checked_sub(reserved)
            .ok_or_else(|| capacity("comparison_model_encoding"))?;
        let held = size(&(reg, training, model), maximum)?;
        let bodies = size(reg.request(), maximum)?
            + size(reg.header(), maximum)?
            + size(training, maximum)?
            + size(model, maximum)?;
        // All borrowed nested inputs count once; encodings and driver copies coexist.
        if bodies
            .checked_mul(2)
            .and_then(|n| n.checked_add(held))
            .and_then(|n| n.checked_add(8192))
            .is_none_or(|n| n > maximum)
        {
            return Err(capacity("comparison_model_encoding").into());
        }
        Ok(Self {
            request: encode(reg.request())?,
            header: encode(reg.header())?,
            training: encode(training)?,
            model: encode(model)?,
        })
    }
}
impl ComparisonModelRepository for PgStore {
    async fn claim_comparison_model(&self, id: uuid::Uuid) -> Result<Option<M1Lease>> {
        self.claim_m1_scope(Some(id), ClaimScope::ComparisonModel)
            .await
    }
    async fn commit_comparison_model(
        &self,
        lease: &M1Lease,
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
        model: &PreparedComparisonModel<'_>,
        reserved_bytes: usize,
    ) -> Result<M1Job> {
        let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
        tokio::time::timeout(
            timeout,
            commit(
                self,
                lease,
                reg,
                training,
                model,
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
    training: &ComparisonTraining,
    model: &PreparedComparisonModel<'_>,
    reserved: usize,
    deadline: Instant,
) -> Result<M1Job> {
    let ordinal = model.unit().ordinal;
    if lease.job.id != reg.job_id() || lease.job.checkpoint != ordinal {
        return Err(conflict("comparison_model_checkpoint").into());
    }
    let encoded = Encoded::new(reg, training, model, reserved)?;
    if Instant::now() >= deadline {
        return Err(AppError::WorkTimeout);
    }
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let mut job = lock_m1_owner(&mut tx, lease).await?;
    if job.kind != "research_comparison" || job.build_fingerprint != crate::BUILD_FINGERPRINT {
        return Err(conflict("comparison_model_executor").into());
    }
    let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=$1 AND generation=$2 AND owner_token=$3 AND ended_at IS NULL)")
        .bind(job.id).bind(job.generation).bind(lease.owner_token).fetch_one(&mut *tx).await?;
    if !active {
        return Err(lost());
    }
    let matches: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comparison_intent i JOIN m1_job j ON j.id=i.job_id WHERE i.job_id=$1 AND i.header_hash=$2 AND i.payload=$3::text::jsonb AND i.header=$4::text::jsonb AND i.header_bytes=$5 AND i.expected_samples=$6 AND i.expected_pages=$7 AND j.created_at=$8 AND j.build_fingerprint=i.header#>>'{plan,build_fingerprint}')")
        .bind(job.id).bind(reg.header().content_hash()).bind(&encoded.request).bind(&encoded.header)
        .bind(encoded.header.len() as i32).bind(model.registered_samples() as i32)
        .bind(reg.header().plan().input_pages().len() as i32).bind(reg.registered_at())
        .fetch_one(&mut *tx).await?;
    if !matches {
        return Err(conflict("comparison_model_registration").into());
    }
    sqlx::query("SELECT check_comparison_progress($1)")
        .bind(job.id)
        .execute(&mut *tx)
        .await?;
    let saved_training: Option<bool> = sqlx::query_scalar("SELECT content_hash=$2 AND content=$3::text::jsonb AND canonical_bytes=$4 FROM comparison_training WHERE job_id=$1")
        .bind(job.id).bind(training.content_hash()).bind(&encoded.training).bind(encoded.training.len() as i32)
        .fetch_optional(&mut *tx).await?;
    validate_sources(&mut tx, job.id, &encoded.model).await?;
    if job.checkpoint > ordinal {
        let saved: Option<bool> = sqlx::query_scalar("SELECT content_hash=$3 AND content=$4::text::jsonb AND canonical_bytes=$5 FROM comparison_model WHERE job_id=$1 AND ordinal=$2")
            .bind(job.id).bind(ordinal as i32).bind(model.content_hash()).bind(&encoded.model).bind(encoded.model.len() as i32)
            .fetch_optional(&mut *tx).await?;
        if saved_training != Some(true) || saved != Some(true) {
            return Err(conflict("comparison_model_retry").into());
        }
        tx.commit().await?;
        return Ok(job);
    }
    if job.checkpoint != ordinal {
        return Err(lost());
    }
    match saved_training {
        Some(true) => {}
        None if ordinal == 0 && model.registered_samples() == 0 => {
            sqlx::query("INSERT INTO comparison_training(job_id,generation,owner_token,header_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7::text::jsonb)")
                .bind(job.id).bind(job.generation).bind(lease.owner_token).bind(reg.header().content_hash())
                .bind(training.content_hash()).bind(encoded.training.len() as i32).bind(&encoded.training).execute(&mut *tx).await?;
        }
        _ => return Err(conflict("comparison_model_training").into()),
    }
    sqlx::query("INSERT INTO comparison_model(job_id,ordinal,baseline,generation,owner_token,registered_samples,header_hash,training_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11::text::jsonb)")
        .bind(job.id).bind(ordinal as i32).bind(format!("{:?}",model.baseline())).bind(job.generation).bind(lease.owner_token)
        .bind(model.registered_samples() as i32).bind(reg.header().content_hash()).bind(training.content_hash())
        .bind(model.content_hash()).bind(encoded.model.len() as i32).bind(&encoded.model).execute(&mut *tx).await?;
    if Instant::now() >= deadline {
        return Err(AppError::WorkTimeout);
    }
    advance(&mut tx, lease, job.checkpoint, false).await?;
    tx.commit().await?;
    // No post-commit network query may turn a successful fact into an error.
    job.checkpoint += 1;
    Ok(job)
}

// Shared by model publication and recovery in the caller's existing snapshot.
// Only immutable coordinates are read; no second connection or body inventory.
pub(super) async fn validate_sources(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    job_id: uuid::Uuid,
    model_body: &str,
) -> Result<()> {
    let sources_match: bool = sqlx::query_scalar("WITH body AS (SELECT $2::text::jsonb AS v) SELECT coalesce((CASE WHEN v->>'baseline'='B0' THEN v#>'{model,prepared,input_page_hashes}' ELSE v#>'{model,tuning,input_page_hashes}' END)=(SELECT coalesce(jsonb_agg(content_hash ORDER BY ordinal),'[]'::jsonb) FROM comparison_input WHERE job_id=$1) AND (v->>'baseline'='B0' OR ((CASE WHEN (v->>'registered_samples')::int=0 THEN v#>'{model,candidates,training_publication}'='null'::jsonb ELSE EXISTS(SELECT 1 FROM comparison_training t JOIN m1_job j ON j.id=t.job_id WHERE t.job_id=$1 AND comparison_model_publication_matches(v#>'{model,candidates,training_publication}',j,t.header_hash,0,t.content_hash,t.generation,t.owner_token,t.committed_at)) END) AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements(v#>'{model,candidates,batches}') WITH ORDINALITY x(value,ord) WHERE NOT EXISTS(SELECT 1 FROM comparison_statistics_batch b JOIN m1_job j ON j.id=b.job_id WHERE b.job_id=$1 AND b.ordinal=x.ord-1 AND comparison_model_publication_matches(x.value->'publication',j,b.header_hash,b.ordinal,b.content_hash,b.generation,b.owner_token,b.committed_at))))),false) FROM body")
        .bind(job_id).bind(model_body).fetch_one(&mut **tx).await?;
    if !sources_match {
        return Err(conflict("comparison_model_sources").into());
    }
    Ok(())
}
