//! Complete original member sources and independently checked confirmation ancestry.
use super::{
    comparison_price_sources,
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, size},
    error::Result,
    history_inputs::HistoryDaySource,
    research_member_evidence::{ResearchMemberEvidence, manifest},
    research_member_facts::ResearchMemberFactSource,
    research_member_market::ResearchMemberMarketReport,
    research_members::{ResearchMemberInventory, ResearchMemberRun},
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_member_features::{
        ComparisonMemberFeatures, ComparisonMemberInput, ComparisonMemberProof,
        ComparisonMemberSchema, ComparisonMemberSelection, ComparisonMemberVerification,
        member_feature_schema, member_features, verify_member_feature_source,
    },
    comparison_rules::ComparisonRules,
    episode_contract::EpisodeObservation,
    member_pools::{PoolInputs, PreviousMembership},
    member_state::prior_members,
    policy::content_hash,
    research_capabilities::ResearchFeatureFamily,
    research_member_verification::RecordedMemberSources,
    state_inputs::conflict,
    time::TimeEvidence,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;
use uuid::Uuid;

pub trait ComparisonMemberRepository {
    fn comparison_member_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ComparisonMemberDay>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ComparisonMemberCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub population_member: bool,
    pub observation: EpisodeObservation,
}

#[derive(Serialize)]
pub(crate) struct MemberSelection {
    pub original: ResearchReadContext,
    pub ordinal: usize,
    pub candidate_day_hash: String,
    pub context: ComparisonFeatureContext,
    pub source: HistoryDaySource,
    pub candidates: Vec<ComparisonMemberCandidate>,
    pub schema: ComparisonMemberSchema,
    pub expected_member_hash: String,
}
pub(crate) fn selection(
    view: &ResearchView,
    registration: &ResearchRegistration,
    ordinal: usize,
) -> Result<MemberSelection> {
    let base = comparison_price_sources::selection(view, registration, ordinal)?;
    let source = &registration.prepared.source;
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
                .ok_or_else(|| conflict("comparison_member_original_snapshot"))?;
            Ok(ComparisonMemberCandidate {
                sample_id: c.sample_id,
                snapshot_id: c.snapshot_id,
                population_member: c.population_member,
                observation: snapshot.observation.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let plan = MemberSelection {
        original: base.original,
        ordinal,
        candidate_day_hash: base.candidate_day_hash,
        context: base.context,
        source: source.day_sources[ordinal].clone(),
        candidates,
        schema: member_feature_schema(&source.capabilities.matrix, &ComparisonRules::baseline())?,
        expected_member_hash: source.capabilities.days[ordinal]
            .evidence_hashes
            .get(&ResearchFeatureFamily::ValidatedMembers)
            .cloned()
            .ok_or_else(|| conflict("comparison_member_original_evidence"))?,
    };
    size(&plan, ComparisonRules::baseline().maximum_frozen_bytes)?;
    Ok(plan)
}

#[derive(Debug, Serialize)]
pub struct ComparisonMemberReceipt {
    pub report_id: Uuid,
    pub report_hash: String,
    pub manifest_id: Uuid,
    pub manifest_hash: String,
    pub receipt_hash: String,
    pub latest_received_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct ComparisonMemberMaterial {
    pub inventory: ResearchMemberInventory,
    pub reports: Vec<ResearchMemberMarketReport>,
    pub facts: Vec<ResearchMemberFactSource>,
    /// All original input units, including a later news receipt in a market report.
    pub receipts: Vec<ComparisonMemberReceipt>,
    pub evidence: ResearchMemberEvidence,
}

#[derive(Debug, Serialize)]
pub struct ComparisonMemberDay {
    version: String,
    original: ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: String,
    context: ComparisonFeatureContext,
    candidates: Vec<ComparisonMemberCandidate>,
    schema: ComparisonMemberSchema,
    material: ComparisonMemberMaterial,
    proofs: BTreeMap<Uuid, ComparisonMemberProof>,
    source_by_run: BTreeMap<Uuid, String>,
    sources: BTreeMap<String, ComparisonSourceReference>,
    content_hash: String,
}

fn retain(value: &impl Serialize, remaining: &mut usize) -> Result<()> {
    size(value, *remaining)?;
    let bytes = serde_json::to_vec(value)
        .map_err(|_| conflict("comparison_member_encoding"))?
        .len();
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or_else(|| conflict("comparison_member_budget"))?;
    Ok(())
}

/// Reproduce one original member run using its actual physical parent and proof.
/// The caller retains the complete source union and compares the original assessment.
pub(crate) fn verify_original_member(
    item: &ResearchMemberRun,
    fact: &ResearchMemberFactSource,
    freeze: &ResearchMemberMarketReport,
    evaluation: &ResearchMemberMarketReport,
    by_run: &BTreeMap<Uuid, &ResearchMemberRun>,
    proofs: &BTreeMap<Uuid, ComparisonMemberProof>,
    transient: &mut usize,
) -> Result<ComparisonMemberProof> {
    let observations: Vec<_> = fact
        .observations
        .iter()
        .filter(|o| o.theme_id == item.run.theme_id)
        .collect();
    let links: Vec<_> = fact
        .links
        .iter()
        .filter(|l| l.theme_id == item.run.theme_id)
        .collect();
    // Check the transient per-theme material before cloning from the shared union.
    retain(&(&observations, &links), transient)?;
    let observations: Vec<_> = observations.into_iter().cloned().collect();
    let links: Vec<_> = links.into_iter().cloned().collect();
    let previous = item
        .run
        .previous_member_run_id
        .map(|id| {
            let parent = by_run
                .get(&id)
                .ok_or_else(|| conflict("comparison_member_parent"))?;
            Ok::<_, super::error::AppError>(PreviousMembership {
                id,
                origin: parent.run.frozen_context.origin.clone(),
                as_of: parent.run.context.as_of,
                mode: parent.run.context.mode,
                sealed: parent.run.sealed,
                content_hash: parent.run.content_hash.clone(),
                members: prior_members(&parent.rows.members),
            })
        })
        .transpose()?;
    let parent_proof = item
        .run
        .previous_member_run_id
        .map(|id| {
            proofs
                .get(&id)
                .ok_or_else(|| conflict("comparison_member_proof_order"))
        })
        .transpose()?;
    let output = manifest(item)?;
    retain(&output, transient)?;
    if let Some(previous) = &previous {
        retain(&(&previous.origin, &previous.members), transient)?;
    }
    Ok(verify_member_feature_source(
        ComparisonMemberVerification {
            run: &item.run,
            request: &item.request,
            recorded_build: &item.build_fingerprint,
            sources: RecordedMemberSources {
                pool: PoolInputs {
                    evidence_run: &fact.evidence,
                    evidence_report: &fact.report,
                    observations: &observations,
                    links: &links,
                    freeze_report: &freeze.report,
                    evaluation_report: &evaluation.report,
                    freeze_calendar: &freeze.market_request.calendar,
                    previous: previous.as_ref(),
                },
                freeze_market: &freeze.market_request,
                evaluation_market: &evaluation.market_request,
                freeze_features: &freeze.features,
                evaluation_features: &evaluation.features,
                news: &fact.news,
                business: &fact.business,
            },
            rows: &item.rows,
            output: &output,
            previous: parent_proof,
        },
        &ComparisonRules::baseline(),
    )?)
}

impl ComparisonMemberDay {
    pub fn context(&self) -> &ComparisonFeatureContext {
        &self.context
    }
    pub fn original(&self) -> &ResearchReadContext {
        &self.original
    }
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn candidate_day_hash(&self) -> &str {
        &self.candidate_day_hash
    }
    pub fn candidates(&self) -> &[ComparisonMemberCandidate] {
        &self.candidates
    }
    pub fn schema(&self) -> &ComparisonMemberSchema {
        &self.schema
    }
    pub fn material(&self) -> &ComparisonMemberMaterial {
        &self.material
    }
    pub fn proofs(&self) -> &BTreeMap<Uuid, ComparisonMemberProof> {
        &self.proofs
    }
    pub fn source_by_run(&self) -> &BTreeMap<Uuid, String> {
        &self.source_by_run
    }
    pub fn sources(&self) -> &BTreeMap<String, ComparisonSourceReference> {
        &self.sources
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) async fn from_verified(
        plan: MemberSelection,
        material: ComparisonMemberMaterial,
        mut retained: usize,
    ) -> Result<Self> {
        let inventory = &material.inventory;
        let evidence = &material.evidence;
        if evidence.content_hash != plan.expected_member_hash
            || evidence.source_day_hash != content_hash(&plan.source)?
            || evidence.inventory_hash != inventory.content_hash
            || evidence.selected_runs != inventory.selected_runs
            || evidence.material_hash != content_hash(&(&material.reports, &material.facts))?
        {
            return Err(conflict("comparison_member_original_evidence").into());
        }
        let by_run: BTreeMap<_, _> = inventory.runs.iter().map(|r| (r.run.id, r)).collect();
        let by_report: BTreeMap<_, _> = material.reports.iter().map(|r| (r.report.id, r)).collect();
        let by_fact: BTreeMap<_, _> = material.facts.iter().map(|r| (r.evidence.id, r)).collect();
        let receipts: BTreeMap<_, _> = material.receipts.iter().map(|r| (r.report_id, r)).collect();
        let original: BTreeMap<_, _> = evidence.proofs.iter().map(|p| (p.run_id, p)).collect();
        if by_run.len() != original.len()
            || original.len() != evidence.proofs.len()
            || receipts.len() != material.receipts.len()
        {
            return Err(conflict("comparison_member_proof_inventory").into());
        }
        let mut ordered: Vec<_> = inventory.runs.iter().collect();
        ordered.sort_by_key(|r| (r.run.context.as_of, r.run.id));
        let mut proofs = BTreeMap::<Uuid, ComparisonMemberProof>::new();
        let mut sources = BTreeMap::<String, ComparisonSourceReference>::new();
        let mut source_by_run = BTreeMap::<Uuid, String>::new();
        for item in ordered {
            let fact = by_fact
                .get(&item.run.evidence_run_id)
                .ok_or_else(|| conflict("comparison_member_fact"))?;
            let freeze = by_report
                .get(&item.run.freeze_report_id)
                .ok_or_else(|| conflict("comparison_member_report"))?;
            let evaluation = by_report
                .get(&item.run.evaluation_report_id)
                .ok_or_else(|| conflict("comparison_member_report"))?;
            let mut transient = retained;
            let proof = verify_original_member(
                item,
                fact,
                freeze,
                evaluation,
                &by_run,
                &proofs,
                &mut transient,
            )?;
            if content_hash(proof.independence())?
                != content_hash(
                    original
                        .get(&item.run.id)
                        .ok_or_else(|| conflict("comparison_member_original_proof"))?,
                )?
            {
                return Err(conflict("comparison_member_original_proof").into());
            }
            let mut received = fact
                .latest_received_at
                .max(freeze.latest_received_at)
                .max(evaluation.latest_received_at);
            for report in [&freeze.report, &evaluation.report, &fact.report] {
                let receipt = receipts
                    .get(&report.id)
                    .ok_or_else(|| conflict("comparison_member_receipt"))?;
                if receipt.report_hash != report.content_hash
                    || receipt.manifest_id != report.input_manifest_id
                    || receipt.manifest_hash != report.summary.input_content_hash
                {
                    return Err(conflict("comparison_member_receipt").into());
                }
                received = received.max(receipt.latest_received_at);
            }
            if let Some(id) = item.run.previous_member_run_id {
                received = received.max(sources[&source_by_run[&id]].received_at);
            }
            let reference = ComparisonSourceReference {
                family: ResearchFeatureFamily::ValidatedMembers,
                source_key: format!("member_run:{}", item.run.id),
                root_hash: item.run.prepared_hash.clone(),
                content_hash: proof.material_hash().into(),
                source_as_of: item.run.context.as_of,
                known_at: TimeEvidence::Unverified {
                    at: item.run.context.as_of,
                    reason: "original_member_confirmation_cutoff; exploratory_source_timing".into(),
                },
                received_at: received,
                provenance: plan.context.provenance,
            };
            reference.validate_for(&plan.context)?;
            let id = reference.fingerprint()?;
            retain(&(&proof, &reference, &id, &id), &mut transient)?;
            retain(&(&proof, &reference, &id, &id), &mut retained)?;
            sources.insert(id.clone(), reference);
            source_by_run.insert(item.run.id, id);
            proofs.insert(item.run.id, proof);
            tokio::task::yield_now().await;
        }
        let mut result = Self {
            version: "comparison-original-member-day-v1".into(),
            original: plan.original,
            ordinal: plan.ordinal,
            candidate_day_hash: plan.candidate_day_hash,
            context: plan.context,
            candidates: plan.candidates,
            schema: plan.schema,
            material,
            proofs,
            source_by_run,
            sources,
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&result)?;
        size(&result, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(result)
    }

    pub fn features(&self, sample_id: &str) -> Result<ComparisonMemberFeatures> {
        let candidate = self
            .candidates
            .iter()
            .find(|c| c.sample_id == sample_id)
            .ok_or_else(|| conflict("comparison_member_candidate"))?;
        let selected = self
            .material
            .inventory
            .runs
            .iter()
            .filter(|r| {
                self.material
                    .inventory
                    .selected_runs
                    .binary_search(&r.run.id)
                    .is_ok()
            })
            .filter(|r| r.run.frozen_context.origin == candidate.observation.origin)
            .collect::<Vec<_>>();
        if selected.len() > 1 {
            return Err(conflict("comparison_member_duplicate_selection").into());
        }
        let selected = selected.first().map(|r| ComparisonMemberSelection {
            run: &r.run,
            proof: &self.proofs[&r.run.id],
            source: &self.source_by_run[&r.run.id],
        });
        Ok(member_features(
            &self.schema,
            ComparisonMemberInput {
                context: &self.context,
                observation: &candidate.observation,
                selected,
            },
            &self.sources,
            &ComparisonRules::baseline(),
        )?)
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
