//! Runtime proof from original computations; serializable research assessments are not proof tokens.
use super::{
    error::Result,
    research_market_report::ResearchMarketReport,
    research_members::ResearchMemberRun,
    research_state_episodes::{ResearchStateEpisodeSource, verify_episode_projection},
    research_state_evidence::ResearchStateReceipt,
    research_state_market::verify_market_projection,
    research_state_members::verify_state_membership,
    research_states::ResearchStateRun,
};
use crate::domain::{
    comparison_member_features::ComparisonMemberProof,
    comparison_rules::ComparisonRules,
    episode_contract::{EpisodeRules, EpisodeSnapshot, digest},
    policy::content_hash,
    research_state_calculation::verify_recorded_state,
    research_state_qualification::{
        ResearchStateRunEvidence, StateQualificationInput, qualify_original_state_run,
    },
    state_features::check_cancelled,
    state_inputs::{bounded_encoding, conflict},
    state_tracking::StateSnapshot,
};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[path = "comparison_state_episode_proof.rs"]
mod episode_sources;
pub(crate) use episode_sources::{PreparedStateEpisodeWindow, PreparedStateEpisodes};

fn validate_episode(
    episode: &ResearchStateEpisodeSource,
    cancelled: &impl Fn() -> bool,
) -> Result<()> {
    check_cancelled(cancelled)?;
    episode.context.validate()?;
    let context_hash = content_hash(&episode.context)?;
    let mut ids = BTreeSet::new();
    for snapshot in &episode.snapshots {
        check_cancelled(cancelled)?;
        snapshot.validate(&EpisodeRules::baseline())?;
        if !ids.insert(&snapshot.episode_id) || content_hash(&snapshot.context)? != context_hash {
            return Err(conflict("comparison_state_episode_snapshots").into());
        }
    }
    Ok(())
}

#[derive(Debug, serde::Serialize)]
pub struct ComparisonStateProof {
    pub(super) run_id: Uuid,
    pub(super) original_run_hash: String,
    pub(super) original_input_hash: String,
    pub(super) original_build: String,
    pub(super) original_rule_version: String,
    pub(super) window_start: DateTime<Utc>,
    pub(super) window_sessions: usize,
    pub(super) result_hash: String,
    pub(super) material_hash: String,
    pub(super) snapshot: StateSnapshot,
    pub(super) candidate: Option<EpisodeSnapshot>,
    pub(super) qualification: ResearchStateRunEvidence,
    pub(super) latest_supplied_receipt: Option<DateTime<Utc>>,
}
impl ComparisonStateProof {
    pub fn material_hash(&self) -> &str {
        &self.material_hash
    }
    pub fn result_hash(&self) -> &str {
        &self.result_hash
    }
    pub fn run_id(&self) -> Uuid {
        self.run_id
    }
    pub fn latest_supplied_receipt(&self) -> Option<DateTime<Utc>> {
        self.latest_supplied_receipt
    }
}

pub struct ComparisonStateVerification<'a> {
    pub state: &'a ResearchStateRun,
    /// Exact original window reports; the physical adapter separately proves their full roots.
    pub reports: &'a BTreeMap<Uuid, ResearchMarketReport>,
    /// Original M0 receipts include all report units, including news beyond market rows.
    pub receipts: &'a BTreeMap<Uuid, ResearchStateReceipt>,
    pub episodes: &'a BTreeMap<Uuid, ResearchStateEpisodeSource>,
    /// Only original prior/current selections. Each token already contains its member ancestry.
    pub members: &'a BTreeMap<Uuid, ResearchMemberRun>,
    pub member_proofs: &'a BTreeMap<Uuid, ComparisonMemberProof>,
    pub previous: Option<&'a ComparisonStateProof>,
}

pub fn verify_state_feature_source(
    source: ComparisonStateVerification<'_>,
    rules: &ComparisonRules,
    cancelled: impl Fn() -> bool,
) -> Result<ComparisonStateProof> {
    verify_state_source(source, rules, cancelled, None)
}

pub(crate) fn verify_state_feature_source_prepared(
    source: ComparisonStateVerification<'_>,
    rules: &ComparisonRules,
    cancelled: impl Fn() -> bool,
    episodes: &PreparedStateEpisodeWindow,
) -> Result<ComparisonStateProof> {
    if !std::ptr::eq(source.episodes, episodes.sources()) {
        return Err(conflict("comparison_state_prepared_episodes").into());
    }
    verify_state_source(source, rules, cancelled, Some(episodes))
}

fn verify_state_source(
    source: ComparisonStateVerification<'_>,
    rules: &ComparisonRules,
    cancelled: impl Fn() -> bool,
    prepared: Option<&PreparedStateEpisodeWindow>,
) -> Result<ComparisonStateProof> {
    let started = std::time::Instant::now();
    rules.validate()?;
    check_cancelled(&cancelled)?;
    let ComparisonStateVerification {
        state,
        reports,
        receipts,
        episodes,
        members,
        member_proofs,
        previous,
    } = source;
    state.request.validate()?;
    bounded_encoding(
        &(state, reports, receipts, episodes, members),
        rules.maximum_batch_bytes,
    )?;
    let selected: BTreeSet<_> = state
        .request
        .sources
        .iter()
        .filter_map(|s| s.member_run_id)
        .chain(state.request.prior_member_run_id)
        .collect();
    let needed_reports: BTreeSet<_> = state.input.input.days.iter().map(|d| d.report_id).collect();
    if state.id.is_nil()
        || members.keys().ne(selected.iter())
        || member_proofs.keys().ne(selected.iter())
        || reports.keys().ne(needed_reports.iter())
        || receipts.keys().ne(needed_reports.iter())
        || episodes.iter().any(|(id, e)| *id != e.id)
    {
        return Err(conflict("comparison_state_sources").into());
    }
    let proofs: Vec<_> = member_proofs
        .iter()
        .map(|(id, p)| (id, p.independence(), p.material_hash()))
        .collect();
    bounded_encoding(
        &(state, reports, receipts, episodes, members, &proofs),
        rules.maximum_batch_bytes,
    )?;
    state.request.validate()?;
    if state.frozen_input_hash != state.input.content_hash(&state.request)? {
        return Err(conflict("comparison_state_original_input").into());
    }
    let mut prior_assessments = BTreeMap::new();
    match (&state.request.previous, &state.input.previous, previous) {
        (None, None, None) => {}
        (Some(request), Some(snapshot), Some(proof))
            if request.run_id == proof.run_id
                && request.snapshot_as_of == proof.snapshot.frame.as_of
                && content_hash(snapshot)? == content_hash(&proof.snapshot)? =>
        {
            prior_assessments.insert(proof.run_id, proof.qualification.clone());
        }
        _ => return Err(conflict("comparison_state_actual_predecessor").into()),
    }
    let terminal = state
        .input
        .input
        .days
        .last()
        .expect("validated nonempty window");
    let bindings_done = started.elapsed();
    for e in episodes.values() {
        check_cancelled(&cancelled)?;
        e.context.validate()?;
        if e.context.as_of > terminal.as_of {
            return Err(conflict("comparison_state_future_episode").into());
        }
        if prepared.is_none() {
            validate_episode(e, &cancelled)?;
        }
    }
    let episodes_done = started.elapsed();
    for (id, report) in reports {
        let receipt = &receipts[id];
        if receipt.report_id != *id
            || receipt.report_hash != report.report.content_hash
            || receipt.manifest_id != report.report.input_manifest_id
            || receipt.manifest_hash != report.report.summary.input_content_hash
            || !digest(&receipt.receipt_hash)
            || receipt.latest_received_at < report.latest_received_at
        {
            return Err(conflict("comparison_state_report_receipt").into());
        }
        crate::domain::time::validate_timestamp(
            receipt.latest_received_at,
            "comparison_state_receipt_time",
        )?;
    }
    verify_market_projection(state, reports)?;
    let origins = verify_episode_projection(state, episodes)?;
    let projections_done = started.elapsed();
    let mut independent = BTreeMap::new();
    for (id, member) in members {
        check_cancelled(&cancelled)?;
        let proof = &member_proofs[id];
        if member.run.id != *id
            || content_hash(&member.run)? != proof.run_hash()
            || content_hash(
                &member
                    .rows
                    .members
                    .iter()
                    .map(|m| Ok((m.security_id.as_str(), content_hash(m)?)))
                    .collect::<crate::domain::error::Result<Vec<_>>>()?,
            )? != proof.rows_hash()
        {
            return Err(conflict("comparison_state_member_proof").into());
        }
        independent.insert(*id, proof.independence().clone());
    }
    let window = verify_state_membership(state, &origins, reports, members, &independent)?;
    verify_recorded_state(
        &state.input.input,
        &state.request.rules,
        state.input.previous.as_ref(),
        &state.result,
        &cancelled,
    )?;
    let by_member = independent.iter().map(|(id, p)| (*id, p)).collect();
    let qualification = qualify_original_state_run(
        StateQualificationInput {
            run_id: state.id,
            input: &state.input.input,
            rules: &state.request.rules,
            result: &state.result,
            window: &window,
            by_member: &by_member,
            previous_run_id: state.request.previous.as_ref().map(|p| p.run_id),
            prior_assessments: &prior_assessments,
        },
        &cancelled,
    )?;
    let snapshot = state
        .result
        .snapshots
        .last()
        .expect("verified original result")
        .clone();
    let candidate = episodes[&terminal.episode_run_id]
        .snapshots
        .iter()
        .find(|s| s.episode_id == state.input.input.episode_id)
        .cloned();
    let latest_supplied_receipt = reports
        .values()
        .map(|r| r.latest_received_at)
        .chain(receipts.values().map(|r| r.latest_received_at))
        .chain(
            member_proofs
                .values()
                .filter_map(|p| p.latest_supplied_receipt()),
        )
        .chain(previous.and_then(|p| p.latest_supplied_receipt))
        .max();
    let calculation_done = started.elapsed();
    let original_run_hash = content_hash(state)?;
    let material_hash = content_hash(&(
        "comparison-state-proof-v1",
        &original_run_hash,
        reports,
        receipts,
        episodes,
        members,
        &proofs,
        previous.map(|p| p.material_hash.as_str()),
        &qualification,
        latest_supplied_receipt,
    ))?;
    tracing::debug!(target: "dx::comparison", phase="state_proof_compute", run_id=%state.id,
        bindings_us=bindings_done.as_micros() as u64,
        episodes_us=(episodes_done-bindings_done).as_micros() as u64,
        projections_us=(projections_done-episodes_done).as_micros() as u64,
        calculation_us=(calculation_done-projections_done).as_micros() as u64,
        hash_us=(started.elapsed()-calculation_done).as_micros() as u64);
    check_cancelled(&cancelled)?;
    Ok(ComparisonStateProof {
        run_id: state.id,
        original_run_hash,
        original_input_hash: state.frozen_input_hash.clone(),
        original_build: state.input.build_fingerprint.clone(),
        original_rule_version: state.request.rules.version.clone(),
        window_start: state.input.input.days[0].as_of,
        window_sessions: state.input.input.days.len(),
        result_hash: state.result.content_hash.clone(),
        material_hash,
        snapshot,
        candidate,
        qualification,
        latest_supplied_receipt,
    })
}
