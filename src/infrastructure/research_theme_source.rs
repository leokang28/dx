//! Original M2 evidence roots, independent of whether a report was selected by M3.
use super::{history_runs::typed, research_candidates::charge, theme_evidence};
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::HistoryDaySource,
    },
    domain::{
        daily_report::ReportReadContext,
        episode_contract::{EpisodeRules, digest},
        error::DomainError,
        policy::content_hash,
        research_candidates::ResearchRawObservation,
        research_rules::ResearchRules,
        theme_evidence::MAX_THEME_LINKS,
        theme_result::{
            ThemeObservationRow, ThemeOutputManifest, ThemeRunRequest, theme_rule_hash,
        },
        time::Mode,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Only the original evidence/report coordinates, with no invented history-day projection.
pub(super) struct ThemeSourceContext<'a> {
    pub evidence_run_id: Uuid,
    pub evidence_hash: &'a str,
    pub evidence_business_hash: &'a str,
    pub report_id: Uuid,
    pub report_hash: &'a str,
    pub input_manifest_id: Uuid,
    pub input_manifest_hash: &'a str,
    pub as_of: DateTime<Utc>,
    pub session_date: NaiveDate,
    pub mode: Mode,
    pub observations: usize,
    pub links: usize,
}
impl<'a> From<&'a HistoryDaySource> for ThemeSourceContext<'a> {
    fn from(s: &'a HistoryDaySource) -> Self {
        Self {
            evidence_run_id: s.evidence_run_id,
            evidence_hash: &s.evidence_hash,
            evidence_business_hash: &s.evidence_business_hash,
            report_id: s.report_id,
            report_hash: &s.report_hash,
            input_manifest_id: s.input_manifest_id,
            input_manifest_hash: &s.input_manifest_hash,
            as_of: s.as_of,
            session_date: s.session_date,
            mode: s.mode,
            observations: s.observations,
            links: s.links,
        }
    }
}
fn conflict(field: &str) -> AppError {
    DomainError::new(
        "context_conflict",
        field,
        "research source body or inventory differs",
    )
    .into()
}

pub(super) async fn raw_observations(
    tx: &mut Transaction<'_, Postgres>,
    source: &ThemeSourceContext<'_>,
    remaining: &mut usize,
) -> Result<Vec<ResearchRawObservation>> {
    if source.observations > EpisodeRules::baseline().max_observations
        || source.links > MAX_THEME_LINKS
    {
        return Err(conflict("research_raw_inventory"));
    }
    // Bind evidence, report and input identities to the already verified frozen day.
    let metadata = sqlx::query("SELECT octet_length(e.summary::text)::bigint AS bytes,e.sealed,e.content_hash,e.report_id,e.input_manifest_id,e.as_of,e.mode,e.expected_observations,e.expected_links,i.business_hash,r.sealed AS report_sealed,r.content_hash AS report_hash,r.input_manifest_id AS report_input,r.as_of AS report_as_of,r.session_date,r.mode AS report_mode,d.sealed AS input_sealed,d.content_hash AS input_hash FROM theme_evidence_run e JOIN theme_evidence_intent i ON i.job_id=e.id JOIN candidate_report r ON r.id=e.report_id JOIN direct_input_manifest d ON d.id=e.input_manifest_id WHERE e.id=$1")
        .bind(source.evidence_run_id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_evidence_source"))?;
    if !metadata.try_get::<bool, _>("sealed")?
        || !metadata.try_get::<bool, _>("report_sealed")?
        || !metadata.try_get::<bool, _>("input_sealed")?
        || metadata
            .try_get::<Option<String>, _>("content_hash")?
            .as_deref()
            != Some(source.evidence_hash)
        || metadata.try_get::<Uuid, _>("report_id")? != source.report_id
        || metadata.try_get::<Uuid, _>("input_manifest_id")? != source.input_manifest_id
        || metadata.try_get::<Uuid, _>("report_input")? != source.input_manifest_id
        || metadata
            .try_get::<Option<String>, _>("report_hash")?
            .as_deref()
            != Some(source.report_hash)
        || metadata
            .try_get::<Option<String>, _>("input_hash")?
            .as_deref()
            != Some(source.input_manifest_hash)
        || metadata.try_get::<String, _>("business_hash")? != source.evidence_business_hash
        || metadata.try_get::<chrono::DateTime<chrono::Utc>, _>("as_of")? != source.as_of
        || metadata.try_get::<chrono::DateTime<chrono::Utc>, _>("report_as_of")? != source.as_of
        || metadata.try_get::<chrono::NaiveDate, _>("session_date")? != source.session_date
        || metadata.try_get::<String, _>("mode")? != "exploratory"
        || metadata.try_get::<String, _>("report_mode")? != "exploratory"
        || usize::try_from(metadata.try_get::<i32, _>("expected_observations")?).ok()
            != Some(source.observations)
        || usize::try_from(metadata.try_get::<i32, _>("expected_links")?).ok() != Some(source.links)
    {
        return Err(conflict("research_evidence_source"));
    }
    charge(
        remaining,
        metadata
            .try_get::<Option<i64>, _>("bytes")?
            .ok_or_else(|| conflict("research_evidence_summary"))?,
        ResearchRules::baseline().maximum_frozen_bytes * 2,
    )?;
    let run = theme_evidence::run(
        sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1")
            .bind(source.evidence_run_id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    run.validate_read(&ReportReadContext {
        as_of: source.as_of,
        mode: source.mode,
        input_manifest_id: source.input_manifest_id,
    })?;
    if run.rule_hash != crate::domain::theme_result::theme_rule_hash()?
        || run.rule_version != crate::domain::theme_result::THEME_RULE_VERSION
    {
        return Err(conflict("research_evidence_rules"));
    }
    let mut raw = Vec::with_capacity(source.observations);
    let mut observation_hashes = BTreeMap::new();
    let mut after = String::new();
    loop {
        // The metadata page bounds both transfer and row count before body allocation.
        let sizes = sqlx::query("SELECT id,octet_length(content::text)::bigint AS bytes FROM theme_observation WHERE run_id=$1 AND id>$2 ORDER BY id LIMIT 128")
            .bind(source.evidence_run_id).bind(&after).fetch_all(&mut **tx).await?;
        if sizes.is_empty() {
            break;
        }
        if raw.len() + sizes.len() > source.observations {
            return Err(conflict("research_raw_inventory"));
        }
        for row in &sizes {
            charge(remaining, row.try_get("bytes")?, 16 * 1024)?;
        }
        let rows = sqlx::query("SELECT id,theme_id,content,content_hash FROM theme_observation WHERE run_id=$1 AND id>$2 ORDER BY id LIMIT 128")
            .bind(source.evidence_run_id).bind(&after).fetch_all(&mut **tx).await?;
        if rows.len() != sizes.len() {
            return Err(conflict("research_raw_inventory"));
        }
        for (row, size) in rows.into_iter().zip(sizes) {
            let item = ThemeObservationRow {
                id: row.try_get("id")?,
                theme_id: row.try_get("theme_id")?,
                content: typed(row.try_get("content")?)?,
            };
            item.validate()?;
            let hash: String = row.try_get("content_hash")?;
            if item.id != size.try_get::<String, _>("id")? || content_hash(&item.content)? != hash {
                return Err(conflict("research_raw_hash"));
            }
            after = item.id.clone();
            observation_hashes.insert(item.id.clone(), hash.clone());
            raw.push(ResearchRawObservation {
                id: item.id,
                theme_id: item.theme_id,
                origin: item.content.origin().clone(),
                content_hash: hash,
            });
        }
    }
    // Link bodies are not candidate features here. Their complete immutable hash
    // inventory binds the M2 manifest; later feature readers must verify the bodies.
    let mut link_hashes = BTreeMap::new();
    after.clear();
    loop {
        let rows = sqlx::query("SELECT id,content_hash FROM theme_link WHERE run_id=$1 AND id>$2 ORDER BY id LIMIT 128")
            .bind(source.evidence_run_id).bind(&after).fetch_all(&mut **tx).await?;
        if rows.is_empty() {
            break;
        }
        if link_hashes.len() + rows.len() > source.links {
            return Err(conflict("research_raw_inventory"));
        }
        // Both schema-constrained strings contain exactly 64 ASCII bytes.
        charge(remaining, (rows.len() * 128) as i64, 128 * 128)?;
        for row in rows {
            after = row.try_get("id")?;
            link_hashes.insert(after.clone(), row.try_get::<String, _>("content_hash")?);
        }
    }
    if raw.len() != source.observations || link_hashes.len() != source.links {
        return Err(conflict("research_raw_inventory"));
    }
    ThemeOutputManifest {
        business_hash: source.evidence_business_hash.to_owned(),
        observation_hashes,
        link_hashes,
        summary: run
            .summary
            .ok_or_else(|| conflict("research_evidence_summary"))?,
        content_hash: source.evidence_hash.to_owned(),
    }
    .validate()?;
    Ok(raw)
}

pub(super) async fn original_request(
    tx: &mut Transaction<'_, Postgres>,
    source: &ThemeSourceContext<'_>,
    remaining: &mut usize,
) -> Result<(ThemeRunRequest, String)> {
    let size: i64 = sqlx::query_scalar(
        "SELECT octet_length(payload::text)::bigint FROM theme_evidence_intent WHERE job_id=$1",
    )
    .bind(source.evidence_run_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| crate::application::history_inputs::conflict("research_link_request"))?;
    charge(remaining, size, 1024 * 1024)?;
    let row=sqlx::query("SELECT i.payload,i.dataset_id,j.build_fingerprint,j.request_hash,r.dataset_id AS run_dataset,r.prepared_hash FROM theme_evidence_intent i JOIN m1_job j ON j.id=i.job_id JOIN theme_evidence_run r ON r.id=i.job_id WHERE i.job_id=$1")
        .bind(source.evidence_run_id).fetch_one(&mut **tx).await?;
    let request: ThemeRunRequest = typed(row.try_get("payload")?)?;
    request.validate()?;
    let build: String = row.try_get("build_fingerprint")?;
    let business = content_hash(&(
        request.report_id,
        &request.context,
        &request.business_context,
        theme_rule_hash()?,
        &build,
    ))?;
    if !digest(&build)
        || business != source.evidence_business_hash
        || request.report_id != source.report_id
        || request.context.input_manifest_id != source.input_manifest_id
        || request.context.as_of != source.as_of
        || request.context.mode != source.mode
        || request.dataset_id() != row.try_get("dataset_id")?
        || request.dataset_id() != row.try_get("run_dataset")?
        || content_hash(&(&business, &request.retry))?
            != row.try_get::<String, _>("request_hash")?
        || row.try_get::<String, _>("prepared_hash")? != source.evidence_hash
    {
        return Err(crate::application::history_inputs::conflict("research_link_request").into());
    }
    Ok((request, build))
}
