//! Complete original state windows and their actual inputs, bound to a sealed experiment.
use super::{
    comparison_price_sources,
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    comparison_state_features::{
        ComparisonStateFeatures, ComparisonStateInput, ComparisonStateSchema,
        ComparisonStateSelection, state_feature_schema, state_features,
    },
    comparison_state_proof::ComparisonStateProof,
    error::Result,
    history_queries::HistoryView,
    research_market_report::ResearchMarketReport,
    research_member_facts::ResearchMemberFactSource,
    research_member_market::ResearchMemberMarketReport,
    research_members::ResearchMemberRun,
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
    research_state_episodes::ResearchStateEpisodeSource,
    research_state_evidence::{ResearchStateEvidence, ResearchStateReceipt, derive_state_evidence},
    research_state_members::ResearchStateMemberInputs,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_member_features::ComparisonMemberProof,
    comparison_rules::ComparisonRules,
    episode_contract::EpisodeSnapshot,
    policy::content_hash,
    research_capabilities::ResearchFeatureFamily,
    research_rules::ResearchRules,
    state_inputs::conflict,
};
use serde::Serialize;
use std::collections::BTreeMap;
use uuid::Uuid;

#[path = "comparison_state_source_proofs.rs"]
mod proofs;
use proofs::StateSourceProofs;
#[path = "comparison_state_projection.rs"]
mod projection;
pub(crate) use projection::ComparisonStateProjection;

pub trait ComparisonStateRepository {
    fn comparison_state_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonStateDay>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ComparisonStateCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub population_member: bool,
    pub snapshot: EpisodeSnapshot,
}

#[derive(Serialize)]
pub(crate) struct StateSelection {
    pub original: ResearchReadContext,
    pub ordinal: usize,
    pub candidate_day_hash: String,
    pub context: ComparisonFeatureContext,
    pub history: HistoryView,
    pub history_day: usize,
    pub source_day_hash: String,
    pub expected_state_hash: String,
    pub candidates: Vec<ComparisonStateCandidate>,
    pub schema: ComparisonStateSchema,
}

pub(crate) fn selection(
    view: &ResearchView,
    registration: &ResearchRegistration,
    ordinal: usize,
) -> Result<StateSelection> {
    let base = comparison_price_sources::selection(view, registration, ordinal)?;
    let source = &registration.prepared.source;
    let day = &source.capabilities.history.days[ordinal];
    let snapshots: BTreeMap<_, _> = source
        .lineage
        .snapshots
        .iter()
        .map(|s| (s.snapshot_id.as_str(), s))
        .collect();
    let candidates = base
        .candidates
        .into_iter()
        .map(|c| {
            let snapshot = snapshots
                .get(c.snapshot_id.as_str())
                .ok_or_else(|| conflict("comparison_state_original_snapshot"))?;
            Ok(ComparisonStateCandidate {
                sample_id: c.sample_id,
                snapshot_id: c.snapshot_id,
                population_member: c.population_member,
                snapshot: (*snapshot).clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let result = StateSelection {
        original: base.original,
        ordinal,
        candidate_day_hash: base.candidate_day_hash,
        context: base.context,
        history: source.histories[day.history_ordinal].clone(),
        history_day: day.day.day_index,
        source_day_hash: content_hash(&source.day_sources[ordinal])?,
        expected_state_hash: source.capabilities.days[ordinal]
            .evidence_hashes
            .get(&ResearchFeatureFamily::States)
            .cloned()
            .ok_or_else(|| conflict("comparison_state_original_evidence"))?,
        candidates,
        schema: state_feature_schema(&source.capabilities.matrix, &ComparisonRules::baseline())?,
    };
    size(&result, ComparisonRules::baseline().maximum_frozen_bytes)?;
    Ok(result)
}

#[derive(Debug, Serialize)]
pub struct ComparisonStateMaterial {
    pub inputs: ResearchStateMemberInputs,
    pub reports: BTreeMap<Uuid, ResearchMarketReport>,
    pub episodes: BTreeMap<Uuid, ResearchStateEpisodeSource>,
    /// State-selected current/prior members and their complete physical ancestry.
    pub members: BTreeMap<Uuid, ResearchMemberRun>,
    pub member_reports: Vec<ResearchMemberMarketReport>,
    pub member_facts: Vec<ResearchMemberFactSource>,
    /// Extra complete receipts do not rewrite the original state evidence receipt set.
    pub member_receipts: Vec<ResearchStateReceipt>,
}

#[derive(Debug, Serialize)]
pub struct ComparisonStateDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    candidates: Vec<ComparisonStateCandidate>,
    schema: ComparisonStateSchema,
    material: ComparisonStateMaterial,
    evidence: ResearchStateEvidence,
    proofs: StateSourceProofs,
    content_hash: String,
}
impl ComparisonStateDay {
    pub fn original(&self) -> &ResearchReadContext {
        &self.original
    }
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn candidate_day_hash(&self) -> &str {
        &self.candidate_day_hash
    }
    pub fn context(&self) -> &ComparisonFeatureContext {
        &self.context
    }
    pub fn candidates(&self) -> &[ComparisonStateCandidate] {
        &self.candidates
    }
    pub fn material(&self) -> &ComparisonStateMaterial {
        &self.material
    }
    pub fn evidence(&self) -> &ResearchStateEvidence {
        &self.evidence
    }
    pub fn schema(&self) -> &ComparisonStateSchema {
        &self.schema
    }
    pub fn proofs(&self) -> &BTreeMap<Uuid, ComparisonStateProof> {
        &self.proofs.states
    }
    pub fn member_proofs(&self) -> &BTreeMap<Uuid, ComparisonMemberProof> {
        &self.proofs.members
    }
    pub fn source_by_run(&self) -> &BTreeMap<Uuid, String> {
        &self.proofs.source_by_run
    }
    pub fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.proofs.sources
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// Physical readers must first prove every body and receipt in one database snapshot.
    pub(crate) fn from_verified(
        plan: StateSelection,
        material: ComparisonStateMaterial,
        receipts: Vec<ResearchStateReceipt>,
        mut retained: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        let started = std::time::Instant::now();
        crate::domain::state_features::check_cancelled(&cancelled)?;
        let inputs = &material.inputs;
        if inputs.inventory.source_day_hash != plan.source_day_hash
            || inputs.inventory.history_day_hash != plan.history.days[plan.history_day].content_hash
            || inputs.state_market_material_hash
                != content_hash(&material.reports.values().collect::<Vec<_>>())?
            || inputs.episode_material_hash
                != content_hash(&material.episodes.values().collect::<Vec<_>>())?
            || inputs.member_inventory_hash
                != content_hash(&(
                    "research-state-member-roots-v1",
                    &inputs.selected_member_runs,
                    &material.members.values().collect::<Vec<_>>(),
                ))?
            || inputs.member_material_hash
                != content_hash(&(&material.member_reports, &material.member_facts))?
        {
            return Err(conflict("comparison_state_original_material").into());
        }
        let material_done = started.elapsed();
        let evidence = derive_state_evidence(
            inputs,
            receipts,
            plan.context.trigger_at,
            &ResearchRules::baseline(),
            &mut retained,
            &cancelled,
        )?;
        if evidence.content_hash != plan.expected_state_hash {
            return Err(conflict("comparison_state_original_evidence").into());
        }
        let evidence_done = started.elapsed();
        crate::domain::state_features::check_cancelled(&cancelled)?;
        let (proofs, material) =
            StateSourceProofs::verify(&plan, material, &evidence, &mut retained, &cancelled)?;
        let proofs_done = started.elapsed();
        let mut result = Self {
            version: "comparison-original-state-day-v2".into(),
            original: plan.original,
            ordinal: plan.ordinal,
            candidate_day_hash: plan.candidate_day_hash,
            context: plan.context,
            candidates: plan.candidates,
            schema: plan.schema,
            material,
            evidence,
            proofs,
            content_hash: String::new(),
        };
        size(&result, ComparisonRules::baseline().maximum_frozen_bytes)?;
        result.content_hash = content_hash(&result)?;
        size(&result, ComparisonRules::baseline().maximum_frozen_bytes)?;
        tracing::debug!(target: "dx::comparison", phase="state_day_compute", day=result.ordinal,
            material_us=material_done.as_micros() as u64,
            evidence_us=(evidence_done-material_done).as_micros() as u64,
            proofs_us=(proofs_done-evidence_done).as_micros() as u64,
            output_us=(started.elapsed()-proofs_done).as_micros() as u64,
            retained_bytes_remaining=retained);
        Ok(result)
    }

    pub fn features(&self, sample_id: &str) -> Result<ComparisonStateFeatures> {
        let candidate = self
            .candidates
            .iter()
            .find(|c| c.sample_id == sample_id)
            .ok_or_else(|| conflict("comparison_state_candidate"))?;
        let inventory = &self.material.inputs.inventory;
        let selected = inventory
            .runs
            .iter()
            .filter(|r| {
                inventory
                    .selected
                    .iter()
                    .any(|s| s.receipt.child_id == r.id)
                    && r.request.episode_id == candidate.snapshot.episode_id
            })
            .map(|r| r.id);
        project_features(
            &self.context,
            &self.schema,
            &self.proofs,
            candidate,
            selected,
        )
    }

    pub fn feature_input(&self, sample_id: &str) -> Result<ComparisonFeatureInput> {
        let result = ComparisonFeatureInput {
            sample_id: sample_id.into(),
            cells: self.features(sample_id)?.cells,
        };
        size(&result, ComparisonRules::baseline().maximum_sample_bytes)?;
        Ok(result)
    }
}

fn project_features(
    context: &ComparisonFeatureContext,
    schema: &ComparisonStateSchema,
    proofs: &StateSourceProofs,
    candidate: &ComparisonStateCandidate,
    mut selected: impl Iterator<Item = Uuid>,
) -> Result<ComparisonStateFeatures> {
    let first = selected.next();
    if selected.next().is_some() {
        return Err(conflict("comparison_state_duplicate_selection").into());
    }
    let selected = first.map(|id| ComparisonStateSelection {
        proof: &proofs.states[&id],
        source: &proofs.source_by_run[&id],
    });
    Ok(state_features(
        schema,
        ComparisonStateInput {
            context,
            candidate: &candidate.snapshot,
            selected,
        },
        &proofs.sources,
        &ComparisonRules::baseline(),
    )?)
}
