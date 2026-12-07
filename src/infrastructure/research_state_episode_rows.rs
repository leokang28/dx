//! Verify original episode roots before projecting the discovery inputs of states.
use super::{
    history_runs::typed,
    research_candidates::{charge, conflict},
    research_episode_rows::{EpisodeStepSource, episode_step},
    research_market::{report_header, report_root, retain},
    research_theme_source::{ThemeSourceContext, original_request, raw_observations},
    state_sources::SourceBudget,
    theme_evidence,
};
use crate::{
    application::{
        episode_context::{episode_policy_hash, source_coverage_from_summaries},
        error::Result,
        research_state_episodes::ResearchStateEpisodeSource,
    },
    domain::{
        episode_contract::EpisodeRules, episode_inputs::EpisodeInputs,
        episode_request::EpisodeRunRequest, policy::content_hash, state_inputs::bounded_encoding,
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) async fn read_source(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchStateEpisodeSource> {
    let rules = EpisodeRules::baseline();
    let row=sqlx::query("SELECT r.content_hash,r.input_hash,r.previous_run_id,i.input_hash AS intent_hash,i.business_hash,j.request_hash,octet_length(i.payload::text)::bigint AS request_bytes,octet_length(i.frozen_input::text)::bigint AS input_bytes,r.content_hash=r.prepared_hash AND r.input_hash=i.input_hash AND r.previous_run_id IS NOT DISTINCT FROM i.previous_run_id AND r.source_run_id=i.source_run_id AND j.kind='theme_episodes' AND j.manifest_id=r.input_manifest_id AND j.build_fingerprint=r.build_fingerprint AND r.chain_id=i.frozen_input#>>'{context,chain_id}' AND r.source_run_id=(i.frozen_input#>>'{context,source_run_id}')::uuid AND r.input_manifest_id=(i.frozen_input#>>'{context,input_manifest_id}')::uuid AND r.as_of=(i.frozen_input#>>'{context,as_of}')::timestamptz AND r.session_date=(i.frozen_input#>>'{context,session_date}')::date AND r.sequence=(i.frozen_input#>>'{context,sequence}')::int AND r.policy_hash=i.frozen_input#>>'{context,policy_hash}' AND r.build_fingerprint=i.frozen_input#>>'{context,build_fingerprint}' AND r.rule_hash=$2 AND ((r.previous_run_id IS NULL AND r.sequence=0 AND i.frozen_input#>>'{context,previous_run_hash}' IS NULL) OR (p.sealed AND p.content_hash=i.frozen_input#>>'{context,previous_run_hash}' AND p.chain_id=r.chain_id AND p.policy_hash=r.policy_hash AND p.build_fingerprint=r.build_fingerprint AND p.sequence+1=r.sequence AND p.as_of<r.as_of AND p.session_date<r.session_date)) AS matches_source FROM episode_run r JOIN episode_intent i ON i.job_id=r.id JOIN m1_job j ON j.id=r.id LEFT JOIN episode_run p ON p.id=r.previous_run_id WHERE r.id=$1 AND r.sealed")
        .bind(id).bind(rules.content_hash()?).fetch_optional(&mut **tx).await?
        .ok_or_else(|| conflict("research_state_episode_missing"))?;
    if row.try_get::<Option<bool>, _>("matches_source")? != Some(true) {
        return Err(conflict("research_state_episode_root"));
    }
    charge(remaining, row.try_get("request_bytes")?, 65536)?;
    charge(
        remaining,
        row.try_get("input_bytes")?,
        rules.max_input_bytes * 2,
    )?;
    let bodies = sqlx::query("SELECT payload,frozen_input FROM episode_intent WHERE job_id=$1")
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    let request: EpisodeRunRequest = typed(bodies.try_get("payload")?)?;
    request.validate()?;
    bounded_encoding(&request, 65536)?;
    let input: EpisodeInputs = typed(bodies.try_get("frozen_input")?)?;
    let input_hash = input.content_hash()?;
    let c = &input.context;
    let previous_run_id: Option<Uuid> = row.try_get("previous_run_id")?;
    let mut relations = input
        .event_relations
        .iter()
        .map(|r| content_hash(&r.relation))
        .collect::<crate::domain::error::Result<Vec<_>>>()?;
    relations.sort();
    let ordinary = content_hash(&(
        "episode-request-v1",
        request.evidence_run_id,
        &request.context,
        request.previous_run_id,
        &request.rules,
        &c.build_fingerprint,
    ))?;
    let history = content_hash(&(
        "history-episode-request-v1",
        request.evidence_run_id,
        &request.context,
        request.previous_run_id,
        &request.rules,
        &c.build_fingerprint,
        &relations,
    ))?;
    let business: String = row.try_get("business_hash")?;
    if input_hash != row.try_get::<String, _>("input_hash")?
        || input_hash != row.try_get::<String, _>("intent_hash")?
        || (business != ordinary && business != history)
        || content_hash(&(&business, &request.retry))?
            != row.try_get::<String, _>("request_hash")?
        || request.evidence_run_id != c.source_run_id
        || request.previous_run_id != previous_run_id
        || request.context.as_of != c.as_of
        || request.context.mode != c.mode
        || request.context.input_manifest_id != c.input_manifest_id
        || content_hash(&request.rules)? != content_hash(&input.rules)?
        || (previous_run_id.is_none()
            && c.chain_id
                != content_hash(&(
                    "episode-chain-v1",
                    c.source_run_id,
                    &c.source_hash,
                    &c.policy_hash,
                    &c.build_fingerprint,
                ))?)
    {
        return Err(conflict("research_state_episode_input"));
    }
    let hash: String = row.try_get("content_hash")?;
    let step = episode_step(
        tx,
        id,
        &EpisodeStepSource {
            evidence_run_id: c.source_run_id,
            evidence_hash: &c.source_hash,
            policy_hash: &c.policy_hash,
            input_manifest_id: c.input_manifest_id,
            as_of: c.as_of,
            session_date: c.session_date,
            mode: c.mode,
            projected_observations: input.observations.len(),
        },
        &hash,
        &c.build_fingerprint,
        remaining,
    )
    .await?;
    if step.input_hash != input_hash
        || step.rule_hash != rules.content_hash()?
        || content_hash(&step.context)? != content_hash(c)?
    {
        return Err(conflict("research_state_episode_input"));
    }
    let expected = input
        .observations
        .iter()
        .map(|o| Ok((o.theme_id()?, content_hash(o)?)))
        .collect::<crate::domain::error::Result<BTreeMap<_, _>>>()?;
    let mut actual = BTreeMap::new();
    for snapshot in &step.snapshots {
        snapshot.validate(&rules)?;
        if content_hash(&snapshot.context)? != content_hash(c)?
            || actual
                .insert(
                    snapshot.observation.theme_id()?,
                    content_hash(&snapshot.observation)?,
                )
                .is_some()
        {
            return Err(conflict("research_state_episode_observations"));
        }
    }
    if expected != actual {
        return Err(conflict("research_state_episode_observations"));
    }
    // Verify the actual original M2 root and report, including coverage source summaries.
    let size: i64=sqlx::query_scalar("SELECT octet_length(to_jsonb(r)::text)::bigint FROM theme_evidence_run r WHERE id=$1 AND sealed")
        .bind(c.source_run_id).fetch_optional(&mut **tx).await?
        .ok_or_else(|| conflict("research_state_episode_evidence"))?;
    charge(remaining, size, 1024 * 1024)?;
    let evidence = theme_evidence::run(
        sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1 AND sealed")
            .bind(c.source_run_id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    let business: String =
        sqlx::query_scalar("SELECT business_hash FROM theme_evidence_intent WHERE job_id=$1")
            .bind(evidence.id)
            .fetch_one(&mut **tx)
            .await?;
    let mut budget = SourceBudget::with_remaining(*remaining);
    let (report, report_request) = report_header(tx, evidence.report_id, &mut budget).await?;
    report_root(tx, &report, &mut budget).await?;
    *remaining = budget.remaining();
    let context = ThemeSourceContext {
        evidence_run_id: c.source_run_id,
        evidence_hash: &c.source_hash,
        evidence_business_hash: &business,
        report_id: report.id,
        report_hash: &report.content_hash,
        input_manifest_id: c.input_manifest_id,
        input_manifest_hash: &report.summary.input_content_hash,
        as_of: c.as_of,
        session_date: c.session_date,
        mode: c.mode,
        observations: evidence.expected_observations,
        links: evidence.expected_links,
    };
    original_request(tx, &context, remaining).await?;
    let raw = raw_observations(tx, &context, remaining).await?;
    let by_id: BTreeMap<_, _> = raw.iter().map(|o| (o.id.as_str(), o)).collect();
    let mut used = 0;
    for observation in &input.observations {
        let theme = observation.theme_id()?;
        for id in &observation.source_observation_ids {
            let original = by_id
                .get(id.as_str())
                .ok_or_else(|| conflict("research_state_episode_raw"))?;
            if original.theme_id != theme || original.origin != observation.origin {
                return Err(conflict("research_state_episode_raw"));
            }
            used += 1;
        }
    }
    let coverage = source_coverage_from_summaries(
        evidence
            .summary
            .as_ref()
            .ok_or_else(|| conflict("research_state_episode_coverage"))?,
        &report.summary,
    )?;
    if used != raw.len()
        || episode_policy_hash(&report_request)? != c.policy_hash
        || content_hash(&coverage)? != content_hash(&input.coverage)?
    {
        return Err(conflict("research_state_episode_coverage"));
    }
    let result = ResearchStateEpisodeSource {
        id,
        previous_run_id,
        context: input.context,
        episode_hash: hash,
        input_hash,
        rule_hash: step.rule_hash,
        report_id: report.id,
        report_hash: report.content_hash,
        provenance: input.provenance,
        coverage: input.coverage,
        snapshots: step.snapshots,
    };
    retain(&result, retained)?;
    Ok(result)
}
