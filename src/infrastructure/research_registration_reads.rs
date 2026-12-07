//! Complete original registration, usable inside the caller's existing snapshot.
use super::{
    comparison_read_meter::ComparisonReadMeter,
    research_batch_reads::{json, typed},
};
use crate::{
    application::{
        error::{AppError, Result},
        research_runs::ResearchRegistration,
        research_samples::PreparedResearchSamples,
    },
    domain::{policy::content_hash, research_request::ResearchRunRequest, state_inputs::conflict},
};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

pub(super) async fn read(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    meter: Option<&ComparisonReadMeter>,
) -> Result<ResearchRegistration> {
    // Intents and references are immutable. Checking size before fetching does
    // not race an ordinary writer; missing/corrupt bodies are explicit errors.
    let sizes = sqlx::query("SELECT octet_length(payload::text)::bigint AS request_bytes,octet_length(frozen_input::text)::bigint AS input_bytes,expected_sources,expected_samples FROM research_intent WHERE job_id=$1")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    if sizes.try_get::<i64, _>("request_bytes")? > 16 * 1024 * 1024
        || sizes.try_get::<i64, _>("input_bytes")? > 256 * 1024 * 1024
    {
        return Err(conflict("research_frozen_size").into());
    }
    if let Some(meter) = meter {
        let bytes = usize::try_from(
            sizes.try_get::<i64, _>("request_bytes")? + sizes.try_get::<i64, _>("input_bytes")?,
        )
        .map_err(|_| conflict("research_frozen_size"))?;
        // Raw JSON, decoded source/preparation, validation/hash workspaces and source rows coexist.
        meter.preflight(bytes, 6)?;
        let samples = usize::try_from(sizes.try_get::<i32, _>("expected_samples")?)
            .map_err(|_| conflict("research_frozen_size"))?;
        let sources = usize::try_from(sizes.try_get::<i32, _>("expected_sources")?)
            .map_err(|_| conflict("research_frozen_size"))?;
        meter.charge(bytes, samples + sources)?;
    }
    let row=sqlx::query("SELECT i.*,j.created_at,j.kind,j.intent_key,j.request_hash,j.manifest_id,j.retry,j.build_fingerprint,j.total_units FROM research_intent i JOIN m1_job j ON j.id=i.job_id WHERE i.job_id=$1")
        .bind(id).fetch_one(&mut **tx).await?;
    let request: ResearchRunRequest = typed(row.try_get("payload")?)?;
    let input: PreparedResearchSamples = typed(row.try_get("frozen_input")?)?;
    let business_hash = request.business_hash(&input.build_fingerprint)?;
    if row.try_get::<String, _>("kind")? != "research_experiment"
        || row.try_get::<String, _>("registration_kind")? != "historical_simulation"
        || row.try_get::<String, _>("intent_key")? != request.intent_key
        || row.try_get::<String, _>("business_hash")? != business_hash
        || row.try_get::<String, _>("request_hash")?
            != content_hash(&(&business_hash, &request.retry))?
        || row.try_get::<serde_json::Value, _>("retry")? != json(&request.retry)?
        || row.try_get::<String, _>("build_fingerprint")? != input.build_fingerprint
        || row.try_get::<String, _>("input_hash")? != input.content_hash
        || row.try_get::<i32, _>("expected_sources")? as usize != input.source.day_sources.len()
        || row.try_get::<i32, _>("expected_samples")? as usize != input.preparation.samples.len()
        || row.try_get::<i32, _>("expected_batches")? as usize != input.preparation.batches.len()
        || row.try_get::<i32, _>("total_units")? as usize != input.preparation.batches.len() + 1
        || input
            .source
            .day_sources
            .first()
            .is_none_or(|d| Some(d.input_manifest_id) != row.try_get::<Uuid, _>("manifest_id").ok())
    {
        return Err(conflict("research_registration").into());
    }
    let sources =
        sqlx::query("SELECT * FROM research_source WHERE job_id=$1 ORDER BY ordinal LIMIT 253")
            .bind(id)
            .fetch_all(&mut **tx)
            .await?;
    let history = &input.source.capabilities.history;
    if sources.len() != history.days.len() || sources.len() > request.rules.maximum_sessions {
        return Err(conflict("research_registration_sources").into());
    }
    for (ordinal, source) in sources.iter().enumerate() {
        let day = &history.days[ordinal];
        let candidate = input
            .source
            .candidates
            .get(ordinal)
            .ok_or_else(|| conflict("research_registration_sources"))?;
        let selected = history
            .sources
            .get(day.history_ordinal)
            .ok_or_else(|| conflict("research_registration_sources"))?;
        if source.try_get::<i32, _>("ordinal")? as usize != ordinal
            || source.try_get::<Uuid, _>("history_parent_id")? != selected.context.parent_id
            || source.try_get::<i32, _>("history_day")? as usize != day.day.day_index
            || source.try_get::<Uuid, _>("report_id")? != candidate.source.report_id
            || source.try_get::<Uuid, _>("episode_run_id")? != candidate.source.episode_run_id
            || source.try_get::<chrono::DateTime<chrono::Utc>, _>("as_of")? != day.day.as_of
            || source.try_get::<String, _>("source_hash")? != day.day.source_hash
            || source.try_get::<String, _>("day_hash")? != day.day.content_hash
            || source.try_get::<String, _>("candidate_hash")? != candidate.original_content_hash
        {
            return Err(conflict("research_registration_sources").into());
        }
    }
    let registration = ResearchRegistration {
        job_id: id,
        registered_at: row.try_get("created_at")?,
        business_hash,
        request,
        prepared: input,
    };
    tokio::task::spawn_blocking(move || {
        registration.prepared.validate(&registration.request)?;
        Ok(registration)
    })
    .await
    .map_err(|_| conflict("research_validation_task"))?
}
