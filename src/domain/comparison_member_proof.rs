//! A non-deserializable member proof produced only from original computations and its actual parent.
use super::{
    comparison_features::feature_conflict,
    comparison_rules::ComparisonRules,
    episode_contract::{capacity, digest},
    error::Result,
    member_request::MemberRunRequest,
    member_result::{MemberCounts, MemberOutputManifest, MemberRows, MemberRun},
    member_rules::MemberRules,
    member_state::prior_members,
    policy::content_hash,
    research_member_independence::{ResearchMemberIndependence, assess_independent_members},
    research_member_verification::{RecordedMemberSources, verify_recorded_members},
    state_inputs::bounded_encoding,
    theme_result::ThemeObservation,
};
use chrono::{DateTime, Utc};

#[derive(Clone, Debug, serde::Serialize)]
pub struct ComparisonMemberProof {
    run_hash: String,
    rows_hash: String,
    prior_members_hash: String,
    proof: ResearchMemberIndependence,
    material_hash: String,
    latest_supplied_receipt: Option<DateTime<Utc>>,
}
impl ComparisonMemberProof {
    pub fn material_hash(&self) -> &str {
        &self.material_hash
    }
    pub(crate) fn run_hash(&self) -> &str {
        &self.run_hash
    }
    pub(crate) fn rows_hash(&self) -> &str {
        &self.rows_hash
    }
    pub(crate) fn independence(&self) -> &ResearchMemberIndependence {
        &self.proof
    }
    pub(crate) fn latest_supplied_receipt(&self) -> Option<DateTime<Utc>> {
        self.latest_supplied_receipt
    }
}

pub struct ComparisonMemberVerification<'a> {
    pub run: &'a MemberRun,
    pub request: &'a MemberRunRequest,
    pub recorded_build: &'a str,
    pub sources: RecordedMemberSources<'a>,
    pub rows: &'a MemberRows,
    pub output: &'a MemberOutputManifest,
    pub previous: Option<&'a ComparisonMemberProof>,
}

/// Physical existence and source re-projection must additionally be proved by the source adapter.
/// There is no constructor from an asserted independence flag or a serialized proof hash.
pub fn verify_member_feature_source(
    input: ComparisonMemberVerification<'_>,
    rules: &ComparisonRules,
) -> Result<ComparisonMemberProof> {
    rules.validate()?;
    let ComparisonMemberVerification {
        run,
        request,
        recorded_build,
        sources,
        rows,
        output,
        previous,
    } = input;
    let policy = MemberRules::baseline();
    if run.expected_members > policy.max_candidates
        || rows.members.len() > policy.max_candidates
        || rows.frozen.len() > policy.max_candidates
        || run.expected_observations > 21024
        || rows.observations.len() > 21024
        || run.expected_links > 100000
        || rows.links.len() > 100000
    {
        return Err(capacity("comparison_member_inventory"));
    }
    let previous_material = previous.map(|p| p.material_hash.as_str());
    let prior = sources.pool.previous.map(|p| {
        (
            p.id,
            &p.origin,
            p.as_of,
            p.mode,
            p.sealed,
            &p.content_hash,
            &p.members,
        )
    });
    let source_material = (
        (
            sources.pool.evidence_run,
            sources.pool.evidence_report,
            sources.pool.observations,
            sources.pool.links,
            sources.pool.freeze_report,
            sources.pool.evaluation_report,
            sources.pool.freeze_calendar,
            &prior,
        ),
        (
            sources.freeze_market,
            sources.evaluation_market,
            sources.freeze_features,
            sources.evaluation_features,
            sources.news,
            sources.business,
        ),
    );
    let full = (
        run,
        request,
        recorded_build,
        rows,
        output,
        &source_material,
        previous_material,
    );
    bounded_encoding(&full, rules.maximum_batch_bytes)?;
    let material_source_hash = content_hash(&full)?;
    // Market feature rows carry source identities, not receipt clocks. The physical
    // adapter must still add their actual receipts; this is only a known lower bound.
    let latest_supplied_receipt = sources
        .pool
        .observations
        .iter()
        .map(|o| match &o.content {
            ThemeObservation::News { observation, .. } => observation.observed_at,
            ThemeObservation::Group { observation, .. } => observation.observed_at,
            ThemeObservation::Business { link } => link.observed_at,
        })
        .chain(sources.pool.links.iter().map(|l| l.evidence.observed_at))
        .chain(sources.news.values().map(|n| n.anchor.first_read_at))
        .chain(sources.business.values().flat_map(|r| {
            [
                Some(r.record.times.ingested_at),
                r.record.times.version_first_seen_at.at(),
            ]
            .into_iter()
            .flatten()
        }))
        .chain(previous.and_then(|p| p.latest_supplied_receipt))
        .max();
    run.validate_read(&request.evaluation_context)?;
    request.validate_recorded()?;
    output.validate()?;
    if run.id.is_nil()
        || run.evidence_run_id != request.evidence_run_id
        || run.theme_id != request.theme_id
        || run.theme_id != output.frozen_context.origin.theme_id()?
        || run.freeze_report_id != request.freeze_report_id
        || run.evaluation_report_id != request.evaluation_report_id
        || run.previous_member_run_id != request.previous_member_run_id
        || run.rule_version != policy.version
        || run.rule_hash != policy.content_hash()?
        || !digest(&run.prepared_hash)
        || run.prepared_hash != output.content_hash
        || run.content_hash.as_deref() != Some(run.prepared_hash.as_str())
        || run.expected_observations != rows.observations.len()
        || run.expected_links != rows.links.len()
        || run.expected_members != rows.members.len()
        || rows.frozen.len() != rows.members.len()
        || rows
            .observations
            .windows(2)
            .any(|p| p[0].observation_id >= p[1].observation_id)
        || rows.links.windows(2).any(|p| p[0].link_id >= p[1].link_id)
        || rows
            .members
            .windows(2)
            .any(|p| p[0].security_id >= p[1].security_id)
        || rows
            .frozen
            .windows(2)
            .any(|p| p[0].security_id >= p[1].security_id)
        || content_hash(&run.frozen_context)? != content_hash(&output.frozen_context)?
        || run
            .summary
            .as_ref()
            .is_none_or(|s| s.counts != MemberCounts::from_rows(&rows.members))
        || content_hash(&run.summary)? != content_hash(&Some(&output.summary))?
    {
        return Err(feature_conflict("comparison_member_original_run"));
    }
    match (sources.pool.previous, previous) {
        (None, None) if run.previous_member_run_id.is_none() => {}
        (Some(actual), Some(proven))
            if run.previous_member_run_id == Some(proven.proof.run_id)
                && actual.id == proven.proof.run_id
                && actual.sealed
                && actual.content_hash.as_deref()
                    == Some(proven.proof.original_run_hash.as_str())
                && actual.as_of == proven.proof.as_of
                && actual.mode == run.context.mode
                && content_hash(&actual.origin)? == proven.proof.origin_hash
                && content_hash(&actual.members)? == proven.prior_members_hash => {}
        _ => return Err(feature_conflict("comparison_member_actual_parent")),
    }
    let verified = verify_recorded_members(request, recorded_build, sources, rows, output)?;
    let proof = assess_independent_members(
        run.id,
        request,
        output,
        rows,
        &verified,
        previous.map(|p| &p.proof),
    )?;
    let run_hash = content_hash(run)?;
    let rows_hash = content_hash(
        &rows
            .members
            .iter()
            .map(|m| Ok((m.security_id.as_str(), content_hash(m)?)))
            .collect::<Result<Vec<_>>>()?,
    )?;
    let prior_members_hash = content_hash(&prior_members(&rows.members))?;
    let material_hash = content_hash(&(
        "comparison-member-proof-v1",
        &material_source_hash,
        &run_hash,
        &rows_hash,
        &prior_members_hash,
        &proof.content_hash,
        latest_supplied_receipt,
    ))?;
    Ok(ComparisonMemberProof {
        run_hash,
        rows_hash,
        prior_members_hash,
        proof,
        material_hash,
        latest_supplied_receipt,
    })
}
